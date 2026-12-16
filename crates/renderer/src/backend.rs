use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};
use rwe_core::{
    BundledShaderSpec, CompatStatus, GpuPreference, ImportSource, PlaybackOverride, Wallpaper,
    WallpaperKind, WallpaperProperty,
};
use thiserror::Error;

use crate::animated_image::AnimatedImageBackend;
use crate::hw_video::HwVideoBackend;
use crate::static_image::StaticImageBackend;
use crate::wgsl_shader::WgslShaderBackend;

/// Per-frame context passed to [`MonitorBackend::tick_and_present`] (`architecture.md` §8.1).
#[derive(Debug, Clone)]
pub struct FrameContext {
    pub now_sec: f64,
    pub delta_sec: f32,
    pub viewport_px: [u32; 2],
    /// `[u0, v0, u1, v1]` — full `[0, 0, 1, 1]` for PerDisplay/Clone, sub-slice for Span.
    pub uv_rect: [f32; 4],
    pub mouse_norm: [f32; 2],
    pub accent_rgba: [f32; 4],
    pub night_light_factor: f32,
    pub audio_bands: [f32; 16],
}

impl Default for FrameContext {
    fn default() -> Self {
        Self {
            now_sec: 0.0,
            delta_sec: 1.0 / 30.0,
            viewport_px: [1920, 1080],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            mouse_norm: [0.5, 0.5],
            accent_rgba: [0.176, 0.831, 0.749, 1.0],
            night_light_factor: 0.0,
            audio_bands: [0.0; 16],
        }
    }
}

impl FrameContext {
    /// Creates a default [`FrameContext`] sized to a monitor [`rwe_win_desktop::PhysicalRect`].
    pub fn from_physical_rect(rect: rwe_win_desktop::PhysicalRect) -> Self {
        Self {
            viewport_px: [rect.width, rect.height],
            ..Self::default()
        }
    }
}

/// Validates WGSL shader source via `wgpu::naga` (syntax + full semantic & uniformity checks)
/// without creating a GPU device.
pub fn validate_wgsl_source(source: &str) -> Result<(), RendererError> {
    let module = wgpu::naga::front::wgsl::parse_str(source)
        .map_err(|e| RendererError::ShaderValidation(e.emit_to_string(source)))?;
    let mut validator = wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::empty(),
    );
    validator
        .validate(&module)
        .map_err(|e| RendererError::ShaderValidation(e.emit_to_string(source)))?;
    Ok(())
}

/// Outcome returned by [`MonitorBackend::tick_and_present`] (`architecture.md` §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderOutcome {
    Presented,
    /// Animating backend has no new frame due on this tick (e.g. `OnVideoStreamTick == S_FALSE`,
    /// GIF frame delay pending, or DXGI occluded) — daemon MUST keep ticking without setting
    /// `idle_no_redraw = true` and without recording a duplicate FPS frame.
    Skipped,
    /// Static image or paused backend — daemon sleeps without spinning GPU.
    IdleNoRedraw,
    /// Triggers deterministic DXGI device/swapchain rebuild.
    DeviceLost,
}

/// Errors produced by renderer backends.
#[derive(Debug, Error)]
pub enum RendererError {
    #[error("Graphics device lost: {0}")]
    DeviceLost(String),

    #[error("WGSL shader validation/compile error: {0}")]
    ShaderValidation(String),

    #[error("Media decode error: {0}")]
    MediaDecode(String),

    #[error("Video codec unavailable: {0}")]
    CodecUnavailable(String),

    #[error("Unsupported media format: {0}")]
    UnsupportedFormat(String),

    #[error("Surface initialization error: {0}")]
    SurfaceInit(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Win32/DXGI error: {0}")]
    Win32(String),
}

/// 160-byte 16-byte-aligned uniform buffer shared by all bundled WGSL shaders (`@group(0) @binding(0)`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ShaderUniforms {
    pub resolution: [f32; 2],
    pub time: f32,
    pub night_light: f32,
    pub mouse: [f32; 2],
    pub speed: f32,
    pub intensity: f32,
    pub uv_rect: [f32; 4],
    pub color_primary: [f32; 4],
    pub color_secondary: [f32; 4],
    pub accent: [f32; 4],
    pub audio_bands: [[f32; 4]; 4],
}

const _: () = assert!(std::mem::size_of::<ShaderUniforms>() == 160);

impl Default for ShaderUniforms {
    fn default() -> Self {
        Self {
            resolution: [1920.0, 1080.0],
            time: 0.0,
            night_light: 0.0,
            mouse: [0.5, 0.5],
            speed: 1.0,
            intensity: 1.0,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            color_primary: [0.176, 0.831, 0.749, 1.0],
            color_secondary: [0.220, 0.741, 0.973, 1.0],
            accent: [0.176, 0.831, 0.749, 1.0],
            audio_bands: [[0.0; 4]; 4],
        }
    }
}

/// Frozen cross-crate renderer backend trait (`architecture.md` §8.1).
pub trait MonitorBackend: Send {
    /// Human-readable backend badge (e.g. `"Static D3D11"`, `"Animated D3D11"`, `"D3D11 HW"`, `"wgpu DX12"`).
    fn backend_label(&self) -> &'static str;
    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError>;
    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError>;
    fn apply_property(
        &mut self,
        key: &str,
        value: &serde_json::Value,
    ) -> Result<(), RendererError>;
    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError>;
    fn tick_and_present(&mut self, ctx: &FrameContext) -> Result<RenderOutcome, RendererError>;
    /// Releases swapchains, textures, and Media Foundation / `wgpu` devices completely.
    fn stop_and_free_memory(self: Box<Self>);

    /// Optional live VRAM estimate in bytes for daemon telemetry (`0` if unavailable).
    fn vram_usage_bytes(&self) -> u64 {
        0
    }
}

/// Owned bundle of parameters for constructing a [`MonitorBackend`].
#[derive(Debug, Clone)]
pub struct BackendRequest {
    pub hwnd: isize,
    pub width: u32,
    pub height: u32,
    pub wallpaper: Wallpaper,
    pub override_cfg: PlaybackOverride,
    pub properties: Vec<WallpaperProperty>,
    pub gpu_pref: GpuPreference,
}

impl BackendRequest {
    /// Constructs a backend from this request bundle.
    pub fn build(&self) -> Result<Box<dyn MonitorBackend>, RendererError> {
        create_backend(
            self.hwnd,
            self.width,
            self.height,
            &self.wallpaper,
            &self.override_cfg,
            &self.properties,
            self.gpu_pref,
        )
    }
}

/// Lazily constructs the appropriate [`MonitorBackend`] for `wallpaper`.
///
/// Validation of compatibility status, unsupported extensions (`.pkg`/`.exe`/`.html`),
/// missing media files, and `naga` WGSL syntax/semantics runs **before** creating any GPU
/// device or swapchain so errors fail fast without waking discrete GPUs.
pub fn create_backend(
    hwnd: isize,
    width: u32,
    height: u32,
    wallpaper: &Wallpaper,
    override_cfg: &PlaybackOverride,
    properties: &[WallpaperProperty],
    gpu_pref: GpuPreference,
) -> Result<Box<dyn MonitorBackend>, RendererError> {
    if wallpaper.compat_status == CompatStatus::Unsupported {
        let note = wallpaper
            .compat_note
            .as_deref()
            .unwrap_or("Wallpaper is marked unsupported by the Pure-Rust engine");
        return Err(RendererError::UnsupportedFormat(note.to_string()));
    }

    let entry_path = Path::new(&wallpaper.entry_file);
    if let Some(ext) = entry_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    {
        match ext.as_str() {
            "pkg" => {
                return Err(RendererError::UnsupportedFormat(
                    "Proprietary compiled .pkg scene archives are not supported by the Pure-Rust engine"
                        .to_string(),
                ));
            }
            "exe" | "bat" | "cmd" | "ps1" | "scr" => {
                return Err(RendererError::UnsupportedFormat(
                    "Executable wallpapers are blocked for security".to_string(),
                ));
            }
            "html" | "htm" => {
                return Err(RendererError::UnsupportedFormat(
                    "HTML/Chromium web wallpapers are excluded to guarantee <20 MB RAM"
                        .to_string(),
                ));
            }
            _ => {}
        }
    }

    match wallpaper.kind {
        WallpaperKind::WgslShader => {
            let source = load_wgsl_source(wallpaper)?;
            validate_wgsl_source(&source)?;
            if hwnd == 0 {
                return Err(RendererError::SurfaceInit(
                    "cannot create WGSL shader surface on null HWND (0)".to_string(),
                ));
            }
            let backend = WgslShaderBackend::new(
                hwnd,
                width,
                height,
                source,
                override_cfg,
                properties,
                gpu_pref,
            )?;
            Ok(Box::new(backend))
        }
        WallpaperKind::StaticImage => {
            ensure_file_exists(entry_path)?;
            if hwnd == 0 {
                return Err(RendererError::SurfaceInit(
                    "cannot create static image surface on null HWND (0)".to_string(),
                ));
            }
            let backend = StaticImageBackend::new(
                hwnd,
                width,
                height,
                entry_path.to_path_buf(),
                override_cfg.clone(),
                gpu_pref,
            )?;
            Ok(Box::new(backend))
        }
        WallpaperKind::AnimatedImage => {
            ensure_file_exists(entry_path)?;
            if hwnd == 0 {
                return Err(RendererError::SurfaceInit(
                    "cannot create animated image surface on null HWND (0)".to_string(),
                ));
            }
            let backend = AnimatedImageBackend::new(
                hwnd,
                width,
                height,
                entry_path.to_path_buf(),
                override_cfg.clone(),
                gpu_pref,
            )?;
            Ok(Box::new(backend))
        }
        WallpaperKind::Video => {
            ensure_file_exists(entry_path)?;
            if hwnd == 0 {
                return Err(RendererError::SurfaceInit(
                    "cannot create hardware video surface on null HWND (0)".to_string(),
                ));
            }
            let backend = HwVideoBackend::new(
                hwnd,
                width,
                height,
                entry_path.to_path_buf(),
                override_cfg.clone(),
                gpu_pref,
            )?;
            Ok(Box::new(backend))
        }
    }
}

fn ensure_file_exists(path: &Path) -> Result<(), RendererError> {
    if !path.is_file() {
        return Err(RendererError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("wallpaper media file not found: {}", path.display()),
        )));
    }
    Ok(())
}

fn load_wgsl_source(wallpaper: &Wallpaper) -> Result<String, RendererError> {
    let path = Path::new(&wallpaper.entry_file);
    if path.is_file() {
        return Ok(std::fs::read_to_string(path)?);
    }

    if wallpaper.import_source == ImportSource::Bundled
        && let Some(spec) = BundledShaderSpec::find(&wallpaper.id).or_else(|| {
            wallpaper
                .source_path
                .strip_prefix("bundled://")
                .and_then(BundledShaderSpec::find)
        })
    {
        return Ok(spec.wgsl_source.to_string());
    }

    Err(RendererError::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("WGSL shader file not found: {}", path.display()),
    )))
}

/// Deterministic headless [`MonitorBackend`] for daemon & CLI unit tests (zero GPU/Win32 calls).
#[derive(Debug)]
pub struct MockBackend {
    label: &'static str,
    width: u32,
    height: u32,
    paused: bool,
    override_cfg: PlaybackOverride,
    properties: HashMap<String, serde_json::Value>,
    present_count: u64,
    last_frame_ctx: Option<FrameContext>,
    simulated_device_lost: bool,
    vram_bytes: u64,
    stopped_flag: Option<Arc<AtomicBool>>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new("Mock Headless")
    }
}

impl MockBackend {
    pub fn new(label: &'static str) -> Self {
        Self {
            label,
            width: 1920,
            height: 1080,
            paused: false,
            override_cfg: PlaybackOverride::default(),
            properties: HashMap::new(),
            present_count: 0,
            last_frame_ctx: None,
            simulated_device_lost: false,
            vram_bytes: 4 * 1024 * 1024,
            stopped_flag: None,
        }
    }

    /// Attaches an external flag set to `true` when [`MonitorBackend::stop_and_free_memory`] runs.
    pub fn with_stop_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.stopped_flag = Some(flag);
        self
    }

    /// Sets simulated VRAM usage reported by [`MonitorBackend::vram_usage_bytes`].
    pub fn with_vram_bytes(mut self, bytes: u64) -> Self {
        self.vram_bytes = bytes;
        self
    }

    /// Forces the next [`MonitorBackend::tick_and_present`] call to return [`RenderOutcome::DeviceLost`].
    pub fn trigger_device_lost(&mut self) {
        self.simulated_device_lost = true;
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn present_count(&self) -> u64 {
        self.present_count
    }

    pub fn current_override(&self) -> &PlaybackOverride {
        &self.override_cfg
    }

    pub fn property(&self, key: &str) -> Option<&serde_json::Value> {
        self.properties.get(key)
    }

    pub fn last_frame_ctx(&self) -> Option<&FrameContext> {
        self.last_frame_ctx.as_ref()
    }
}

impl MonitorBackend for MockBackend {
    fn backend_label(&self) -> &'static str {
        self.label
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        self.width = width.max(1);
        self.height = height.max(1);
        Ok(())
    }

    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError> {
        self.override_cfg = ov.clone().clamped();
        Ok(())
    }

    fn apply_property(
        &mut self,
        key: &str,
        value: &serde_json::Value,
    ) -> Result<(), RendererError> {
        self.properties.insert(key.to_string(), value.clone());
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        Ok(())
    }

    fn tick_and_present(&mut self, ctx: &FrameContext) -> Result<RenderOutcome, RendererError> {
        self.last_frame_ctx = Some(ctx.clone());
        if self.simulated_device_lost {
            self.simulated_device_lost = false;
            return Ok(RenderOutcome::DeviceLost);
        }
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }
        self.present_count += 1;
        Ok(RenderOutcome::Presented)
    }

    fn stop_and_free_memory(self: Box<Self>) {
        if let Some(flag) = &self.stopped_flag {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn vram_usage_bytes(&self) -> u64 {
        self.vram_bytes
    }
}
