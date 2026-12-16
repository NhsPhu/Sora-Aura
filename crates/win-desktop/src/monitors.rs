use std::collections::HashMap;
use std::mem::size_of;

use rwe_core::{MonitorIdMode, MonitorInfo};
use tracing::{debug, warn};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LPARAM, LUID, RECT};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW, EnumDisplayMonitors,
    EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows_core::{BOOL, PCWSTR};

use crate::host::{DesktopError, PhysicalRect};

const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x0000_0001;
const QDC_ONLY_ACTIVE_PATHS: u32 = 0x0000_0002;
const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;
const DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigRational {
    numerator: u32,
    denominator: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathSourceInfo {
    adapter_id: LUID,
    id: u32,
    mode_info_idx: u32,
    status_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathTargetInfo {
    adapter_id: LUID,
    id: u32,
    mode_info_idx: u32,
    output_technology: i32,
    rotation: i32,
    scaling: i32,
    refresh_rate: DisplayConfigRational,
    scan_line_ordering: i32,
    target_available: BOOL,
    status_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathInfo {
    source_info: DisplayConfigPathSourceInfo,
    target_info: DisplayConfigPathTargetInfo,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigModeInfo {
    info_type: i32,
    id: u32,
    adapter_id: LUID,
    // Matches the 48-byte, 8-byte-aligned union of targetMode/sourceMode/desktopImageInfo.
    payload: [u64; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigDeviceInfoHeader {
    r#type: i32,
    size: u32,
    adapter_id: LUID,
    id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigSourceDeviceName {
    header: DisplayConfigDeviceInfoHeader,
    view_gdi_device_name: [u16; 32],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayConfigTargetDeviceName {
    header: DisplayConfigDeviceInfoHeader,
    flags: u32,
    output_technology: i32,
    edid_manufacture_id: u16,
    edid_product_code_id: u16,
    connector_instance: u32,
    monitor_friendly_device_name: [u16; 64],
    monitor_device_path: [u16; 128],
}

impl Default for DisplayConfigTargetDeviceName {
    fn default() -> Self {
        Self {
            header: DisplayConfigDeviceInfoHeader::default(),
            flags: 0,
            output_technology: 0,
            edid_manufacture_id: 0,
            edid_product_code_id: 0,
            connector_instance: 0,
            monitor_friendly_device_name: [0; 64],
            monitor_device_path: [0; 128],
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(
        flags: u32,
        num_path_array_elements: *mut u32,
        num_mode_info_array_elements: *mut u32,
    ) -> u32;

    fn QueryDisplayConfig(
        flags: u32,
        num_path_array_elements: *mut u32,
        path_array: *mut DisplayConfigPathInfo,
        num_mode_info_array_elements: *mut u32,
        mode_info_array: *mut DisplayConfigModeInfo,
        current_topology_id: *mut i32,
    ) -> u32;

    fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
}

/// Verified byte sizes of our Win32 `QueryDisplayConfig` ABI structures (used by unit tests).
pub const fn display_config_abi_sizes() -> (usize, usize, usize, usize, usize) {
    (
        size_of::<DisplayConfigPathInfo>(),
        size_of::<DisplayConfigModeInfo>(),
        size_of::<DisplayConfigDeviceInfoHeader>(),
        size_of::<DisplayConfigSourceDeviceName>(),
        size_of::<DisplayConfigTargetDeviceName>(),
    )
}

#[derive(Debug, Clone)]
struct DisplayTargetMeta {
    device_path: String,
    friendly_name: String,
    adapter_luid: u64,
    refresh_hz: Option<u32>,
}

#[derive(Debug, Clone)]
struct RawMonitor {
    gdi_device: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    work_x: i32,
    work_y: i32,
    work_width: u32,
    work_height: u32,
    dpi_scale: f32,
    refresh_hz: u32,
    is_primary: bool,
}

/// Builds the deterministic Layout fallback key from spatial index, primary flag, and dimensions.
pub fn build_layout_key(index: usize, is_primary: bool, width: u32, height: u32) -> String {
    format!(
        "layout:{index}:p{}:{width}x{height}",
        u8::from(is_primary)
    )
}

/// Computes the union virtual-desktop bounding rectangle across all monitors (supporting negative
/// virtual coordinates when secondary monitors sit left or above primary `(0, 0)`).
pub fn compute_virtual_desktop_bounds(monitors: &[MonitorInfo]) -> Option<PhysicalRect> {
    if monitors.is_empty() {
        return None;
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for mon in monitors {
        let right = mon.x.saturating_add(mon.width as i32);
        let bottom = mon.y.saturating_add(mon.height as i32);
        min_x = min_x.min(mon.x);
        min_y = min_y.min(mon.y);
        max_x = max_x.max(right);
        max_y = max_y.max(bottom);
    }

    let width = max_x.saturating_sub(min_x).max(0) as u32;
    let height = max_y.saturating_sub(min_y).max(0) as u32;
    if width == 0 || height == 0 {
        return None;
    }

    Some(PhysicalRect {
        x: min_x,
        y: min_y,
        width,
        height,
    })
}

/// Computes normalized `[u0, v0, u1, v1]` Span UV sub-rectangles for each monitor relative to the
/// virtual-desktop union bounding box. Handles negative virtual-desktop coordinates and mixed
/// monitor sizes/offsets cleanly (`architecture.md` §4.2).
pub fn compute_span_uv_rects(monitors: &[MonitorInfo]) -> HashMap<String, [f32; 4]> {
    let mut result = HashMap::with_capacity(monitors.len());
    let Some(bounds) = compute_virtual_desktop_bounds(monitors) else {
        return result;
    };

    let total_w = bounds.width as f32;
    let total_h = bounds.height as f32;

    for mon in monitors {
        let u0 = ((mon.x - bounds.x) as f32 / total_w).clamp(0.0, 1.0);
        let v0 = ((mon.y - bounds.y) as f32 / total_h).clamp(0.0, 1.0);
        let u1 = ((mon.x + mon.width as i32 - bounds.x) as f32 / total_w).clamp(0.0, 1.0);
        let v1 = ((mon.y + mon.height as i32 - bounds.y) as f32 / total_h).clamp(0.0, 1.0);
        result.insert(mon.monitor_key.clone(), [u0, v0, u1, v1]);
    }

    result
}

/// Enumerates all active Windows monitors with physical coordinates, work areas, per-monitor DPI,
/// refresh rates, DXGI adapter LUIDs, and persistent `QueryDisplayConfig` device paths (or
/// deterministic `Layout` fallback keys).
pub fn enumerate_monitors(id_mode: MonitorIdMode) -> Result<Vec<MonitorInfo>, DesktopError> {
    let mut raw_monitors: Vec<RawMonitor> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_proc),
            LPARAM(&mut raw_monitors as *mut Vec<RawMonitor> as isize),
        )
    };
    if !ok.as_bool() && raw_monitors.is_empty() {
        return Err(DesktopError::Win32Error {
            context: "EnumDisplayMonitors",
            code: 0,
        });
    }

    // Deterministic spatial ordering so Layout indices remain stable across boots.
    raw_monitors.sort_by(|a, b| {
        a.x.cmp(&b.x)
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| b.is_primary.cmp(&a.is_primary))
            .then_with(|| a.gdi_device.cmp(&b.gdi_device))
    });

    let target_map = query_display_config_targets();

    let mut monitors = Vec::with_capacity(raw_monitors.len());
    for (index, raw) in raw_monitors.into_iter().enumerate() {
        let layout_key = build_layout_key(index, raw.is_primary, raw.width, raw.height);
        let lookup_key = raw.gdi_device.to_ascii_uppercase();
        let meta = target_map.get(&lookup_key);

        let device_path = meta
            .map(|m| m.device_path.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| query_gdi_device_interface_path(&raw.gdi_device));

        let monitor_key = match id_mode {
            MonitorIdMode::DevicePath => device_path.unwrap_or_else(|| layout_key.clone()),
            MonitorIdMode::Layout => layout_key.clone(),
        };

        let friendly_name = meta
            .map(|m| m.friendly_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if raw.is_primary {
                    format!("Display {} (Primary)", index + 1)
                } else {
                    format!("Display {}", index + 1)
                }
            });

        let refresh_hz = meta
            .and_then(|m| m.refresh_hz)
            .filter(|&hz| hz > 0)
            .unwrap_or(raw.refresh_hz);

        monitors.push(MonitorInfo {
            monitor_key,
            layout_key,
            friendly_name,
            x: raw.x,
            y: raw.y,
            width: raw.width,
            height: raw.height,
            work_x: raw.work_x,
            work_y: raw.work_y,
            work_width: raw.work_width,
            work_height: raw.work_height,
            dpi_scale: raw.dpi_scale,
            refresh_hz,
            is_primary: raw.is_primary,
            adapter_luid: meta.map(|m| m.adapter_luid),
        });
    }

    debug!(count = monitors.len(), ?id_mode, "Enumerated active monitors");
    Ok(monitors)
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = lparam.0 as *mut Vec<RawMonitor>;
    if out.is_null() {
        return BOOL(0);
    }

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe {
        GetMonitorInfoW(
            hmonitor,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
    };
    if !ok.as_bool() {
        return BOOL(1);
    }

    let rc = info.monitorInfo.rcMonitor;
    let work = info.monitorInfo.rcWork;
    let width = (rc.right - rc.left).max(0) as u32;
    let height = (rc.bottom - rc.top).max(0) as u32;
    let work_width = (work.right - work.left).max(0) as u32;
    let work_height = (work.bottom - work.top).max(0) as u32;
    let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
    let gdi_device = utf16_slice_to_string(&info.szDevice);

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    let dpi_scale =
        if unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_ok()
            && dpi_x > 0
        {
            (dpi_x as f32 / 96.0).max(0.5)
        } else {
            1.0
        };

    let refresh_hz = query_gdi_refresh_hz(&info.szDevice).unwrap_or(60);

    unsafe {
        (*out).push(RawMonitor {
            gdi_device,
            x: rc.left,
            y: rc.top,
            width,
            height,
            work_x: work.left,
            work_y: work.top,
            work_width,
            work_height,
            dpi_scale,
            refresh_hz,
            is_primary,
        });
    }

    BOOL(1)
}

fn query_gdi_refresh_hz(device_name_w: &[u16; 32]) -> Option<u32> {
    let mut devmode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplaySettingsW(
            PCWSTR(device_name_w.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut devmode,
        )
    };
    if ok.as_bool() && devmode.dmDisplayFrequency > 1 {
        Some(devmode.dmDisplayFrequency)
    } else {
        None
    }
}

fn query_gdi_device_interface_path(gdi_device: &str) -> Option<String> {
    if gdi_device.is_empty() {
        return None;
    }
    let wide: Vec<u16> = gdi_device.encode_utf16().chain(std::iter::once(0)).collect();
    let mut dd = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplayDevicesW(
            PCWSTR(wide.as_ptr()),
            0,
            &mut dd,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    };
    if ok.as_bool() {
        let id = utf16_slice_to_string(&dd.DeviceID);
        if !id.is_empty() {
            return Some(id);
        }
    }
    None
}

fn query_display_config_targets() -> HashMap<String, DisplayTargetMeta> {
    let mut map = HashMap::new();

    for _attempt in 0..3 {
        let mut path_count: u32 = 0;
        let mut mode_count: u32 = 0;
        let size_status = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if size_status != ERROR_SUCCESS.0 || path_count == 0 {
            return map;
        }

        let mut paths = vec![DisplayConfigPathInfo::default(); path_count as usize];
        let mut modes = vec![DisplayConfigModeInfo::default(); mode_count as usize];
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                core::ptr::null_mut(),
            )
        };

        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            continue;
        }
        if status != ERROR_SUCCESS.0 {
            warn!(status, "QueryDisplayConfig failed; using GDI/Layout fallback");
            return map;
        }

        paths.truncate(path_count as usize);

        for path in &paths {
            let mut src_name = DisplayConfigSourceDeviceName::default();
            src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src_name.header.size = size_of::<DisplayConfigSourceDeviceName>() as u32;
            src_name.header.adapter_id = path.source_info.adapter_id;
            src_name.header.id = path.source_info.id;

            let src_res = unsafe {
                DisplayConfigGetDeviceInfo(
                    (&mut src_name as *mut DisplayConfigSourceDeviceName)
                        .cast::<DisplayConfigDeviceInfoHeader>(),
                )
            };
            if src_res != ERROR_SUCCESS.0 as i32 {
                continue;
            }
            let gdi_name = utf16_slice_to_string(&src_name.view_gdi_device_name);
            if gdi_name.is_empty() {
                continue;
            }

            let mut target_name = DisplayConfigTargetDeviceName::default();
            target_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            target_name.header.size = size_of::<DisplayConfigTargetDeviceName>() as u32;
            target_name.header.adapter_id = path.target_info.adapter_id;
            target_name.header.id = path.target_info.id;

            let tgt_res = unsafe {
                DisplayConfigGetDeviceInfo(
                    (&mut target_name as *mut DisplayConfigTargetDeviceName)
                        .cast::<DisplayConfigDeviceInfoHeader>(),
                )
            };
            if tgt_res != ERROR_SUCCESS.0 as i32 {
                continue;
            }

            let device_path = utf16_slice_to_string(&target_name.monitor_device_path);
            let friendly_name = utf16_slice_to_string(&target_name.monitor_friendly_device_name);
            let adapter_luid = luid_to_u64(path.target_info.adapter_id);
            let refresh_hz = if path.target_info.refresh_rate.denominator > 0 {
                let hz = (path.target_info.refresh_rate.numerator as f64
                    / path.target_info.refresh_rate.denominator as f64)
                    .round() as u32;
                (hz > 0).then_some(hz)
            } else {
                None
            };

            map.entry(gdi_name.to_ascii_uppercase())
                .or_insert(DisplayTargetMeta {
                    device_path,
                    friendly_name,
                    adapter_luid,
                    refresh_hz,
                });
        }
        break;
    }

    map
}

pub(crate) fn luid_to_u64(luid: LUID) -> u64 {
    ((luid.HighPart as u32 as u64) << 32) | (luid.LowPart as u64)
}

pub(crate) fn utf16_slice_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}
