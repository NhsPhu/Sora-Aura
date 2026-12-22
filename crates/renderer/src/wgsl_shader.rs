//! Lazily initialized `wgpu 30.0.2` (DX12 only, `PowerPreference::None` primary display-adapter
//! affinity default) WGSL shader wallpaper backend (`architecture.md` §1.3 Decision 2, §2, §4.2, §8.1).

use std::borrow::Cow;
use std::num::NonZeroIsize;
use std::sync::{Arc, Mutex, Weak};

use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use rwe_core::{GpuPreference, PlaybackOverride, WallpaperProperty};
use tracing::{debug, info, warn};

use crate::backend::{
    FrameContext, MonitorBackend, RenderOutcome, RendererError, ShaderUniforms,
    validate_wgsl_source,
};
use crate::d3d11_surface::query_process_adapter_vram_bytes;

/// Mutable user/property state synced into the 160-byte [`ShaderUniforms`] uniform buffer.
#[derive(Debug, Clone)]
pub struct ShaderUniformState {
    pub speed: f32,
    pub intensity: f32,
    pub playback_rate: f32,
    pub audio_reactivity_gain: f32,
    pub color_primary: [f32; 4],
    pub color_secondary: [f32; 4],
    pub custom_accent: Option<[f32; 4]>,
    pub has_explicit_primary: bool,
    pub elapsed_time_sec: f32,
}

impl Default for ShaderUniformState {
    fn default() -> Self {
        let defaults = ShaderUniforms::default();
        Self {
            speed: defaults.speed,
            intensity: defaults.intensity,
            playback_rate: 1.0,
            audio_reactivity_gain: 1.0,
            color_primary: defaults.color_primary,
            color_secondary: defaults.color_secondary,
            custom_accent: None,
            has_explicit_primary: false,
            elapsed_time_sec: 0.0,
        }
    }
}

impl ShaderUniformState {
    /// Initializes uniform state from a [`PlaybackOverride`] and initial [`WallpaperProperty`] slice.
    pub fn from_config(ov: &PlaybackOverride, properties: &[WallpaperProperty]) -> Self {
        let mut state = Self::default();
        state.apply_override(ov);
        for prop in properties {
            state.apply_property(&prop.prop_key, &prop.current_value);
        }
        state
    }

    pub fn apply_override(&mut self, ov: &PlaybackOverride) {
        let clamped = ov.clone().clamped();
        self.playback_rate = clamped.playback_rate;
        self.audio_reactivity_gain = clamped.audio_reactivity_gain;
        if !self.has_explicit_primary {
            self.color_primary = [
                clamped.scheme_color_rgb[0],
                clamped.scheme_color_rgb[1],
                clamped.scheme_color_rgb[2],
                1.0,
            ];
        }
    }

    /// Parses dynamic `WallpaperProperty` values (`speed`, `intensity`, `color_primary`,
    /// `color_secondary`, `accent`).
    pub fn apply_property(&mut self, key: &str, value: &serde_json::Value) {
        match key {
            "speed" => {
                if let Some(v) = parse_f32(value) {
                    self.speed = v.clamp(0.05, 5.0);
                }
            }
            "intensity" => {
                if let Some(v) = parse_f32(value) {
                    self.intensity = v.clamp(0.1, 3.0);
                }
            }
            "color_primary" | "schemecolor" => {
                if let Some(rgba) = parse_color_rgba(value) {
                    self.color_primary = rgba;
                    self.has_explicit_primary = true;
                }
            }
            "color_secondary" => {
                if let Some(rgba) = parse_color_rgba(value) {
                    self.color_secondary = rgba;
                }
            }
            "accent" => {
                self.custom_accent = parse_color_rgba(value);
            }
            _ => {}
        }
    }

    /// Advances internal animation time by `ctx.delta_sec` and produces the packed 160-byte
    /// [`ShaderUniforms`] payload for `@group(0) @binding(0)`.
    pub fn build_uniforms(&mut self, ctx: &FrameContext, width: u32, height: u32) -> ShaderUniforms {
        let dt = ctx.delta_sec.clamp(0.0, 0.25);
        self.elapsed_time_sec += dt;

        let gain = self.audio_reactivity_gain;
        let mut bands = [[0.0f32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                bands[i][j] = (ctx.audio_bands[i * 4 + j] * gain).clamp(0.0, 4.0);
            }
        }

        ShaderUniforms {
            resolution: [width.max(1) as f32, height.max(1) as f32],
            time: self.elapsed_time_sec,
            night_light: ctx.night_light_factor.clamp(0.0, 1.0),
            mouse: [
                ctx.mouse_norm[0].clamp(0.0, 1.0),
                ctx.mouse_norm[1].clamp(0.0, 1.0),
            ],
            speed: (self.speed * self.playback_rate).clamp(0.05, 10.0),
            intensity: self.intensity,
            uv_rect: ctx.uv_rect,
            color_primary: self.color_primary,
            color_secondary: self.color_secondary,
            accent: self.custom_accent.unwrap_or(ctx.accent_rgba),
            audio_bands: bands,
        }
    }
}

fn parse_f32(val: &serde_json::Value) -> Option<f32> {
    if let Some(n) = val.as_f64() {
        return Some(n as f32);
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<f32>().ok();
    }
    None
}

/// Parses `[r, g, b]`, `[r, g, b, a]`, `"r g b"` (Wallpaper Engine normalized 0..1 format),
/// or `"#RRGGBB"` hex colors into normalized `[f32; 4]`.
pub fn parse_color_rgba(val: &serde_json::Value) -> Option<[f32; 4]> {
    if let Some(arr) = val.as_array()
        && arr.len() >= 3
    {
        let r = parse_f32(&arr[0])?.clamp(0.0, 1.0);
        let g = parse_f32(&arr[1])?.clamp(0.0, 1.0);
        let b = parse_f32(&arr[2])?.clamp(0.0, 1.0);
        let a = arr
            .get(3)
            .and_then(parse_f32)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        return Some([r, g, b, a]);
    }

    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if let Some(hex) = trimmed.strip_prefix('#')
            && hex.len() == 6
        {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;
            return Some([r, g, b, 1.0]);
        }
        let parts: Vec<f32> = trimmed
            .split_whitespace()
            .filter_map(|p| p.parse::<f32>().ok())
            .collect();
        if parts.len() >= 3 {
            return Some([
                parts[0].clamp(0.0, 1.0),
                parts[1].clamp(0.0, 1.0),
                parts[2].clamp(0.0, 1.0),
                parts.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0),
            ]);
        }
    }

    None
}

/// Shared `wgpu 30.0.2` DX12 GPU context shared across all active multi-monitor WGSL shader
/// surfaces matching the same [`GpuPreference`]. Stored via [`Weak`] so dropping the last
/// [`WgslShaderBackend`] frees 100% of DX12 RAM/VRAM back to 0 MB.
struct SharedWgpuContext {
    // Dropped in declaration order: bind_group_layout -> queue -> device -> adapter -> instance.
    bind_group_layout: wgpu::BindGroupLayout,
    queue: wgpu::Queue,
    device: wgpu::Device,
    adapter: wgpu::Adapter,
    instance: wgpu::Instance,
}

type SharedWgpuCacheSlot = Option<(GpuPreference, Weak<SharedWgpuContext>)>;
static SHARED_WGPU: Mutex<SharedWgpuCacheSlot> = Mutex::new(None);

fn invalidate_shared_wgpu_cache() {
    if let Ok(mut slot) = SHARED_WGPU.lock() {
        *slot = None;
    }
}

/// Selects the lowest-latency non-blocking presentation mode supported by the DX12 surface
/// (`Mailbox` -> `Immediate` -> `Fifo`) so mixed-refresh-rate monitors (e.g. 144 Hz + 60 Hz)
/// never stall each other on VSync inside the shared main loop.
pub fn select_present_mode(available: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    if available.contains(&wgpu::PresentMode::Mailbox) {
        wgpu::PresentMode::Mailbox
    } else if available.contains(&wgpu::PresentMode::Immediate) {
        wgpu::PresentMode::Immediate
    } else {
        wgpu::PresentMode::Fifo
    }
}

fn acquire_shared_context_and_surface(
    nz_hwnd: NonZeroIsize,
    gpu_pref: GpuPreference,
) -> Result<(Arc<SharedWgpuContext>, wgpu::Surface<'static>), RendererError> {
    let create_surface =
        |instance: &wgpu::Instance| -> Result<wgpu::Surface<'static>, RendererError> {
            let win_handle = Win32WindowHandle::new(nz_hwnd);
            let target = wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::Win32(win_handle),
            };
            unsafe { instance.create_surface_unsafe(target) }.map_err(|e| {
                RendererError::SurfaceInit(format!("wgpu create_surface_unsafe failed: {e}"))
            })
        };

    let mut slot = SHARED_WGPU.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached_pref, weak)) = slot.as_ref()
        && *cached_pref == gpu_pref
        && let Some(shared) = weak.upgrade()
    {
        let surface = create_surface(&shared.instance)?;
        debug!(
            gpu_pref = ?gpu_pref,
            "Reusing shared wgpu DX12 device & queue for multi-monitor WGSL shader"
        );
        return Ok((shared, surface));
    }

    let mut inst_desc = wgpu::InstanceDescriptor::new_without_display_handle();
    inst_desc.backends = wgpu::Backends::DX12;
    inst_desc.flags = wgpu::InstanceFlags::empty();
    inst_desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    let instance = wgpu::Instance::new(inst_desc);

    let surface = create_surface(&instance)?;

    let power_preference = match gpu_pref {
        GpuPreference::HighPerformance => wgpu::PowerPreference::HighPerformance,
        // `PowerPreference::None` preserves DXGI `EnumAdapters1(0)` (primary desktop-driving GPU),
        // keeping sleeping dGPUs in D3cold on Hybrid laptops while preventing unconnected secondary
        // CPU iGPUs from being woken on MUX laptops and desktop PCs.
        GpuPreference::AutoLowPower | GpuPreference::AdapterLuid(_) => wgpu::PowerPreference::None,
    };

    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference,
        force_fallback_adapter: false,
        compatible_surface: Some(&surface),
        apply_limit_buckets: false,
    }))
    .map_err(|e| RendererError::SurfaceInit(format!("wgpu DX12 request_adapter failed: {e}")))?;

    let adapter_info = adapter.get_info();
    info!(
        adapter = %adapter_info.name,
        backend = ?adapter_info.backend,
        device_type = ?adapter_info.device_type,
        "Initialized shared lazy wgpu DX12 WGSL shader context"
    );

    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("rwe-wgsl-device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::Off,
    }))
    .map_err(|e| RendererError::SurfaceInit(format!("wgpu request_device failed: {e}")))?;

    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("rwe-shader-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(
                    std::mem::size_of::<ShaderUniforms>() as u64,
                ),
            },
            count: None,
        }],
    });

    let shared = Arc::new(SharedWgpuContext {
        bind_group_layout,
        queue,
        device,
        adapter,
        instance,
    });
    *slot = Some((gpu_pref, Arc::downgrade(&shared)));
    Ok((shared, surface))
}

/// Owned per-surface `wgpu 30.0.2` DX12 GPU resources — dropped in reverse dependency order on
/// [`MonitorBackend::stop_and_free_memory`]. When the last monitor drops its [`Arc<SharedWgpuContext>`],
/// the shared DX12 device & queue are completely freed to 0 MB VRAM.
struct WgpuState {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    config: wgpu::SurfaceConfiguration,
    surface: wgpu::Surface<'static>,
    shared: Arc<SharedWgpuContext>,
}

/// Lazily initialized `wgpu 30.0.2` DX12 WGSL shader backend (`wgpu DX12`).
pub struct WgslShaderBackend {
    gpu: Option<WgpuState>,
    uniform_state: ShaderUniformState,
    width: u32,
    height: u32,
    paused: bool,
    gpu_pref: GpuPreference,
    first_frame_logged: bool,
}

impl WgslShaderBackend {
    /// Validates `wgsl_source` via `wgpu::naga`, then lazily acquires (or reuses) the shared DX12
    /// `wgpu` context, surface, uniform buffer, and fullscreen-triangle pipeline.
    pub fn new(
        hwnd: isize,
        width: u32,
        height: u32,
        wgsl_source: String,
        override_cfg: &PlaybackOverride,
        properties: &[WallpaperProperty],
        gpu_pref: GpuPreference,
    ) -> Result<Self, RendererError> {
        // Validate shader BEFORE creating any GPU instance/device!
        validate_wgsl_source(&wgsl_source)?;

        let nz_hwnd = NonZeroIsize::new(hwnd).ok_or_else(|| {
            RendererError::SurfaceInit("WgslShaderBackend requires non-null HWND".to_string())
        })?;
        let w = width.max(1);
        let h = height.max(1);

        let (shared, surface) = acquire_shared_context_and_surface(nz_hwnd, gpu_pref)?;

        let caps = surface.get_capabilities(&shared.adapter);
        // Prefer Bgra8Unorm directly since bundled Obsidian Studio WGSL shaders output
        // display-encoded SDR sRGB values (`#0B0E13`, `#2DD4BF`) directly.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| *f == wgpu::TextureFormat::Bgra8Unorm)
            .or_else(|| {
                caps.formats
                    .iter()
                    .copied()
                    .find(|f| *f == wgpu::TextureFormat::Rgba8Unorm)
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| {
                RendererError::SurfaceInit("wgpu surface reports no supported formats".to_string())
            })?;

        let alpha_mode = caps
            .alpha_modes
            .iter()
            .copied()
            .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
            .or_else(|| caps.alpha_modes.first().copied())
            .unwrap_or(wgpu::CompositeAlphaMode::Auto);

        let present_mode = select_present_mode(&caps.present_modes);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: w,
            height: h,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: Vec::new(),
        };
        surface.configure(&shared.device, &config);

        let uniform_state = ShaderUniformState::from_config(override_cfg, properties);
        let initial_uniforms = ShaderUniforms::default();

        let uniform_buffer = shared.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rwe-shader-uniforms"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        shared
            .queue
            .write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&initial_uniforms));

        let bind_group = shared.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rwe-shader-bg"),
            layout: &shared.bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let shader_module = shared
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("rwe-wgsl-shader"),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(wgsl_source)),
            });

        let pipeline_layout =
            shared
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("rwe-shader-pipeline-layout"),
                    bind_group_layouts: &[Some(&shared.bind_group_layout)],
                    immediate_size: 0,
                });

        let pipeline = shared
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rwe-shader-pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader_module,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: 1,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader_module,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });

        Ok(Self {
            gpu: Some(WgpuState {
                pipeline,
                bind_group,
                uniform_buffer,
                config,
                surface,
                shared,
            }),
            uniform_state,
            width: w,
            height: h,
            paused: false,
            gpu_pref,
            first_frame_logged: false,
        })
    }

    /// Headless offscreen `wgpu` DX12 smoke-test renderer executing a real WGSL shader draw pass
    /// into an offscreen `Bgra8Unorm` texture (no HWND required).
    pub fn smoke_render_offscreen(
        wgsl_source: &str,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        validate_wgsl_source(wgsl_source)?;
        let w = width.max(1);
        let h = height.max(1);

        let mut inst_desc = wgpu::InstanceDescriptor::new_without_display_handle();
        inst_desc.backends = wgpu::Backends::DX12;
        inst_desc.flags = wgpu::InstanceFlags::empty();
        inst_desc.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(inst_desc);

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| RendererError::SurfaceInit(format!("offscreen adapter failed: {e}")))?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rwe-wgsl-offscreen-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| RendererError::SurfaceInit(format!("offscreen device failed: {e}")))?;

        let format = wgpu::TextureFormat::Bgra8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rwe-offscreen-rt"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rwe-offscreen-uniforms"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniforms = ShaderUniforms {
            resolution: [w as f32, h as f32],
            time: 1.0,
            ..ShaderUniforms::default()
        };
        queue.write_buffer(&uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(
                        std::mem::size_of::<ShaderUniforms>() as u64,
                    ),
                },
                count: None,
            }],
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl_source)),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rwe-offscreen-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit(std::iter::once(encoder.finish()));
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(5)),
        });
        Ok(())
    }
}

impl MonitorBackend for WgslShaderBackend {
    fn backend_label(&self) -> &'static str {
        "wgpu DX12"
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return Ok(());
        }
        self.width = w;
        self.height = h;
        if let Some(gpu) = &mut self.gpu {
            gpu.config.width = w;
            gpu.config.height = h;
            gpu.surface.configure(&gpu.shared.device, &gpu.config);
        }
        Ok(())
    }

    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError> {
        self.uniform_state.apply_override(ov);
        Ok(())
    }

    fn apply_property(
        &mut self,
        key: &str,
        value: &serde_json::Value,
    ) -> Result<(), RendererError> {
        self.uniform_state.apply_property(key, value);
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        Ok(())
    }

    fn tick_and_present(&mut self, ctx: &FrameContext) -> Result<RenderOutcome, RendererError> {
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }

        let Some(gpu) = &mut self.gpu else {
            return Ok(RenderOutcome::IdleNoRedraw);
        };

        let uniforms = self
            .uniform_state
            .build_uniforms(ctx, self.width, self.height);
        gpu.shared
            .queue
            .write_buffer(&gpu.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        let (frame, suboptimal) = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Outdated => {
                debug!("wgpu surface outdated; reconfiguring");
                gpu.surface.configure(&gpu.shared.device, &gpu.config);
                return Ok(RenderOutcome::IdleNoRedraw);
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                warn!("wgpu surface lost; invalidating shared context and signaling DeviceLost");
                invalidate_shared_wgpu_cache();
                return Ok(RenderOutcome::DeviceLost);
            }
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Timeout => {
                return Ok(RenderOutcome::IdleNoRedraw);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                warn!("wgpu surface validation failure; invalidating shared context and signaling DeviceLost");
                invalidate_shared_wgpu_cache();
                return Ok(RenderOutcome::DeviceLost);
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder =
            gpu.shared
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("rwe-wgsl-encoder"),
                });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rwe-wgsl-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.043,
                            g: 0.055,
                            b: 0.075,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, &gpu.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        gpu.shared.queue.submit(std::iter::once(encoder.finish()));
        gpu.shared.queue.present(frame);

        if !self.first_frame_logged {
            self.first_frame_logged = true;
            info!(
                width = self.width,
                height = self.height,
                format = ?gpu.config.format,
                present_mode = ?gpu.config.present_mode,
                "WgslShaderBackend presented first frame"
            );
        }

        if suboptimal {
            gpu.surface.configure(&gpu.shared.device, &gpu.config);
        }

        Ok(RenderOutcome::Presented)
    }

    fn stop_and_free_memory(mut self: Box<Self>) {
        // Drops per-surface pipeline, bind group, uniform buffer, surface, and its `Arc<SharedWgpuContext>`.
        // Once the last WGSL monitor drops its `Arc`, the Weak cache expires and DX12 RAM/VRAM returns to 0 MB.
        self.gpu = None;
    }

    fn vram_usage_bytes(&self) -> u64 {
        if self.gpu.is_some() {
            query_process_adapter_vram_bytes(self.gpu_pref)
        } else {
            0
        }
    }
}
