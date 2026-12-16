//! Windows OS-native hardware-accelerated video playback via Media Foundation
//! (`IMFMediaEngineEx` + `IMFDXGIDeviceManager` + D3D11 zero-copy `TransferVideoFrame`),
//! isolated on a dedicated COM MTA thread (`architecture.md` §1.3 & §7).

use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rwe_core::{GpuPreference, PlaybackOverride};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{RECT, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND_DESC, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11Resource, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_ERR_DECODE,
    MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED, MF_MEDIA_ENGINE_EVENT_CANPLAY,
    MF_MEDIA_ENGINE_EVENT_CANPLAYTHROUGH, MF_MEDIA_ENGINE_EVENT_ENDED,
    MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY,
    MF_MEDIA_ENGINE_EVENT_LOADEDDATA, MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION, MFARGB, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFVideoNormalizedRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_core::{BSTR, HRESULT, Interface, implement};

use crate::backend::{FrameContext, MonitorBackend, RenderOutcome, RendererError};
use crate::d3d11_surface::{D3D11Surface, is_device_lost_hresult};
use crate::static_image::compute_draw_rect;

const MF_E_TOPO_CODEC_NOT_FOUND_RAW: i32 = 0xC00D5212_u32 as i32;
const MF_E_NO_MORE_TYPES_RAW: i32 = 0xC00D36B9_u32 as i32;
const MF_E_UNSUPPORTED_BYTESTREAM_TYPE_RAW: i32 = 0xC00D36C4_u32 as i32;
const MF_E_INVALIDMEDIATYPE_RAW: i32 = 0xC00D36B4_u32 as i32;
const STARTUP_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const PRE_CAPTURE_LEAD_SECS: f64 = 0.20;
const VRAM_POLL_TICK_INTERVAL: u64 = 30;

const CROSSFADE_HLSL: &str = r#"
struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint vid : SV_VertexID) {
    VSOut o;
    float2 uv = float2((vid << 1) & 2, vid & 2);
    o.uv = uv;
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return o;
}

Texture2D texOut : register(t0);
Texture2D texIn  : register(t1);
SamplerState sampLinear : register(s0);

cbuffer CrossfadeParams : register(b0) {
    float alpha;
    float3 _pad;
};

float4 ps_main(VSOut inp) : SV_TARGET {
    float4 a = texOut.Sample(sampLinear, inp.uv);
    float4 b = texIn.Sample(sampLinear, inp.uv);
    return lerp(a, b, alpha);
}
"#;

/// Computes the dual-deck crossfade overlap duration in seconds for a clip of `duration_secs`.
///
/// Returns `None` for non-finite durations or ultra-short clips (`< 2.0s`), which remain on
/// single-deck looping. Otherwise returns `20%` of the clip length clamped to `[0.35s, 0.65s]`.
pub fn compute_loop_crossfade_duration(duration_secs: f64) -> Option<f64> {
    if !duration_secs.is_finite() || duration_secs < 2.0 {
        return None;
    }
    Some((duration_secs * 0.20).clamp(0.35, 0.65))
}

/// Smooth Hermite interpolation over `[0.0, 1.0]`: clamps `t` and evaluates `t * t * (3 - 2 * t)`.
pub fn smoothstep01(t: f32) -> f32 {
    if t.is_nan() {
        return 0.0;
    }
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Computes `(outgoing_volume, incoming_volume)` for crossfade progress `alpha` in `[0.0, 1.0]`.
pub fn compute_crossfade_audio_volumes(base_vol: f64, alpha: f32) -> (f64, f64) {
    let base = if base_vol.is_nan() {
        0.0
    } else {
        base_vol.clamp(0.0, 1.0)
    };
    let a = if alpha.is_nan() {
        0.0
    } else {
        f64::from(alpha.clamp(0.0, 1.0))
    };
    let out_vol = (base * (1.0 - a)).clamp(0.0, 1.0);
    let in_vol = (base * a).clamp(0.0, 1.0);
    (out_vol, in_vol)
}

/// Compiles an HLSL shader stage using system `d3dcompiler_47.dll!D3DCompile`.
fn compile_hlsl(source: &str, entry: &CStr, target: &CStr) -> Result<Vec<u8>, RendererError> {
    windows_core::link!("d3dcompiler_47.dll" "system" fn D3DCompile(
        psrcdata: *const c_void,
        srcdatasize: usize,
        psourcename: *const u8,
        pdefines: *const c_void,
        pinclude: *const c_void,
        pentrypoint: *const u8,
        ptarget: *const u8,
        flags1: u32,
        flags2: u32,
        ppcode: *mut Option<ID3DBlob>,
        pperrormsgs: *mut Option<ID3DBlob>
    ) -> HRESULT);

    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    // D3DCOMPILE_OPTIMIZATION_LEVEL3 = (1 << 15)
    let flags1: u32 = 1 << 15;
    let hr = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            entry.as_ptr().cast(),
            target.as_ptr().cast(),
            flags1,
            0,
            &mut code,
            &mut errs,
        )
    };
    if hr.is_err() {
        let msg = errs
            .as_ref()
            .map(|b| unsafe {
                let ptr = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                if ptr.is_null() || len == 0 {
                    String::new()
                } else {
                    String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
                }
            })
            .unwrap_or_default();
        return Err(RendererError::Win32(format!(
            "D3DCompile({entry:?}, {target:?}) failed: {hr:?} {msg}"
        )));
    }
    let blob = code.ok_or_else(|| {
        RendererError::Win32("D3DCompile succeeded but returned null bytecode blob".to_string())
    })?;
    let bytes = unsafe {
        let ptr = blob.GetBufferPointer() as *const u8;
        let len = blob.GetBufferSize();
        if ptr.is_null() || len == 0 {
            return Err(RendererError::Win32(
                "D3DCompile returned empty bytecode blob".to_string(),
            ));
        }
        std::slice::from_raw_parts(ptr, len).to_vec()
    };
    Ok(bytes)
}

struct CrossfadeTextures {
    width: u32,
    height: u32,
    tex_out: ID3D11Texture2D,
    srv_out: ID3D11ShaderResourceView,
    tex_in: ID3D11Texture2D,
    srv_in: ID3D11ShaderResourceView,
}

/// Lightweight D3D11 fullscreen-triangle smoothstep crossfade shader pipeline (`vs_4_0` + `ps_4_0`).
struct D3D11CrossfadePipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
    blend_state: ID3D11BlendState,
    textures: Option<CrossfadeTextures>,
}

impl D3D11CrossfadePipeline {
    fn new(device: &ID3D11Device) -> Result<Self, RendererError> {
        let vs_bytes = compile_hlsl(CROSSFADE_HLSL, c"vs_main", c"vs_4_0")?;
        let ps_bytes = compile_hlsl(CROSSFADE_HLSL, c"ps_main", c"ps_4_0")?;

        let mut vs_opt: Option<ID3D11VertexShader> = None;
        unsafe {
            device
                .CreateVertexShader(&vs_bytes, None, Some(&mut vs_opt))
                .map_err(|e| {
                    if is_device_lost_hresult(e.code()) {
                        RendererError::DeviceLost(format!("CreateVertexShader device lost: {e}"))
                    } else {
                        RendererError::Win32(format!("CreateVertexShader failed: {e}"))
                    }
                })?;
        }
        let vs = vs_opt.ok_or_else(|| {
            RendererError::Win32("CreateVertexShader returned null".to_string())
        })?;

        let mut ps_opt: Option<ID3D11PixelShader> = None;
        unsafe {
            device
                .CreatePixelShader(&ps_bytes, None, Some(&mut ps_opt))
                .map_err(|e| {
                    if is_device_lost_hresult(e.code()) {
                        RendererError::DeviceLost(format!("CreatePixelShader device lost: {e}"))
                    } else {
                        RendererError::Win32(format!("CreatePixelShader failed: {e}"))
                    }
                })?;
        }
        let ps = ps_opt.ok_or_else(|| {
            RendererError::Win32("CreatePixelShader returned null".to_string())
        })?;

        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let mut sampler_opt: Option<ID3D11SamplerState> = None;
        unsafe {
            device
                .CreateSamplerState(&sampler_desc, Some(&mut sampler_opt))
                .map_err(|e| RendererError::Win32(format!("CreateSamplerState failed: {e}")))?;
        }
        let sampler = sampler_opt.ok_or_else(|| {
            RendererError::Win32("CreateSamplerState returned null".to_string())
        })?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: 16,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_opt: Option<ID3D11Buffer> = None;
        unsafe {
            device
                .CreateBuffer(&cb_desc, None, Some(&mut cb_opt))
                .map_err(|e| RendererError::Win32(format!("CreateBuffer(cbuffer) failed: {e}")))?;
        }
        let cbuffer = cb_opt.ok_or_else(|| {
            RendererError::Win32("CreateBuffer(cbuffer) returned null".to_string())
        })?;

        let rast_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: false.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: false.into(),
            AntialiasedLineEnable: false.into(),
        };
        let mut rast_opt: Option<ID3D11RasterizerState> = None;
        unsafe {
            device
                .CreateRasterizerState(&rast_desc, Some(&mut rast_opt))
                .map_err(|e| {
                    RendererError::Win32(format!("CreateRasterizerState failed: {e}"))
                })?;
        }
        let rasterizer = rast_opt.ok_or_else(|| {
            RendererError::Win32("CreateRasterizerState returned null".to_string())
        })?;

        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: false.into(),
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut blend_opt: Option<ID3D11BlendState> = None;
        unsafe {
            device
                .CreateBlendState(&blend_desc, Some(&mut blend_opt))
                .map_err(|e| RendererError::Win32(format!("CreateBlendState failed: {e}")))?;
        }
        let blend_state = blend_opt.ok_or_else(|| {
            RendererError::Win32("CreateBlendState returned null".to_string())
        })?;

        Ok(Self {
            vs,
            ps,
            sampler,
            cbuffer,
            rasterizer,
            blend_state,
            textures: None,
        })
    }

    fn drop_textures(&mut self) {
        self.textures = None;
    }

    fn ensure_textures(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<&CrossfadeTextures, RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        let needs_alloc = match &self.textures {
            Some(txs) => txs.width != w || txs.height != h,
            None => true,
        };
        if needs_alloc {
            self.textures = None;
            let (tex_out, srv_out) = create_rt_srv_texture(device, w, h)?;
            let (tex_in, srv_in) = create_rt_srv_texture(device, w, h)?;
            self.textures = Some(CrossfadeTextures {
                width: w,
                height: h,
                tex_out,
                srv_out,
                tex_in,
                srv_in,
            });
        }
        self.textures.as_ref().ok_or_else(|| {
            RendererError::Win32("crossfade textures missing after allocation".to_string())
        })
    }

    fn blend_to_target(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        target_tex: &ID3D11Texture2D,
        alpha: f32,
    ) -> Result<(), RendererError> {
        let txs = self.textures.as_ref().ok_or_else(|| {
            RendererError::Win32("crossfade textures not allocated before blend".to_string())
        })?;

        let mut rtv_opt: Option<ID3D11RenderTargetView> = None;
        unsafe {
            device
                .CreateRenderTargetView(target_tex, None, Some(&mut rtv_opt))
                .map_err(|e| {
                    if is_device_lost_hresult(e.code()) {
                        RendererError::DeviceLost(format!(
                            "CreateRenderTargetView device lost: {e}"
                        ))
                    } else {
                        RendererError::Win32(format!("CreateRenderTargetView failed: {e}"))
                    }
                })?;
        }
        let rtv = rtv_opt.ok_or_else(|| {
            RendererError::Win32("CreateRenderTargetView returned null".to_string())
        })?;

        let params: [f32; 4] = [alpha.clamp(0.0, 1.0), 0.0, 0.0, 0.0];
        let cb_res: ID3D11Resource = self
            .cbuffer
            .cast()
            .map_err(|e| RendererError::Win32(format!("cast cbuffer to resource: {e}")))?;

        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: txs.width as f32,
            Height: txs.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        unsafe {
            context.UpdateSubresource(&cb_res, 0, None, params.as_ptr().cast(), 0, 0);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetShaderResources(
                0,
                Some(&[Some(txs.srv_out.clone()), Some(txs.srv_in.clone())]),
            );
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[viewport]));
            context.OMSetBlendState(&self.blend_state, None, 0xFFFF_FFFF);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.Draw(3, 0);

            // CRITICAL D3D11 STATE SAFETY: Unbind RTV and SRVs immediately so backbuffer can be
            // dropped/presented cleanly and Media Foundation TransferVideoFrame can rebind tex_out/tex_in.
            context.OMSetRenderTargets(None, None);
            context.PSSetShaderResources(0, Some(&[None, None]));
        }
        drop(rtv);
        Ok(())
    }
}

fn create_rt_srv_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView), RendererError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };

    let mut tex_opt: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex_opt))
            .map_err(|e| {
                if is_device_lost_hresult(e.code()) {
                    RendererError::DeviceLost(format!(
                        "CreateTexture2D(crossfade) device lost: {e}"
                    ))
                } else {
                    RendererError::Win32(format!("CreateTexture2D(crossfade) failed: {e}"))
                }
            })?;
    }
    let tex = tex_opt.ok_or_else(|| {
        RendererError::Win32("CreateTexture2D(crossfade) returned null".to_string())
    })?;

    let mut srv_opt: Option<ID3D11ShaderResourceView> = None;
    unsafe {
        device
            .CreateShaderResourceView(&tex, None, Some(&mut srv_opt))
            .map_err(|e| {
                if is_device_lost_hresult(e.code()) {
                    RendererError::DeviceLost(format!(
                        "CreateShaderResourceView(crossfade) device lost: {e}"
                    ))
                } else {
                    RendererError::Win32(format!("CreateShaderResourceView(crossfade) failed: {e}"))
                }
            })?;
    }
    let srv = srv_opt.ok_or_else(|| {
        RendererError::Win32("CreateShaderResourceView(crossfade) returned null".to_string())
    })?;

    Ok((tex, srv))
}

/// Offscreen GPU smoke test verifying `d3dcompiler_47.dll!D3DCompile`, HLSL shader creation,
/// offscreen texture/SRV creation, and fullscreen-triangle crossfade draw on a real D3D11 device.
pub fn smoke_test_crossfade_pipeline_offscreen() -> Result<(), RendererError> {
    let surface = D3D11Surface::new_offscreen(64, 64, GpuPreference::AutoLowPower)?;
    let mut pipeline = D3D11CrossfadePipeline::new(surface.device())?;
    pipeline.ensure_textures(surface.device(), 64, 64)?;
    let (target_tex, _target_srv) = create_rt_srv_texture(surface.device(), 64, 64)?;
    pipeline.blend_to_target(surface.device(), surface.context(), &target_tex, 0.5)?;
    unsafe {
        surface.context().Flush();
    }
    pipeline.drop_textures();
    Ok(())
}

/// Pure video alignment + Span `uv_rect` helper computing zero-copy `TransferVideoFrame`
/// normalized source crop and destination pixel rectangle.
pub fn compute_video_transfer_rects(
    video_w: u32,
    video_h: u32,
    dst_w: u32,
    dst_h: u32,
    ov: &PlaybackOverride,
    uv_rect: [f32; 4],
) -> (MFVideoNormalizedRect, RECT) {
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let draw = compute_draw_rect(
        video_w.max(1),
        video_h.max(1),
        dw,
        dh,
        ov.alignment,
        ov.position_x,
        ov.position_y,
        uv_rect,
    );

    let vx0 = uv_rect[0] * draw.canvas_w;
    let vx1 = uv_rect[2] * draw.canvas_w;
    let vy0 = uv_rect[1] * draw.canvas_h;
    let vy1 = uv_rect[3] * draw.canvas_h;
    let vw = (vx1 - vx0).abs().max(1e-4);
    let vh = (vy1 - vy0).abs().max(1e-4);

    let ix0 = vx0.max(draw.draw_x);
    let ix1 = vx1.min(draw.draw_x + draw.draw_w);
    let iy0 = vy0.max(draw.draw_y);
    let iy1 = vy1.min(draw.draw_y + draw.draw_h);

    if ix1 <= ix0 || iy1 <= iy0 {
        return (
            MFVideoNormalizedRect {
                left: 0.0,
                top: 0.0,
                right: 1.0,
                bottom: 1.0,
            },
            RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
        );
    }

    let src_left = ((ix0 - draw.draw_x) / draw.draw_w.max(1e-4)).clamp(0.0, 1.0);
    let src_right = ((ix1 - draw.draw_x) / draw.draw_w.max(1e-4)).clamp(src_left, 1.0);
    let src_top = ((iy0 - draw.draw_y) / draw.draw_h.max(1e-4)).clamp(0.0, 1.0);
    let src_bottom = ((iy1 - draw.draw_y) / draw.draw_h.max(1e-4)).clamp(src_top, 1.0);

    let dst_left = (((ix0 - vx0) / vw) * (dw as f32))
        .round()
        .clamp(0.0, dw as f32) as i32;
    let dst_right = (((ix1 - vx0) / vw) * (dw as f32))
        .round()
        .clamp(dst_left as f32, dw as f32) as i32;
    let dst_top = (((iy0 - vy0) / vh) * (dh as f32))
        .round()
        .clamp(0.0, dh as f32) as i32;
    let dst_bottom = (((iy1 - vy0) / vh) * (dh as f32))
        .round()
        .clamp(dst_top as f32, dh as f32) as i32;

    (
        MFVideoNormalizedRect {
            left: src_left,
            top: src_top,
            right: src_right,
            bottom: src_bottom,
        },
        RECT {
            left: dst_left,
            top: dst_top,
            right: dst_right,
            bottom: dst_bottom,
        },
    )
}

/// Converts a Media Foundation error code + extended HRESULT into an actionable [`RendererError`],
/// surfacing clear Windows codec-pack guidance when HEVC/AV1/VP9 codecs are missing.
pub fn diagnose_mf_error(extended_hr: i32, media_err_code: u16, path: &Path) -> RendererError {
    let ext_lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_codec_error = matches!(
        extended_hr,
        MF_E_TOPO_CODEC_NOT_FOUND_RAW
            | MF_E_NO_MORE_TYPES_RAW
            | MF_E_UNSUPPORTED_BYTESTREAM_TYPE_RAW
            | MF_E_INVALIDMEDIATYPE_RAW
    ) || media_err_code == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 as u16
        || media_err_code == MF_MEDIA_ENGINE_ERR_DECODE.0 as u16;

    if is_codec_error {
        let hint = match ext_lower.as_str() {
            "webm" => "Install Microsoft 'VP9 Video Extensions' or 'AV1 Video Extension' from Microsoft Store, or re-encode to H.264 MP4.",
            "mkv" => "Windows Media Foundation requires compatible container/codec extensions (HEVC/VP9/AV1) from Microsoft Store, or remux to H.264 MP4.",
            "hevc" | "h265" | "mov" | "mp4" => {
                "If this file uses HEVC (H.265) or AV1, install Microsoft 'HEVC Video Extensions' / 'AV1 Video Extension' from Microsoft Store, or convert to H.264."
            }
            _ => "Ensure the required Windows Media Foundation codec extension (H.264/HEVC/VP9/AV1) is installed.",
        };
        RendererError::CodecUnavailable(format!(
            "Windows Media Foundation cannot decode '{}' (code={media_err_code}, hr={:#010x}). {hint}",
            path.display(),
            extended_hr as u32
        ))
    } else {
        RendererError::MediaDecode(format!(
            "Media Foundation playback error for '{}' (code={media_err_code}, hr={:#010x})",
            path.display(),
            extended_hr as u32
        ))
    }
}

/// Strips the `\\?\` verbatim Windows path prefix that can confuse Media Foundation URL resolvers.
pub fn normalize_mf_source_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw.into_owned()
    }
}

struct NotifyShared {
    ready: AtomicBool,
    first_frame_ready: AtomicBool,
    ended: AtomicBool,
    error_code: AtomicU32,
    extended_hr: AtomicI32,
    mu: Mutex<()>,
    cv: Condvar,
}

impl NotifyShared {
    fn new() -> Self {
        Self {
            ready: AtomicBool::new(false),
            first_frame_ready: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            error_code: AtomicU32::new(0),
            extended_hr: AtomicI32::new(0),
            mu: Mutex::new(()),
            cv: Condvar::new(),
        }
    }

    fn signal(&self) {
        let _guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }
}

#[implement(IMFMediaEngineNotify)]
struct MediaEngineNotify {
    shared: Arc<NotifyShared>,
}

impl IMFMediaEngineNotify_Impl for MediaEngineNotify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> windows_core::Result<()> {
        let ev = event as i32;
        if ev == MF_MEDIA_ENGINE_EVENT_CANPLAY.0
            || ev == MF_MEDIA_ENGINE_EVENT_CANPLAYTHROUGH.0
            || ev == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0
            || ev == MF_MEDIA_ENGINE_EVENT_LOADEDDATA.0
        {
            self.shared.ready.store(true, Ordering::Release);
            self.shared.signal();
        } else if ev == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0 {
            self.shared.ready.store(true, Ordering::Release);
            self.shared.first_frame_ready.store(true, Ordering::Release);
            self.shared.signal();
        } else if ev == MF_MEDIA_ENGINE_EVENT_ENDED.0 {
            self.shared.ended.store(true, Ordering::Release);
        } else if ev == MF_MEDIA_ENGINE_EVENT_ERROR.0 {
            self.shared
                .error_code
                .store(param1 as u32, Ordering::Release);
            self.shared
                .extended_hr
                .store(param2 as i32, Ordering::Release);
            self.shared.signal();
        }
        Ok(())
    }
}

enum VideoCommand {
    Resize {
        width: u32,
        height: u32,
        reply: Sender<Result<(), RendererError>>,
    },
    ApplyOverride {
        ov: PlaybackOverride,
        reply: Sender<Result<(), RendererError>>,
    },
    SetPaused {
        paused: bool,
        reply: Sender<Result<(), RendererError>>,
    },
    Tick {
        uv_rect: [f32; 4],
        reply: Sender<Result<RenderOutcome, RendererError>>,
    },
    Shutdown {
        reply: Sender<()>,
    },
}

struct InitArgs {
    hwnd: isize,
    width: u32,
    height: u32,
    path: PathBuf,
    override_cfg: PlaybackOverride,
    gpu_pref: GpuPreference,
}

/// Hardware-accelerated Media Foundation video backend (`D3D11 HW`).
///
/// Runs all COM / Media Foundation / DXVA operations on a dedicated COM MTA thread, uses
/// zero-copy `TransferVideoFrame` into the DXGI flip-model backbuffer, and explicitly mutes,
/// pauses, and shuts down active streams on pause/stop so Windows sleep is never blocked.
pub struct HwVideoBackend {
    cmd_tx: Option<Sender<VideoCommand>>,
    worker: Option<JoinHandle<()>>,
    cached_vram_bytes: Arc<AtomicU64>,
    paused: bool,
}

impl HwVideoBackend {
    pub fn new(
        hwnd: isize,
        width: u32,
        height: u32,
        path: PathBuf,
        override_cfg: PlaybackOverride,
        gpu_pref: GpuPreference,
    ) -> Result<Self, RendererError> {
        let (cmd_tx, cmd_rx) = mpsc::channel::<VideoCommand>();
        let (init_tx, init_rx) = mpsc::channel::<Result<(), RendererError>>();
        let cached_vram_bytes = Arc::new(AtomicU64::new(0));
        let worker_vram = Arc::clone(&cached_vram_bytes);

        let args = InitArgs {
            hwnd,
            width: width.max(1),
            height: height.max(1),
            path,
            override_cfg: override_cfg.clamped(),
            gpu_pref,
        };

        let worker = thread::Builder::new()
            .name("rwe-mf-hw-video".to_string())
            .spawn(move || {
                mf_mta_worker_main(args, cmd_rx, init_tx, worker_vram);
            })
            .map_err(|e| {
                RendererError::SurfaceInit(format!("failed to spawn Media Foundation thread: {e}"))
            })?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                cmd_tx: Some(cmd_tx),
                worker: Some(worker),
                cached_vram_bytes,
                paused: false,
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err(RendererError::SurfaceInit(
                    "Media Foundation worker terminated during initialization".to_string(),
                ))
            }
        }
    }

    fn shutdown_worker(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let (reply_tx, reply_rx) = mpsc::channel();
            if tx.send(VideoCommand::Shutdown { reply: reply_tx }).is_ok() {
                let _ = reply_rx.recv_timeout(Duration::from_secs(3));
            }
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl MonitorBackend for HwVideoBackend {
    fn backend_label(&self) -> &'static str {
        "D3D11 HW"
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        let Some(tx) = &self.cmd_tx else {
            return Ok(());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(VideoCommand::Resize {
            width: width.max(1),
            height: height.max(1),
            reply: reply_tx,
        })
        .map_err(|_| RendererError::DeviceLost("video worker disconnected".to_string()))?;
        reply_rx
            .recv()
            .map_err(|_| RendererError::DeviceLost("video worker dropped reply".to_string()))?
    }

    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError> {
        let Some(tx) = &self.cmd_tx else {
            return Ok(());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(VideoCommand::ApplyOverride {
            ov: ov.clone().clamped(),
            reply: reply_tx,
        })
        .map_err(|_| RendererError::DeviceLost("video worker disconnected".to_string()))?;
        reply_rx
            .recv()
            .map_err(|_| RendererError::DeviceLost("video worker dropped reply".to_string()))?
    }

    fn apply_property(
        &mut self,
        _key: &str,
        _value: &serde_json::Value,
    ) -> Result<(), RendererError> {
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        let Some(tx) = &self.cmd_tx else {
            return Ok(());
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(VideoCommand::SetPaused {
            paused,
            reply: reply_tx,
        })
        .map_err(|_| RendererError::DeviceLost("video worker disconnected".to_string()))?;
        reply_rx
            .recv()
            .map_err(|_| RendererError::DeviceLost("video worker dropped reply".to_string()))?
    }

    fn tick_and_present(&mut self, ctx: &FrameContext) -> Result<RenderOutcome, RendererError> {
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }
        let Some(tx) = &self.cmd_tx else {
            return Ok(RenderOutcome::IdleNoRedraw);
        };
        let (reply_tx, reply_rx) = mpsc::channel();
        tx.send(VideoCommand::Tick {
            uv_rect: ctx.uv_rect,
            reply: reply_tx,
        })
        .map_err(|_| RendererError::DeviceLost("video worker disconnected".to_string()))?;
        reply_rx
            .recv()
            .map_err(|_| RendererError::DeviceLost("video worker dropped reply".to_string()))?
    }

    fn stop_and_free_memory(mut self: Box<Self>) {
        self.shutdown_worker();
    }

    fn vram_usage_bytes(&self) -> u64 {
        self.cached_vram_bytes.load(Ordering::Relaxed)
    }
}

impl Drop for HwVideoBackend {
    fn drop(&mut self) {
        self.shutdown_worker();
    }
}

struct MtaComGuard {
    should_uninit_com: bool,
    mf_started: bool,
}

impl MtaComGuard {
    fn init() -> Result<Self, RendererError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let should_uninit_com = if hr == S_OK || hr == S_FALSE {
            true
        } else if hr == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(RendererError::Win32(format!(
                "CoInitializeEx(COINIT_MULTITHREADED) failed: {hr:?}"
            )));
        };

        if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if should_uninit_com {
                unsafe { CoUninitialize() };
            }
            return Err(RendererError::Win32(format!("MFStartup failed: {err}")));
        }

        Ok(Self {
            should_uninit_com,
            mf_started: true,
        })
    }
}

impl Drop for MtaComGuard {
    fn drop(&mut self) {
        if self.mf_started {
            unsafe {
                let _ = MFShutdown();
            }
        }
        if self.should_uninit_com {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct VideoDeck {
    engine: IMFMediaEngineEx,
    notify_shared: Arc<NotifyShared>,
}

impl VideoDeck {
    fn create(
        factory: &IMFMediaEngineClassFactory,
        dxgi_manager: &IMFDXGIDeviceManager,
    ) -> Result<Self, RendererError> {
        let notify_shared = Arc::new(NotifyShared::new());
        let notify_iface: IMFMediaEngineNotify = MediaEngineNotify {
            shared: Arc::clone(&notify_shared),
        }
        .into();

        let mut attrs_opt: Option<IMFAttributes> = None;
        unsafe {
            MFCreateAttributes(&mut attrs_opt, 4)
                .map_err(|e| RendererError::Win32(format!("MFCreateAttributes: {e}")))?;
        }
        let attrs = attrs_opt
            .ok_or_else(|| RendererError::Win32("MFCreateAttributes returned null".to_string()))?;

        unsafe {
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify_iface)
                .map_err(|e| RendererError::Win32(format!("SetUnknown(CALLBACK): {e}")))?;
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, dxgi_manager)
                .map_err(|e| RendererError::Win32(format!("SetUnknown(DXGI_MANAGER): {e}")))?;
            attrs
                .SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )
                .map_err(|e| RendererError::Win32(format!("SetUINT32(OUTPUT_FORMAT): {e}")))?;
        }

        let engine_base: IMFMediaEngine = unsafe { factory.CreateInstance(0, &attrs) }.map_err(
            |e| RendererError::Win32(format!("IMFMediaEngineClassFactory::CreateInstance: {e}")),
        )?;
        let engine: IMFMediaEngineEx = engine_base
            .cast()
            .map_err(|e| RendererError::Win32(format!("QueryInterface(IMFMediaEngineEx): {e}")))?;

        Ok(Self {
            engine,
            notify_shared,
        })
    }

    fn on_video_stream_tick(&self) -> HRESULT {
        let base_engine: &IMFMediaEngine = &self.engine;
        let mut pts: i64 = i64::MIN;
        unsafe {
            (Interface::vtable(base_engine).OnVideoStreamTick)(
                Interface::as_raw(base_engine),
                &mut pts,
            )
        }
    }

    fn transfer_video_frame(
        &self,
        dst: &ID3D11Texture2D,
        src_norm: &MFVideoNormalizedRect,
        dst_rect: &RECT,
        border: &MFARGB,
    ) -> Result<(), RendererError> {
        let transfer_res = unsafe {
            self.engine
                .TransferVideoFrame(dst, Some(src_norm), dst_rect, Some(border))
        };
        if let Err(err) = transfer_res {
            if is_device_lost_hresult(err.code()) {
                return Err(RendererError::DeviceLost(format!(
                    "IMFMediaEngine::TransferVideoFrame device lost: {err}"
                )));
            }
            return Err(RendererError::Win32(format!(
                "IMFMediaEngine::TransferVideoFrame failed: {err}"
            )));
        }
        Ok(())
    }

    fn current_time(&self) -> f64 {
        unsafe { self.engine.GetCurrentTime() }
    }

    fn duration(&self) -> f64 {
        unsafe { self.engine.GetDuration() }
    }

    fn is_ended(&self) -> bool {
        self.notify_shared.ended.load(Ordering::Acquire) || unsafe { self.engine.IsEnded() }.as_bool()
    }

    fn is_ready(&self) -> bool {
        self.notify_shared.ready.load(Ordering::Acquire)
            && self.notify_shared.error_code.load(Ordering::Acquire) == 0
    }

    fn error_code(&self) -> u32 {
        self.notify_shared.error_code.load(Ordering::Acquire)
    }

    fn read_extended_error_hr(&self) -> i32 {
        let notified = self.notify_shared.extended_hr.load(Ordering::Acquire);
        if notified != 0 {
            return notified;
        }
        if let Ok(err_obj) = unsafe { self.engine.GetError() }
            && let Err(ext) = unsafe { err_obj.GetExtendedErrorCode() }
        {
            return ext.code().0;
        }
        0
    }

    fn set_rate(&self, rate: f64) {
        unsafe {
            let _ = self.engine.SetDefaultPlaybackRate(rate);
            let _ = self.engine.SetPlaybackRate(rate);
        }
    }

    fn set_audio(&self, muted: bool, vol: f64) {
        unsafe {
            let _ = self.engine.SetMuted(muted);
            let _ = self.engine.SetVolume(vol);
        }
    }

    fn pause_and_mute(&self) {
        unsafe {
            let _ = self.engine.SetMuted(true);
            let _ = self.engine.SetVolume(0.0);
            let _ = self.engine.Pause();
        }
    }

    fn reset_to_start_paused(&self) {
        self.pause_and_mute();
        self.notify_shared.ended.store(false, Ordering::Release);
        unsafe {
            let _ = self.engine.SetCurrentTime(0.0);
        }
    }

    fn shutdown(&self) {
        self.pause_and_mute();
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

enum CrossfadePhase {
    Idle,
    PreCapture {
        out_has_frame: bool,
    },
    Crossfading {
        out_has_frame: bool,
        in_has_frame: bool,
        entered_at: Instant,
        xfade_started_at: Option<Instant>,
        last_outgoing_time: f64,
    },
}

struct MfSession {
    surface: D3D11Surface,
    dxgi_manager: IMFDXGIDeviceManager,
    factory: IMFMediaEngineClassFactory,
    decks: [Option<VideoDeck>; 2],
    active_idx: usize,
    crossfade_pipeline: Option<D3D11CrossfadePipeline>,
    phase: CrossfadePhase,
    duration_secs: Option<f64>,
    xfade_secs: Option<f64>,
    dual_deck_disabled: bool,
    path: PathBuf,
    override_cfg: PlaybackOverride,
    paused: bool,
    paused_at: Option<Instant>,
    video_w: u32,
    video_h: u32,
}

impl MfSession {
    fn new(args: InitArgs) -> Result<Self, RendererError> {
        let surface = D3D11Surface::new(args.hwnd, args.width, args.height, args.gpu_pref, true)?;

        let mut reset_token = 0u32;
        let mut dxgi_manager_opt: Option<IMFDXGIDeviceManager> = None;
        unsafe {
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_manager_opt)
                .map_err(|e| RendererError::Win32(format!("MFCreateDXGIDeviceManager: {e}")))?;
        }
        let dxgi_manager = dxgi_manager_opt.ok_or_else(|| {
            RendererError::Win32("MFCreateDXGIDeviceManager returned null".to_string())
        })?;
        unsafe {
            dxgi_manager
                .ResetDevice(surface.device(), reset_token)
                .map_err(|e| {
                    RendererError::Win32(format!("IMFDXGIDeviceManager::ResetDevice: {e}"))
                })?;
        }

        let factory: IMFMediaEngineClassFactory =
            unsafe { CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| {
                    RendererError::Win32(format!("CoCreateInstance(MFMediaEngineClassFactory): {e}"))
                })?;

        let deck0 = VideoDeck::create(&factory, &dxgi_manager)?;

        let mut session = Self {
            surface,
            dxgi_manager,
            factory,
            decks: [Some(deck0), None],
            active_idx: 0,
            crossfade_pipeline: None,
            phase: CrossfadePhase::Idle,
            duration_secs: None,
            xfade_secs: None,
            dual_deck_disabled: false,
            path: args.path,
            override_cfg: args.override_cfg,
            paused: false,
            paused_at: None,
            video_w: args.width,
            video_h: args.height,
        };

        session.configure_initial_playback()?;
        session.try_init_dual_deck();
        Ok(session)
    }

    fn standby_idx(&self) -> usize {
        1 - self.active_idx
    }

    fn playback_rate(&self) -> f64 {
        self.override_cfg.playback_rate.clamp(0.25, 2.0) as f64
    }

    fn should_mute(&self) -> bool {
        self.paused || self.override_cfg.muted || self.override_cfg.volume == 0
    }

    fn target_volume(&self) -> f64 {
        if self.should_mute() {
            0.0
        } else {
            (self.override_cfg.volume as f64 / 100.0).clamp(0.0, 1.0)
        }
    }

    fn xfade_wall_secs(&self, xfade_media_secs: f64) -> f64 {
        (xfade_media_secs / self.playback_rate()).max(0.10)
    }

    fn configure_initial_playback(&mut self) -> Result<(), RendererError> {
        let normalized_path = normalize_mf_source_path(&self.path);
        let bstr_url = BSTR::from(normalized_path.as_str());

        let deck0 = self.decks[0].as_ref().ok_or_else(|| {
            RendererError::Win32("video deck 0 not initialized".to_string())
        })?;
        unsafe {
            let _ = deck0.engine.SetLoop(true);
            let _ = deck0.engine.SetAutoPlay(false);
        }
        self.apply_audio_and_rate();

        let deck0 = self.decks[0].as_ref().ok_or_else(|| {
            RendererError::Win32("video deck 0 missing before Load".to_string())
        })?;
        unsafe {
            deck0
                .engine
                .SetSource(&bstr_url)
                .map_err(|e| diagnose_mf_error(e.code().0, 0, &self.path))?;
            deck0
                .engine
                .Load()
                .map_err(|e| diagnose_mf_error(e.code().0, 0, &self.path))?;
        }

        // Wait boundedly for metadata/canplay or an immediate codec/decode error.
        let deadline = Instant::now() + STARTUP_WAIT_TIMEOUT;
        let mut guard = deck0
            .notify_shared
            .mu
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while !deck0.notify_shared.ready.load(Ordering::Acquire)
            && deck0.notify_shared.error_code.load(Ordering::Acquire) == 0
        {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next_guard, wait_res) = deck0
                .notify_shared
                .cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
            if wait_res.timed_out() {
                break;
            }
        }
        drop(guard);

        let err_code = deck0.error_code();
        if err_code != 0 {
            let ext_hr = deck0.read_extended_error_hr();
            return Err(diagnose_mf_error(ext_hr, err_code as u16, &self.path));
        }

        self.refresh_native_video_size();

        let deck0 = self.decks[0].as_ref().ok_or_else(|| {
            RendererError::Win32("video deck 0 missing before Play".to_string())
        })?;
        unsafe {
            if let Err(err) = deck0.engine.Play() {
                let ext_hr = deck0.read_extended_error_hr();
                let hr = if ext_hr != 0 { ext_hr } else { err.code().0 };
                return Err(diagnose_mf_error(hr, err_code as u16, &self.path));
            }
        }

        info!(
            path = %self.path.display(),
            video_w = self.video_w,
            video_h = self.video_h,
            "Media Foundation HW video playback started"
        );
        Ok(())
    }

    /// Queries clip duration (lazily if not yet known at startup) and asynchronously spawns
    /// Standby Deck 1 + D3D11 crossfade pipeline when eligible (`duration >= 2.0s`).
    fn try_init_dual_deck(&mut self) {
        if self.dual_deck_disabled || self.duration_secs.is_some() {
            return;
        }
        let Some(active) = self.decks[self.active_idx].as_ref() else {
            return;
        };
        let duration = active.duration();
        if !duration.is_finite() || duration <= 0.0 {
            return;
        }
        self.duration_secs = Some(duration);
        let Some(xfade_sec) = compute_loop_crossfade_duration(duration) else {
            debug!(
                duration,
                "Video clip shorter than 2.0s; staying on single-deck loop"
            );
            return;
        };
        self.xfade_secs = Some(xfade_sec);

        // Compile D3D11 smoothstep crossfade shader once.
        if self.crossfade_pipeline.is_none() {
            match D3D11CrossfadePipeline::new(self.surface.device()) {
                Ok(pipe) => {
                    self.crossfade_pipeline = Some(pipe);
                }
                Err(err) => {
                    warn!(
                        error = %err,
                        "Failed to initialize D3D11 crossfade pipeline; degrading to single-deck loop"
                    );
                    self.dual_deck_disabled = true;
                    return;
                }
            }
        }

        // Spawn Standby Deck 1 non-blockingly on the SAME IMFDXGIDeviceManager.
        let standby_idx = self.standby_idx();
        if self.decks[standby_idx].is_none() {
            match self.create_standby_deck() {
                Ok(deck) => {
                    self.decks[standby_idx] = Some(deck);
                    debug!(
                        duration,
                        xfade_sec,
                        "Dual-deck pre-cued crossfade armed (standby deck loading in background)"
                    );
                }
                Err(err) => {
                    warn!(
                        error = %err,
                        "Failed to create standby Media Foundation deck; degrading to single-deck loop"
                    );
                    self.dual_deck_disabled = true;
                    self.crossfade_pipeline = None;
                }
            }
        }
    }

    fn create_standby_deck(&self) -> Result<VideoDeck, RendererError> {
        let deck = VideoDeck::create(&self.factory, &self.dxgi_manager)?;
        let normalized_path = normalize_mf_source_path(&self.path);
        let bstr_url = BSTR::from(normalized_path.as_str());
        let rate = self.playback_rate();

        unsafe {
            let _ = deck.engine.SetLoop(true);
            let _ = deck.engine.SetAutoPlay(false);
        }
        deck.set_rate(rate);
        deck.set_audio(true, 0.0);
        unsafe {
            deck.engine
                .SetSource(&bstr_url)
                .map_err(|e| RendererError::Win32(format!("standby SetSource failed: {e}")))?;
            deck.engine
                .Load()
                .map_err(|e| RendererError::Win32(format!("standby Load failed: {e}")))?;
        }
        Ok(deck)
    }

    fn disable_dual_deck(&mut self, reason: &str) {
        if !self.dual_deck_disabled {
            warn!("{reason}; degrading seamlessly to single-deck loop");
        }
        let standby_idx = self.standby_idx();
        if let Some(standby) = self.decks[standby_idx].take() {
            standby.shutdown();
        }
        self.crossfade_pipeline = None;
        self.phase = CrossfadePhase::Idle;
        self.dual_deck_disabled = true;
        self.apply_audio_and_rate();
    }

    fn abort_crossfade_to_idle(&mut self) {
        let standby_idx = self.standby_idx();
        if let Some(standby) = self.decks[standby_idx].as_ref() {
            standby.reset_to_start_paused();
        }
        self.phase = CrossfadePhase::Idle;
        self.apply_audio_and_rate();
    }

    fn refresh_native_video_size(&mut self) {
        let Some(active) = self.decks[self.active_idx].as_ref() else {
            return;
        };
        let mut cx = 0u32;
        let mut cy = 0u32;
        if unsafe { active.engine.GetNativeVideoSize(Some(&mut cx), Some(&mut cy)) }.is_ok()
            && cx > 0
            && cy > 0
        {
            self.video_w = cx;
            self.video_h = cy;
        }
    }

    fn apply_audio_and_rate(&self) {
        let rate = self.playback_rate();
        let should_mute = self.should_mute();
        let base_vol = self.target_volume();
        let standby_idx = self.standby_idx();

        if let Some(active) = self.decks[self.active_idx].as_ref() {
            active.set_rate(rate);
        }
        if let Some(standby) = self.decks[standby_idx].as_ref() {
            standby.set_rate(rate);
        }

        match &self.phase {
            CrossfadePhase::Crossfading {
                xfade_started_at, ..
            } => {
                let alpha = match (xfade_started_at, self.xfade_secs) {
                    (Some(started), Some(xfade_media)) => {
                        let wall = self.xfade_wall_secs(xfade_media);
                        smoothstep01((started.elapsed().as_secs_f64() / wall) as f32)
                    }
                    _ => 0.0,
                };
                if should_mute {
                    if let Some(active) = self.decks[self.active_idx].as_ref() {
                        active.set_audio(true, 0.0);
                    }
                    if let Some(standby) = self.decks[standby_idx].as_ref() {
                        standby.set_audio(true, 0.0);
                    }
                } else {
                    let (out_vol, in_vol) = compute_crossfade_audio_volumes(base_vol, alpha);
                    if let Some(active) = self.decks[self.active_idx].as_ref() {
                        active.set_audio(false, out_vol);
                    }
                    if let Some(standby) = self.decks[standby_idx].as_ref() {
                        standby.set_audio(false, in_vol);
                    }
                }
            }
            CrossfadePhase::Idle | CrossfadePhase::PreCapture { .. } => {
                if let Some(active) = self.decks[self.active_idx].as_ref() {
                    active.set_audio(should_mute, base_vol);
                }
                if let Some(standby) = self.decks[standby_idx].as_ref() {
                    standby.set_audio(true, 0.0);
                }
            }
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        let (cur_w, cur_h) = self.surface.dimensions();
        if width.max(1) == cur_w && height.max(1) == cur_h {
            return Ok(());
        }
        // Reset crossfade state and drop all crossfade textures/SRVs BEFORE ResizeBuffers.
        if matches!(self.phase, CrossfadePhase::Crossfading { .. }) {
            self.abort_crossfade_to_idle();
        } else {
            self.phase = CrossfadePhase::Idle;
        }
        if let Some(pipe) = &mut self.crossfade_pipeline {
            pipe.drop_textures();
        }
        self.surface.resize(width, height)
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        if paused {
            self.paused_at = Some(Instant::now());
            // Explicitly mute AND pause BOTH decks so Windows power requests drop to 0 (sleep-safe!).
            for deck in self.decks.iter().flatten() {
                deck.pause_and_mute();
            }
        } else {
            if let Some(paused_since) = self.paused_at.take() {
                let pause_dur = paused_since.elapsed();
                if let CrossfadePhase::Crossfading {
                    entered_at,
                    xfade_started_at,
                    ..
                } = &mut self.phase
                {
                    *entered_at += pause_dur;
                    if let Some(started) = xfade_started_at {
                        *started += pause_dur;
                    }
                }
            }
            self.apply_audio_and_rate();
            if let Some(active) = self.decks[self.active_idx].as_ref() {
                unsafe {
                    if let Err(err) = active.engine.Play() {
                        warn!("IMFMediaEngine::Play on active deck resume failed: {err}");
                    }
                }
            }
            if matches!(self.phase, CrossfadePhase::Crossfading { .. })
                && let Some(standby) = self.decks[self.standby_idx()].as_ref()
            {
                unsafe {
                    if let Err(err) = standby.engine.Play() {
                        warn!("IMFMediaEngine::Play on standby deck resume failed: {err}");
                    }
                }
            }
        }
        Ok(())
    }

    fn start_standby_for_crossfade(&self) -> Result<(), RendererError> {
        let standby = self.decks[self.standby_idx()].as_ref().ok_or_else(|| {
            RendererError::Win32("standby deck missing on crossfade start".to_string())
        })?;
        standby.notify_shared.ended.store(false, Ordering::Release);
        let standby_time = standby.current_time();
        if !standby_time.is_finite() || standby_time > 0.15 {
            unsafe {
                let _ = standby.engine.SetCurrentTime(0.0);
            }
        }
        standby.set_rate(self.playback_rate());
        standby.set_audio(self.should_mute(), 0.0);
        unsafe {
            standby
                .engine
                .Play()
                .map_err(|e| RendererError::Win32(format!("standby Play failed: {e}")))?;
        }
        Ok(())
    }

    fn copy_tex_to_backbuffer_and_present(
        &self,
        src_tex: &ID3D11Texture2D,
    ) -> Result<RenderOutcome, RendererError> {
        let backbuffer = match self.surface.backbuffer_texture() {
            Ok(bb) => bb,
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(other) => return Err(other),
        };
        let src_res: ID3D11Resource = src_tex
            .cast()
            .map_err(|e| RendererError::Win32(format!("cast crossfade tex to resource: {e}")))?;
        let bb_res: ID3D11Resource = backbuffer
            .cast()
            .map_err(|e| RendererError::Win32(format!("cast backbuffer to resource: {e}")))?;
        unsafe {
            self.surface.context().CopyResource(&bb_res, &src_res);
        }
        drop(bb_res);
        drop(src_res);
        drop(backbuffer);
        self.surface.present(0)
    }

    fn check_standby_health(&mut self) -> bool {
        if self.dual_deck_disabled || self.crossfade_pipeline.is_none() || self.xfade_secs.is_none()
        {
            return false;
        }
        let standby_idx = self.standby_idx();
        let Some(standby) = self.decks[standby_idx].as_ref() else {
            return false;
        };
        let err_code = standby.error_code();
        if err_code != 0 {
            let ext_hr = standby.read_extended_error_hr();
            let reason = format!(
                "Standby Media Foundation deck errored (code={err_code}, hr={:#010x})",
                ext_hr as u32
            );
            self.disable_dual_deck(&reason);
            return false;
        }
        standby.is_ready()
    }

    fn tick(&mut self, uv_rect: [f32; 4]) -> Result<RenderOutcome, RendererError> {
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }

        // Check fatal errors on active deck first.
        {
            let active = self.decks[self.active_idx].as_ref().ok_or_else(|| {
                RendererError::Win32("active video deck missing".to_string())
            })?;
            let err_code = active.error_code();
            if err_code != 0 {
                let ext_hr = active.read_extended_error_hr();
                if is_device_lost_hresult(HRESULT(ext_hr)) {
                    return Ok(RenderOutcome::DeviceLost);
                }
                return Err(diagnose_mf_error(ext_hr, err_code as u16, &self.path));
            }
        }

        // Lazily arm dual-deck crossfade once metadata duration is available.
        if self.duration_secs.is_none() && !self.dual_deck_disabled {
            self.try_init_dual_deck();
        }

        if self.video_w == 0 || self.video_h == 0 {
            self.refresh_native_video_size();
        }
        let (dst_w, dst_h) = self.surface.dimensions();
        let (src_norm, dst_rect) = compute_video_transfer_rects(
            self.video_w,
            self.video_h,
            dst_w,
            dst_h,
            &self.override_cfg,
            uv_rect,
        );
        let border = MFARGB {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbAlpha: 255,
        };

        let dual_ready = self.check_standby_health();
        let duration = self.duration_secs;
        let xfade_media = self.xfade_secs;
        let pre_lead_media = PRE_CAPTURE_LEAD_SECS * self.playback_rate();
        let cur_time = self.decks[self.active_idx]
            .as_ref()
            .ok_or_else(|| RendererError::Win32("active video deck missing".to_string()))?
            .current_time();

        // Phase transitions from Idle / PreCapture based on remaining media time.
        if dual_ready
            && let (Some(dur), Some(xfade_sec)) = (duration, xfade_media)
            && cur_time.is_finite()
        {
            let remaining = dur - cur_time;
            match self.phase {
                CrossfadePhase::Idle => {
                    if remaining <= xfade_sec && remaining > 0.05 {
                        if let Err(err) = self.start_standby_for_crossfade() {
                            warn!(error = %err, "Failed to start standby deck for crossfade");
                            self.abort_crossfade_to_idle();
                        } else {
                            self.phase = CrossfadePhase::Crossfading {
                                out_has_frame: false,
                                in_has_frame: false,
                                entered_at: Instant::now(),
                                xfade_started_at: None,
                                last_outgoing_time: cur_time,
                            };
                        }
                    } else if remaining <= xfade_sec + pre_lead_media && remaining > xfade_sec {
                        self.phase = CrossfadePhase::PreCapture {
                            out_has_frame: false,
                        };
                    }
                }
                CrossfadePhase::PreCapture { out_has_frame } => {
                    let active_ended = self.decks[self.active_idx]
                        .as_ref()
                        .map(|d| d.is_ended())
                        .unwrap_or(false);
                    if remaining <= xfade_sec || active_ended {
                        if let Err(err) = self.start_standby_for_crossfade() {
                            warn!(error = %err, "Failed to start standby deck from pre-capture");
                            self.abort_crossfade_to_idle();
                        } else {
                            self.phase = CrossfadePhase::Crossfading {
                                out_has_frame,
                                in_has_frame: false,
                                entered_at: Instant::now(),
                                xfade_started_at: None,
                                last_outgoing_time: cur_time,
                            };
                        }
                    } else if remaining > xfade_sec + pre_lead_media + 0.25 {
                        // Video already wrapped externally; return to zero-overhead Idle.
                        self.phase = CrossfadePhase::Idle;
                    }
                }
                CrossfadePhase::Crossfading { .. } => {}
            }
        } else if !dual_ready && !matches!(self.phase, CrossfadePhase::Idle) {
            self.abort_crossfade_to_idle();
        }

        match self.phase {
            CrossfadePhase::Idle => self.tick_idle(&src_norm, &dst_rect, &border),
            CrossfadePhase::PreCapture { .. } => {
                self.tick_pre_capture(dst_w, dst_h, &src_norm, &dst_rect, &border)
            }
            CrossfadePhase::Crossfading { .. } => {
                self.tick_crossfading(dst_w, dst_h, &src_norm, &dst_rect, &border)
            }
        }
    }

    /// Phase 1 — Normal Playback: zero-copy `TransferVideoFrame` directly into swapchain backbuffer.
    fn tick_idle(
        &self,
        src_norm: &MFVideoNormalizedRect,
        dst_rect: &RECT,
        border: &MFARGB,
    ) -> Result<RenderOutcome, RendererError> {
        let active = self.decks[self.active_idx].as_ref().ok_or_else(|| {
            RendererError::Win32("active video deck missing in tick_idle".to_string())
        })?;
        let hr = active.on_video_stream_tick();
        if hr == S_FALSE {
            return Ok(RenderOutcome::Skipped);
        }
        if is_device_lost_hresult(hr) {
            return Ok(RenderOutcome::DeviceLost);
        }
        if hr != S_OK {
            return Ok(RenderOutcome::Skipped);
        }

        let backbuffer = match self.surface.backbuffer_texture() {
            Ok(bb) => bb,
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(other) => return Err(other),
        };

        let transfer_res = active.transfer_video_frame(&backbuffer, src_norm, dst_rect, border);
        drop(backbuffer);

        match transfer_res {
            Ok(()) => self.surface.present(0),
            Err(RendererError::DeviceLost(_)) => Ok(RenderOutcome::DeviceLost),
            Err(other) => Err(other),
        }
    }

    /// Phase 2 — Pre-Capture: render active deck into `tex_out`, then copy `tex_out -> backbuffer`.
    fn tick_pre_capture(
        &mut self,
        dst_w: u32,
        dst_h: u32,
        src_norm: &MFVideoNormalizedRect,
        dst_rect: &RECT,
        border: &MFARGB,
    ) -> Result<RenderOutcome, RendererError> {
        let hr = self.decks[self.active_idx]
            .as_ref()
            .ok_or_else(|| {
                RendererError::Win32("active video deck missing in tick_pre_capture".to_string())
            })?
            .on_video_stream_tick();
        if hr == S_FALSE {
            return Ok(RenderOutcome::Skipped);
        }
        if is_device_lost_hresult(hr) {
            return Ok(RenderOutcome::DeviceLost);
        }
        if hr != S_OK {
            return Ok(RenderOutcome::Skipped);
        }

        let alloc_res = match self.crossfade_pipeline.as_mut() {
            Some(pipe) => pipe
                .ensure_textures(self.surface.device(), dst_w, dst_h)
                .map(|txs| txs.tex_out.clone()),
            None => Err(RendererError::Win32(
                "crossfade pipeline missing during pre-capture".to_string(),
            )),
        };

        let tex_out = match alloc_res {
            Ok(t) => t,
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(err) => {
                self.disable_dual_deck(&format!(
                    "Failed to allocate crossfade textures during pre-capture: {err}"
                ));
                return self.tick_idle(src_norm, dst_rect, border);
            }
        };

        let active = self.decks[self.active_idx].as_ref().ok_or_else(|| {
            RendererError::Win32("active video deck missing before transfer".to_string())
        })?;
        match active.transfer_video_frame(&tex_out, src_norm, dst_rect, border) {
            Ok(()) => {}
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(other) => return Err(other),
        }

        if let CrossfadePhase::PreCapture { out_has_frame } = &mut self.phase {
            *out_has_frame = true;
        }
        self.copy_tex_to_backbuffer_and_present(&tex_out)
    }

    /// Phase 3 — Active Crossfade: poll both decks, blend `tex_out` & `tex_in` via smoothstep shader,
    /// crossfade audio volumes, and swap active/standby cleanly on completion.
    fn tick_crossfading(
        &mut self,
        dst_w: u32,
        dst_h: u32,
        src_norm: &MFVideoNormalizedRect,
        dst_rect: &RECT,
        border: &MFARGB,
    ) -> Result<RenderOutcome, RendererError> {
        let Some(xfade_media) = self.xfade_secs else {
            self.abort_crossfade_to_idle();
            return Ok(RenderOutcome::Skipped);
        };
        let xfade_wall = self.xfade_wall_secs(xfade_media);

        let (tex_out, tex_in) = match self.crossfade_pipeline.as_mut() {
            Some(pipe) => match pipe.ensure_textures(self.surface.device(), dst_w, dst_h) {
                Ok(txs) => (txs.tex_out.clone(), txs.tex_in.clone()),
                Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
                Err(err) => {
                    self.disable_dual_deck(&format!(
                        "Failed to allocate crossfade textures during crossfade: {err}"
                    ));
                    return Ok(RenderOutcome::Skipped);
                }
            },
            None => {
                self.abort_crossfade_to_idle();
                return Ok(RenderOutcome::Skipped);
            }
        };

        let (mut out_has_frame, mut in_has_frame, entered_at, mut xfade_started_at, mut last_outgoing_time) =
            match self.phase {
                CrossfadePhase::Crossfading {
                    out_has_frame,
                    in_has_frame,
                    entered_at,
                    xfade_started_at,
                    last_outgoing_time,
                } => (
                    out_has_frame,
                    in_has_frame,
                    entered_at,
                    xfade_started_at,
                    last_outgoing_time,
                ),
                _ => return Ok(RenderOutcome::Skipped),
            };

        let active_idx = self.active_idx;
        let standby_idx = self.standby_idx();

        // 1. Poll Active (outgoing) deck. Detect EOF/wrap BEFORE transferring so we never overwrite
        // `tex_out` with wrapped frame 0 right before the swap.
        let mut out_updated_this_tick = false;
        let outgoing_wrapped = {
            let active = self.decks[active_idx].as_ref().ok_or_else(|| {
                RendererError::Win32("active video deck missing in crossfade".to_string())
            })?;
            let cur_time = active.current_time();
            let wrapped = active.is_ended()
                || (cur_time.is_finite()
                    && last_outgoing_time.is_finite()
                    && cur_time + 0.5 < last_outgoing_time);

            if !wrapped {
                let hr_out = active.on_video_stream_tick();
                if is_device_lost_hresult(hr_out) {
                    return Ok(RenderOutcome::DeviceLost);
                }
                if hr_out == S_OK {
                    match active.transfer_video_frame(&tex_out, src_norm, dst_rect, border) {
                        Ok(()) => {
                            out_has_frame = true;
                            out_updated_this_tick = true;
                            if cur_time.is_finite() {
                                last_outgoing_time = cur_time;
                            }
                        }
                        Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
                        Err(other) => return Err(other),
                    }
                }
            }
            wrapped
        };

        // 2. Poll Standby (incoming) deck.
        {
            let Some(standby) = self.decks[standby_idx].as_ref() else {
                self.abort_crossfade_to_idle();
                return Ok(RenderOutcome::Skipped);
            };
            let hr_in = standby.on_video_stream_tick();
            if is_device_lost_hresult(hr_in) {
                return Ok(RenderOutcome::DeviceLost);
            }
            if hr_in == S_OK {
                match standby.transfer_video_frame(&tex_in, src_norm, dst_rect, border) {
                    Ok(()) => {
                        in_has_frame = true;
                    }
                    Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
                    Err(other) => return Err(other),
                }
            }
        }

        // 3. Safety abort if incoming deck never produced frame 0 before outgoing ended or timed out.
        if !in_has_frame
            && (outgoing_wrapped || entered_at.elapsed().as_secs_f64() > xfade_wall + 0.5)
        {
            warn!("Standby deck did not produce first frame in time; aborting crossfade cleanly");
            self.abort_crossfade_to_idle();
            return Ok(RenderOutcome::Skipped);
        }

        // 4. Arm crossfade clock only once `in_has_frame == true` (never blend from a black `tex_in`!).
        if in_has_frame && xfade_started_at.is_none() {
            xfade_started_at = Some(Instant::now());
        }

        // Persist updated phase fields before rendering.
        self.phase = CrossfadePhase::Crossfading {
            out_has_frame,
            in_has_frame,
            entered_at,
            xfade_started_at,
            last_outgoing_time,
        };

        // 5. Waiting for first incoming frame: keep rendering 100% live outgoing video.
        if !in_has_frame {
            if out_has_frame && out_updated_this_tick {
                return self.copy_tex_to_backbuffer_and_present(&tex_out);
            }
            return Ok(RenderOutcome::Skipped);
        }

        // 6. Both incoming frame (and usually outgoing frame) ready: compute smoothstep alpha and blend!
        let elapsed = xfade_started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let raw_t = (elapsed / xfade_wall) as f32;
        let alpha = if out_has_frame {
            smoothstep01(raw_t)
        } else {
            1.0
        };

        // Smoothly crossfade audio if unmuted.
        if !self.should_mute() {
            let (out_vol, in_vol) = compute_crossfade_audio_volumes(self.target_volume(), alpha);
            if let Some(active) = self.decks[active_idx].as_ref() {
                active.set_audio(false, out_vol);
            }
            if let Some(standby) = self.decks[standby_idx].as_ref() {
                standby.set_audio(false, in_vol);
            }
        }

        let backbuffer = match self.surface.backbuffer_texture() {
            Ok(bb) => bb,
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(other) => return Err(other),
        };
        let Some(pipeline) = self.crossfade_pipeline.as_ref() else {
            self.abort_crossfade_to_idle();
            return Ok(RenderOutcome::Skipped);
        };
        let blend_res = pipeline.blend_to_target(
            self.surface.device(),
            self.surface.context(),
            &backbuffer,
            alpha,
        );
        drop(backbuffer);

        match blend_res {
            Ok(()) => {}
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(err) => {
                self.disable_dual_deck(&format!("Crossfade blend draw failed: {err}"));
                return Ok(RenderOutcome::Skipped);
            }
        }

        let present_res = self.surface.present(0);

        // 7. Complete swap when `raw_t >= 1.0`, outgoing reached EOF/wrapped, or `!out_has_frame`.
        if raw_t >= 1.0 || outgoing_wrapped || !out_has_frame {
            let old_active_idx = self.active_idx;
            self.active_idx = 1 - self.active_idx;
            self.phase = CrossfadePhase::Idle;

            // Apply full target audio/rate to the new active deck.
            self.apply_audio_and_rate();

            // Silently mute, pause, and pre-cue old outgoing deck back to t = 0.0 for the next loop!
            if let Some(old_deck) = self.decks[old_active_idx].as_ref() {
                old_deck.reset_to_start_paused();
            }

            debug!(
                new_active_idx = self.active_idx,
                alpha,
                outgoing_wrapped,
                "Dual-deck video loop crossfade swap complete"
            );
        }

        present_res
    }

    fn shutdown(&mut self) {
        self.crossfade_pipeline = None;
        self.phase = CrossfadePhase::Idle;
        for deck in self.decks.iter().flatten() {
            deck.shutdown();
        }
        debug!("Media Foundation dual-deck session shut down cleanly (sleep-safe)");
    }
}

fn mf_mta_worker_main(
    args: InitArgs,
    cmd_rx: Receiver<VideoCommand>,
    init_tx: Sender<Result<(), RendererError>>,
    vram_out: Arc<AtomicU64>,
) {
    let _com_guard = match MtaComGuard::init() {
        Ok(g) => g,
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };

    let mut session = match MfSession::new(args) {
        Ok(s) => {
            vram_out.store(s.surface.query_adapter_vram_bytes(), Ordering::Relaxed);
            let _ = init_tx.send(Ok(()));
            s
        }
        Err(err) => {
            let _ = init_tx.send(Err(err));
            return;
        }
    };

    let mut tick_count: u64 = 0;

    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            VideoCommand::Resize {
                width,
                height,
                reply,
            } => {
                let res = session.resize(width, height);
                let _ = reply.send(res);
            }
            VideoCommand::ApplyOverride { ov, reply } => {
                session.override_cfg = ov;
                session.apply_audio_and_rate();
                let _ = reply.send(Ok(()));
            }
            VideoCommand::SetPaused { paused, reply } => {
                let res = session.set_paused(paused);
                let _ = reply.send(res);
            }
            VideoCommand::Tick { uv_rect, reply } => {
                let res = session.tick(uv_rect);
                tick_count = tick_count.wrapping_add(1);
                if tick_count.is_multiple_of(VRAM_POLL_TICK_INTERVAL) {
                    vram_out.store(
                        session.surface.query_adapter_vram_bytes(),
                        Ordering::Relaxed,
                    );
                }
                let _ = reply.send(res);
            }
            VideoCommand::Shutdown { reply } => {
                session.shutdown();
                drop(session);
                vram_out.store(0, Ordering::Relaxed);
                let _ = reply.send(());
                return;
            }
        }
    }

    // Channel disconnected unexpectedly: still guarantee COM shutdown before exit.
    session.shutdown();
    drop(session);
    vram_out.store(0, Ordering::Relaxed);
}
