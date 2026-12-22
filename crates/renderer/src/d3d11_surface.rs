//! Lightweight D3D11 device + DXGI Flip-Model SDR swapchain with hybrid-GPU display adapter
//! affinity (`architecture.md` §4.2) and `IDXGIAdapter3` VRAM telemetry.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use rwe_core::GpuPreference;
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{DXGI_STATUS_OCCLUDED, HMODULE, HWND, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS,
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    DXGI_GPU_PREFERENCE_MINIMUM_POWER, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MWA_NO_ALT_ENTER,
    DXGI_PRESENT, DXGI_QUERY_VIDEO_MEMORY_INFO, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIAdapter1, IDXGIAdapter3, IDXGIFactory2,
    IDXGIFactory4, IDXGIFactory6, IDXGISwapChain1, IDXGISwapChain3,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows_core::{HRESULT, Interface};

use crate::backend::{RenderOutcome, RendererError};

const SWAPCHAIN_BUFFER_COUNT: u32 = 2;

/// Returns `true` if `hr` indicates DXGI device removal or GPU driver reset (`Win+Ctrl+Shift+B`).
#[inline]
pub fn is_device_lost_hresult(hr: HRESULT) -> bool {
    hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET
}

/// D3D11 device + DXGI Flip-Model SDR (`B8G8R8A8_UNORM`) swapchain bound to a monitor HWND.
///
/// Designed for zero-bloat static image, animated image, and Media Foundation hardware video
/// presentation while keeping hybrid discrete GPUs asleep via display-matched adapter affinity.
pub struct D3D11Surface {
    adapter: Option<IDXGIAdapter1>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swapchain: Option<IDXGISwapChain1>,
    upload_texture: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
    first_frame_logged: AtomicBool,
}

// SAFETY: `D3D11Surface` owns its COM pointers exclusively (`&mut self` for all mutating operations),
// enables `ID3D11Multithread::SetMultithreadProtected(true)`, and D3D11/DXGI interfaces are
// free-threaded safe to transfer between threads when synchronized by exclusive Rust ownership.
unsafe impl Send for D3D11Surface {}

impl D3D11Surface {
    /// Creates a display-affine D3D11 device and DXGI Flip-Model SDR swapchain for `hwnd`.
    pub fn new(
        hwnd: isize,
        width: u32,
        height: u32,
        gpu_pref: GpuPreference,
        enable_video_support: bool,
    ) -> Result<Self, RendererError> {
        if hwnd == 0 {
            return Err(RendererError::SurfaceInit(
                "D3D11Surface requires a non-null HWND".to_string(),
            ));
        }

        let w = width.max(1);
        let h = height.max(1);
        let hwnd_win = HWND(hwnd as *mut c_void);

        let factory = create_dxgi_factory()?;
        let adapter = select_dxgi_adapter(&factory, Some(hwnd_win), gpu_pref);
        let (device, context) = create_d3d11_device(adapter.as_ref(), enable_video_support)?;

        // Always enable multithread protection so Media Foundation and daemon resize/present
        // remain safe even across worker handoffs.
        if let Ok(mt) = device.cast::<ID3D11Multithread>() {
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: SWAPCHAIN_BUFFER_COUNT,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };

        let swapchain = unsafe {
            factory
                .CreateSwapChainForHwnd(&device, hwnd_win, &desc, None, None)
                .map_err(|e| {
                    RendererError::SurfaceInit(format!("CreateSwapChainForHwnd failed: {e}"))
                })?
        };

        // Never steal Alt+Enter fullscreen shortcuts on wallpaper HWNDs.
        unsafe {
            let _ = factory.MakeWindowAssociation(hwnd_win, DXGI_MWA_NO_ALT_ENTER);
        }

        // Explicitly tag SDR swapchains as Rec.709 G2.2 SDR to prevent Windows HDR washout/shimmer.
        if let Ok(sc3) = swapchain.cast::<IDXGISwapChain3>() {
            unsafe {
                if let Err(err) = sc3.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709) {
                    debug!("IDXGISwapChain3::SetColorSpace1(SDR) skipped: {err}");
                }
            }
        }

        Ok(Self {
            adapter,
            device,
            context,
            swapchain: Some(swapchain),
            upload_texture: None,
            width: w,
            height: h,
            first_frame_logged: AtomicBool::new(false),
        })
    }

    /// Creates a headless offscreen D3D11 device + texture without requiring an HWND.
    /// Useful for GPU smoke tests and adapter VRAM checks.
    pub fn new_offscreen(
        width: u32,
        height: u32,
        gpu_pref: GpuPreference,
    ) -> Result<Self, RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        let factory = create_dxgi_factory()?;
        let adapter = select_dxgi_adapter(&factory, None, gpu_pref);
        let (device, context) = create_d3d11_device(adapter.as_ref(), false)?;

        let mut surface = Self {
            adapter,
            device,
            context,
            swapchain: None,
            upload_texture: None,
            width: w,
            height: h,
            first_frame_logged: AtomicBool::new(false),
        };
        surface.ensure_upload_texture(w, h)?;
        Ok(surface)
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Resizes the DXGI swapchain backbuffers cleanly, releasing cached textures first.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return Ok(());
        }

        // Release any GPU texture references before calling ResizeBuffers.
        self.upload_texture = None;
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }

        if let Some(sc) = &self.swapchain {
            let res = unsafe {
                sc.ResizeBuffers(
                    SWAPCHAIN_BUFFER_COUNT,
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
            };
            if let Err(err) = res {
                if is_device_lost_hresult(err.code()) {
                    return Err(RendererError::DeviceLost(format!(
                        "ResizeBuffers device lost: {err}"
                    )));
                }
                return Err(RendererError::Win32(format!("ResizeBuffers failed: {err}")));
            }
        }

        self.width = w;
        self.height = h;
        Ok(())
    }

    /// Acquires backbuffer 0 (`ID3D11Texture2D`) for direct GPU-to-GPU writes (e.g. Media Foundation
    /// zero-copy `TransferVideoFrame`). Caller must drop the texture before calling `resize`.
    pub fn backbuffer_texture(&self) -> Result<ID3D11Texture2D, RendererError> {
        let sc = self.swapchain.as_ref().ok_or_else(|| {
            RendererError::SurfaceInit("D3D11Surface has no swapchain (offscreen mode)".to_string())
        })?;
        unsafe {
            sc.GetBuffer::<ID3D11Texture2D>(0).map_err(|err| {
                if is_device_lost_hresult(err.code()) {
                    RendererError::DeviceLost(format!("GetBuffer device lost: {err}"))
                } else {
                    RendererError::Win32(format!("IDXGISwapChain::GetBuffer(0) failed: {err}"))
                }
            })
        }
    }

    /// Uploads a tightly packed `BGRA8_UNORM` pixel buffer (`width * height * 4` bytes) to a single
    /// reused D3D11 texture, copies it to the DXGI backbuffer, and presents.
    pub fn upload_and_present_bgra(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        sync_interval: u32,
    ) -> Result<RenderOutcome, RendererError> {
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| RendererError::MediaDecode("frame dimensions overflow".to_string()))?;
        if bgra.len() != expected_len {
            return Err(RendererError::MediaDecode(format!(
                "BGRA buffer length mismatch: expected {expected_len} bytes for {width}x{height}, got {}",
                bgra.len()
            )));
        }

        if width != self.width || height != self.height {
            self.resize(width, height)?;
        }

        self.ensure_upload_texture(width, height)?;
        let upload_tex = self.upload_texture.as_ref().ok_or_else(|| {
            RendererError::Win32("upload_texture missing after ensure_upload_texture".to_string())
        })?;
        let upload_res: ID3D11Resource = upload_tex
            .cast()
            .map_err(|e| RendererError::Win32(format!("cast upload texture to resource: {e}")))?;

        let row_pitch = width * 4;
        unsafe {
            self.context.UpdateSubresource(
                &upload_res,
                0,
                None,
                bgra.as_ptr().cast(),
                row_pitch,
                0,
            );
        }

        if self.swapchain.is_none() {
            // Offscreen smoke-test mode: texture upload completed cleanly without swapchain present.
            unsafe {
                self.context.Flush();
            }
            return Ok(RenderOutcome::Presented);
        }

        let backbuffer = match self.backbuffer_texture() {
            Ok(bb) => bb,
            Err(RendererError::DeviceLost(_)) => return Ok(RenderOutcome::DeviceLost),
            Err(other) => return Err(other),
        };
        let bb_res: ID3D11Resource = backbuffer
            .cast()
            .map_err(|e| RendererError::Win32(format!("cast backbuffer to resource: {e}")))?;

        unsafe {
            self.context.CopyResource(&bb_res, &upload_res);
        }
        drop(bb_res);
        drop(backbuffer);

        self.present(sync_interval)
    }

    /// Presents the current swapchain backbuffer, mapping DXGI device loss to
    /// [`RenderOutcome::DeviceLost`].
    pub fn present(&self, sync_interval: u32) -> Result<RenderOutcome, RendererError> {
        let Some(sc) = &self.swapchain else {
            return Ok(RenderOutcome::Presented);
        };

        let hr = unsafe { sc.Present(sync_interval, DXGI_PRESENT(0)) };
        if hr.is_ok() {
            if hr == DXGI_STATUS_OCCLUDED {
                Ok(RenderOutcome::Skipped)
            } else {
                if !self.first_frame_logged.swap(true, Ordering::Relaxed) {
                    info!(
                        width = self.width,
                        height = self.height,
                        sync_interval,
                        "D3D11Surface presented first frame"
                    );
                }
                Ok(RenderOutcome::Presented)
            }
        } else if is_device_lost_hresult(hr) {
            warn!("DXGI Present reported device lost/reset: {hr:?}");
            Ok(RenderOutcome::DeviceLost)
        } else {
            Err(RendererError::Win32(format!(
                "IDXGISwapChain::Present failed: {hr:?}"
            )))
        }
    }

    /// Queries the current process's local VRAM usage on this surface's DXGI adapter in megabytes.
    pub fn query_adapter_vram_mb(&self) -> f32 {
        self.query_adapter_vram_bytes() as f32 / (1024.0 * 1024.0)
    }

    /// Queries the current process's local VRAM usage on this surface's DXGI adapter in bytes.
    pub fn query_adapter_vram_bytes(&self) -> u64 {
        self.adapter
            .as_ref()
            .map(query_vram_bytes_for_adapter)
            .unwrap_or(0)
    }

    fn ensure_upload_texture(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        if let Some(tex) = &self.upload_texture {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                tex.GetDesc(&mut desc);
            }
            if desc.Width == width && desc.Height == height {
                return Ok(());
            }
        }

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
            BindFlags: 0,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .map_err(|err| {
                    if is_device_lost_hresult(err.code()) {
                        RendererError::DeviceLost(format!("CreateTexture2D device lost: {err}"))
                    } else {
                        RendererError::Win32(format!("CreateTexture2D failed: {err}"))
                    }
                })?;
        }
        self.upload_texture = tex;
        Ok(())
    }
}

/// Standalone telemetry helper querying current process local VRAM usage via `IDXGIAdapter3`
/// without creating any D3D11 device or waking discrete GPUs.
pub fn query_process_adapter_vram_bytes(gpu_pref: GpuPreference) -> u64 {
    let Ok(factory) = create_dxgi_factory() else {
        return 0;
    };
    let Some(adapter) = select_dxgi_adapter(&factory, None, gpu_pref) else {
        return 0;
    };
    query_vram_bytes_for_adapter(&adapter)
}

fn query_vram_bytes_for_adapter(adapter: &IDXGIAdapter1) -> u64 {
    let Ok(adapter3) = adapter.cast::<IDXGIAdapter3>() else {
        return 0;
    };
    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    let ok = unsafe {
        adapter3
            .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
            .is_ok()
    };
    if ok { info.CurrentUsage } else { 0 }
}

fn create_dxgi_factory() -> Result<IDXGIFactory2, RendererError> {
    let f2: windows_core::Result<IDXGIFactory2> =
        unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) };
    if let Ok(factory) = f2 {
        return Ok(factory);
    }
    unsafe { CreateDXGIFactory1::<IDXGIFactory2>() }
        .map_err(|e| RendererError::Win32(format!("CreateDXGIFactory failed: {e}")))
}

/// Selects a DXGI adapter respecting display output affinity (to prevent `dwm.exe` cross-adapter
/// copies and keep hybrid discrete GPUs in D3 sleep) and user [`GpuPreference`].
fn select_dxgi_adapter(
    factory: &IDXGIFactory2,
    hwnd: Option<HWND>,
    gpu_pref: GpuPreference,
) -> Option<IDXGIAdapter1> {
    // 1. Explicit adapter LUID override
    if let GpuPreference::AdapterLuid(luid_u64) = gpu_pref
        && let Ok(factory4) = factory.cast::<IDXGIFactory4>()
    {
        let luid = LUID {
            LowPart: luid_u64 as u32,
            HighPart: (luid_u64 >> 32) as i32,
        };
        if let Ok(adapter) = unsafe { factory4.EnumAdapterByLuid::<IDXGIAdapter1>(luid) } {
            return Some(adapter);
        }
        warn!("Requested adapter LUID {luid_u64:#x} not found; falling back to default selection");
    }

    let dxgi_pref = match gpu_pref {
        GpuPreference::HighPerformance => DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        GpuPreference::AutoLowPower | GpuPreference::AdapterLuid(_) => {
            DXGI_GPU_PREFERENCE_MINIMUM_POWER
        }
    };

    // 2. Display-matched IDXGIOutput affinity when in AutoLowPower:
    //    - With an HWND: match the adapter owning that window's HMONITOR.
    //    - Without an HWND (process VRAM query): use EnumAdapters1(0) (primary desktop adapter),
    //      matching `wgpu::PowerPreference::None` without waking unconnected secondary GPUs.
    if gpu_pref == GpuPreference::AutoLowPower {
        if let Some(hwnd_win) = hwnd {
            let target_hmon = unsafe { MonitorFromWindow(hwnd_win, MONITOR_DEFAULTTONEAREST) };
            if !target_hmon.is_invalid()
                && let Some(matched) = find_adapter_for_monitor(factory, target_hmon, dxgi_pref)
            {
                return Some(matched);
            }
        } else {
            let mut idx = 0u32;
            while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
                if !is_software_adapter(&adapter) {
                    return Some(adapter);
                }
                idx += 1;
            }
        }
    }

    // 3. Preference-ordered hardware adapter via IDXGIFactory6
    if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
        let mut idx = 0u32;
        while let Ok(adapter) =
            unsafe { factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, dxgi_pref) }
        {
            if !is_software_adapter(&adapter) {
                return Some(adapter);
            }
            idx += 1;
        }
    }

    // 4. Legacy fallback enumeration
    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        if !is_software_adapter(&adapter) {
            return Some(adapter);
        }
        idx += 1;
    }

    // 5. Last resort (e.g. WARP software adapter in headless VM)
    unsafe { factory.EnumAdapters1(0).ok() }
}

fn find_adapter_for_monitor(
    factory: &IDXGIFactory2,
    target_hmon: HMONITOR,
    dxgi_pref: windows::Win32::Graphics::Dxgi::DXGI_GPU_PREFERENCE,
) -> Option<IDXGIAdapter1> {
    if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
        let mut idx = 0u32;
        while let Ok(adapter) =
            unsafe { factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(idx, dxgi_pref) }
        {
            if !is_software_adapter(&adapter) && adapter_owns_monitor(&adapter, target_hmon) {
                return Some(adapter);
            }
            idx += 1;
        }
    }

    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        if !is_software_adapter(&adapter) && adapter_owns_monitor(&adapter, target_hmon) {
            return Some(adapter);
        }
        idx += 1;
    }
    None
}

fn adapter_owns_monitor(adapter: &IDXGIAdapter1, target_hmon: HMONITOR) -> bool {
    let mut out_idx = 0u32;
    while let Ok(output) = unsafe { adapter.EnumOutputs(out_idx) } {
        if let Ok(desc) = unsafe { output.GetDesc() }
            && desc.Monitor == target_hmon
        {
            return true;
        }
        out_idx += 1;
    }
    false
}

fn is_software_adapter(adapter: &IDXGIAdapter1) -> bool {
    unsafe { adapter.GetDesc1() }
        .map(|d| (d.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0)
        .unwrap_or(false)
}

fn create_d3d11_device(
    adapter: Option<&IDXGIAdapter1>,
    enable_video_support: bool,
) -> Result<(ID3D11Device, ID3D11DeviceContext), RendererError> {
    let feature_levels: [D3D_FEATURE_LEVEL; 4] = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];

    let base_flags = if enable_video_support {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT
    } else {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT
    };

    let (adapter_base, driver_type) = match adapter {
        Some(a) => {
            let base: IDXGIAdapter = a
                .cast()
                .map_err(|e| RendererError::Win32(format!("cast IDXGIAdapter1: {e}")))?;
            (Some(base), D3D_DRIVER_TYPE_UNKNOWN)
        }
        None => (None, D3D_DRIVER_TYPE_HARDWARE),
    };

    match try_create_device(adapter_base.as_ref(), driver_type, base_flags, &feature_levels) {
        Ok(pair) => Ok(pair),
        Err(first_err) if enable_video_support => {
            warn!(
                "D3D11CreateDevice with VIDEO_SUPPORT failed ({first_err}); retrying with BGRA_SUPPORT"
            );
            try_create_device(
                adapter_base.as_ref(),
                driver_type,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                &feature_levels,
            )
        }
        Err(err) => Err(err),
    }
}

fn try_create_device(
    adapter: Option<&IDXGIAdapter>,
    driver_type: windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE,
    flags: D3D11_CREATE_DEVICE_FLAG,
    feature_levels: &[D3D_FEATURE_LEVEL],
) -> Result<(ID3D11Device, ID3D11DeviceContext), RendererError> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            adapter,
            driver_type,
            HMODULE::default(),
            flags,
            Some(feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| RendererError::SurfaceInit(format!("D3D11CreateDevice failed: {e}")))?;
    }

    match (device, context) {
        (Some(dev), Some(ctx)) => Ok((dev, ctx)),
        _ => Err(RendererError::SurfaceInit(
            "D3D11CreateDevice returned null device or context".to_string(),
        )),
    }
}
