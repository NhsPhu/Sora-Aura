use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rwe_core::MonitorInfo;
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{COLORREF, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmGetColorizationColor,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint,
    FF_DONTCARE, FillRect, FrameRect, HGDIOBJ, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ, RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowExW, GetCursorPos, GetMessageW, IsWindowVisible, KillTimer, LWA_ALPHA, MSG,
    PostQuitMessage, RegisterClassExW, SW_SHOWNOACTIVATE, SendMessageW,
    SetLayeredWindowAttributes, SetTimer, ShowWindow, TranslateMessage, WM_COMMAND, WM_ERASEBKGND,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    HTTRANSPARENT, MA_NOACTIVATE,
};
use windows_core::{PCWSTR, w};

use crate::host::{DesktopError, PhysicalRect, find_shell_defview_hwnd};

/// Registry value name under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub const AUTOSTART_VALUE_NAME: &str = "SoraAura";

/// Canonical Windows AppUserModelID shared by `SoraAura.exe` and `SoraAuraDaemon.exe`.
pub const APP_USER_MODEL_ID: &str = "SoraAura.Desktop";

/// Sets the explicit Windows AppUserModelID for the current process so Taskbar grouping,
/// Start Menu shortcuts, and toast notifications unify under `SoraAura.Desktop`.
pub fn set_process_app_user_model_id(app_id: &str) {
    windows_core::link!("shell32.dll" "system" fn SetCurrentProcessExplicitAppUserModelID(
        appid: *const u16
    ) -> windows_core::HRESULT);

    let wide: Vec<u16> = app_id.encode_utf16().chain(std::iter::once(0)).collect();
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    if hr.is_err() {
        debug!(app_id, hr = format_args!("0x{:08X}", hr.0 as u32), "SetCurrentProcessExplicitAppUserModelID failed");
    }
}

/// Enables native Windows 10/11 Dark Mode rendering for Win32 popup context menus (e.g. System Tray)
/// via `uxtheme.dll` ordinals `#135` (`SetPreferredAppMode(AllowDark)`) and `#136` (`FlushMenuThemes`).
pub fn enable_win32_dark_mode_menus() {
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_core::PCSTR;

    type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemesFn = unsafe extern "system" fn();

    unsafe {
        let Ok(uxtheme) =
            LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        if let Some(proc_135) = GetProcAddress(uxtheme, PCSTR(135usize as *const u8)) {
            let set_mode: SetPreferredAppModeFn = core::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SetPreferredAppModeFn,
            >(proc_135);
            // 1 = AllowDark (follows Windows system Dark Mode automatically).
            let _ = set_mode(1);
        }
        if let Some(proc_136) = GetProcAddress(uxtheme, PCSTR(136usize as *const u8)) {
            let flush: FlushMenuThemesFn = core::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                FlushMenuThemesFn,
            >(proc_136);
            flush();
        }
    }
}

/// Fallback accent RGBA (Obsidian Studio Signal Teal `#2DD4BF`).
pub const FALLBACK_ACCENT_RGBA: [f32; 4] = [0.176, 0.831, 0.749, 1.0];

/// Formats the quoted HKCU Run command string for `exe_path`.
pub fn format_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

/// Removes legacy HKCU Run autostart values (`RustWallpaperEngine`, `AuraEngine`) so upgrades
/// never leave duplicate startup entries alongside `SoraAura`.
unsafe fn delete_legacy_autostart_values(hkey: HKEY) {
    for legacy_name in [w!("RustWallpaperEngine"), w!("AuraEngine")] {
        let err = unsafe { RegDeleteValueW(hkey, legacy_name) };
        if err == ERROR_SUCCESS {
            info!("Removed legacy HKCU Run autostart entry");
        }
    }
}

/// Enables or disables per-user Windows login autostart via
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (never requires Administrator privileges).
///
/// Always cleans up legacy `"RustWallpaperEngine"` and `"AuraEngine"` values when updating or
/// disabling autostart so there are never duplicate startup entries.
pub fn set_autostart(enabled: bool, exe_path: &Path) -> Result<(), DesktopError> {
    let mut hkey = HKEY::default();
    let open_err = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            None,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if open_err != ERROR_SUCCESS {
        return Err(DesktopError::Win32Error {
            context: "RegOpenKeyExW(HKCU\\...\\Run)",
            code: open_err.0 as i32,
        });
    }

    let op_res = if enabled {
        let cmd = format_autostart_command(exe_path);
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes: &[u8] = unsafe {
            core::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * size_of::<u16>())
        };
        let err = unsafe {
            RegSetValueExW(
                hkey,
                w!("SoraAura"),
                None,
                REG_SZ,
                Some(bytes),
            )
        };
        if err == ERROR_SUCCESS {
            unsafe { delete_legacy_autostart_values(hkey) };
            info!(command = %cmd, "Enabled HKCU Run autostart (SoraAura)");
            Ok(())
        } else {
            Err(DesktopError::Win32Error {
                context: "RegSetValueExW(HKCU\\...\\Run)",
                code: err.0 as i32,
            })
        }
    } else {
        let err = unsafe { RegDeleteValueW(hkey, w!("SoraAura")) };
        unsafe { delete_legacy_autostart_values(hkey) };
        if err == ERROR_SUCCESS || err == ERROR_FILE_NOT_FOUND {
            info!("Disabled HKCU Run autostart (SoraAura)");
            Ok(())
        } else {
            Err(DesktopError::Win32Error {
                context: "RegDeleteValueW(HKCU\\...\\Run)",
                code: err.0 as i32,
            })
        }
    };

    unsafe {
        let _ = RegCloseKey(hkey);
    }
    op_res
}

/// Checks whether the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\SoraAura`
/// entry currently exists.
pub fn is_autostart_enabled() -> Result<bool, DesktopError> {
    let mut size: u32 = 0;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("SoraAura"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if err == ERROR_SUCCESS {
        Ok(size > 2)
    } else if err == ERROR_FILE_NOT_FOUND {
        Ok(false)
    } else {
        Err(DesktopError::Win32Error {
            context: "RegGetValueW(HKCU\\...\\Run)",
            code: err.0 as i32,
        })
    }
}

/// Converts a DWM `0xAARRGGBB` colorization value to normalized linear-range `[r, g, b, 1.0]`.
pub fn argb_u32_to_rgba(argb: u32) -> [f32; 4] {
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    [r, g, b, 1.0]
}

/// Converts a Windows Registry `AccentColor` `0xAABBGGRR` value to normalized `[r, g, b, 1.0]`.
pub fn abgr_u32_to_rgba(abgr: u32) -> [f32; 4] {
    let r = (abgr & 0xFF) as f32 / 255.0;
    let g = ((abgr >> 8) & 0xFF) as f32 / 255.0;
    let b = ((abgr >> 16) & 0xFF) as f32 / 255.0;
    [r, g, b, 1.0]
}

/// Queries the active Windows accent/DWM colorization color as normalized `[r, g, b, 1.0]`.
/// Uses `DwmGetColorizationColor` with `HKCU\Software\Microsoft\Windows\DWM` registry fallback,
/// and falls back cleanly to Obsidian Studio Signal Teal (`FALLBACK_ACCENT_RGBA`).
pub fn query_windows_accent_rgba() -> [f32; 4] {
    let mut color: u32 = 0;
    let mut opaque = windows_core::BOOL(0);
    if unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }.is_ok() && (color & 0x00FF_FFFF) != 0 {
        return argb_u32_to_rgba(color);
    }

    if let Some(abgr) = read_hkcu_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")) {
        return abgr_u32_to_rgba(abgr);
    }

    if let Some(argb) = read_hkcu_dword(
        w!("Software\\Microsoft\\Windows\\DWM"),
        w!("ColorizationColor"),
    ) {
        return argb_u32_to_rgba(argb);
    }

    FALLBACK_ACCENT_RGBA
}

fn read_hkcu_dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut out: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut out as *mut u32).cast::<c_void>()),
            Some(&mut size),
        )
    };
    if err == ERROR_SUCCESS && size == size_of::<u32>() as u32 {
        Some(out)
    } else {
        None
    }
}

/// Parses the Windows CloudStore Night Light binary registry blob, returning `1.0` when Night
/// Light is enabled and `0.0` otherwise.
pub fn parse_night_light_blob(data: &[u8]) -> f32 {
    // Windows 10/11 stores Night Light state in a protobuf-like CloudStore blob where byte 18
    // is `0x15` when enabled (followed by `[0x10, 0x00]` at bytes 23..25) and `0x13` when disabled.
    if data.len() > 24 && data[18] == 0x15 {
        1.0
    } else {
        0.0
    }
}

/// Queries whether Windows Night Light is currently active (`1.0` = active, `0.0` = inactive).
/// Never fails; returns `0.0` if the registry key is unavailable.
pub fn query_night_light_factor() -> f32 {
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current\\default$windows.data.bluelightreduction.bluelightreductionstate\\windows.data.bluelightreduction.bluelightreductionstate"),
            w!("Data"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            Some(&mut size),
        )
    };
    if err == ERROR_SUCCESS {
        let len = (size as usize).min(buf.len());
        parse_night_light_blob(&buf[..len])
    } else {
        0.0
    }
}

/// Pure helper mapping an integer desktop cursor point `(px, py)` into normalized `[0.0..=1.0]`
/// coordinates inside `rect` (handles negative virtual-desktop rects cleanly).
pub fn cursor_point_to_norm(px: i32, py: i32, rect: PhysicalRect) -> [f32; 2] {
    if rect.width == 0 || rect.height == 0 {
        return [0.5, 0.5];
    }
    let u = ((px - rect.x) as f32 / rect.width as f32).clamp(0.0, 1.0);
    let v = ((py - rect.y) as f32 / rect.height as f32).clamp(0.0, 1.0);
    [u, v]
}

/// Passively samples the global mouse cursor via `GetCursorPos` (never steals input/focus) and
/// normalizes it into `[0.0..=1.0]` relative to the target monitor's [`PhysicalRect`].
pub fn query_cursor_norm(rect: PhysicalRect) -> [f32; 2] {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        cursor_point_to_norm(pt.x, pt.y, rect)
    } else {
        [0.5, 0.5]
    }
}

/// Sets Win10/Win11 DWM immersive dark mode on a window's titlebar (`DWMWA_USE_IMMERSIVE_DARK_MODE`).
pub fn set_dwm_dark_titlebar(hwnd: isize, dark: bool) -> Result<(), DesktopError> {
    if hwnd == 0 {
        return Err(DesktopError::Win32Error {
            context: "DwmSetWindowAttribute(null HWND)",
            code: 0,
        });
    }
    let hwnd = HWND(hwnd as *mut c_void);
    let enabled: i32 = i32::from(dark);
    let primary = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&enabled as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        )
    };
    if primary.is_ok() {
        return Ok(());
    }

    // Fallback for pre-20H1 Windows 10 builds (undocumented attribute ID 19).
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(19),
            (&enabled as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        )
        .map_err(|e| DesktopError::Win32Error {
            context: "DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)",
            code: e.code().0,
        })
    }
}

/// Toggles Windows desktop icons visibility via `SHELLDLL_DefView`'s standard Explorer shell
/// command (`WM_COMMAND 0x7402`), returning the resulting visibility (`true` = visible).
pub fn toggle_desktop_icons() -> Result<bool, DesktopError> {
    let h_defview = find_shell_defview_hwnd().ok_or(DesktopError::ShellNotReady)?;
    unsafe {
        let _ = SendMessageW(
            h_defview,
            WM_COMMAND,
            Some(WPARAM(0x7402)),
            Some(LPARAM(0)),
        );
        let visible = FindWindowExW(
            Some(h_defview),
            None,
            w!("SysListView32"),
            PCWSTR::null(),
        )
        .map(|lv| IsWindowVisible(lv).as_bool())
        .unwrap_or(true);
        debug!(visible, "Toggled Windows desktop icons visibility");
        Ok(visible)
    }
}

/// Registers a global Windows hotkey via `RegisterHotKey` on the daemon message window.
pub fn register_global_hotkey(
    hwnd: isize,
    id: i32,
    modifiers_mask: u32,
    virtual_key: u32,
) -> Result<(), DesktopError> {
    let target = (hwnd != 0).then_some(HWND(hwnd as *mut c_void));
    unsafe {
        RegisterHotKey(target, id, HOT_KEY_MODIFIERS(modifiers_mask), virtual_key).map_err(|e| {
            DesktopError::Win32Error {
                context: "RegisterHotKey",
                code: e.code().0,
            }
        })
    }
}

/// Unregisters a previously registered global Windows hotkey via `UnregisterHotKey`.
pub fn unregister_global_hotkey(hwnd: isize, id: i32) -> Result<(), DesktopError> {
    let target = (hwnd != 0).then_some(HWND(hwnd as *mut c_void));
    unsafe {
        UnregisterHotKey(target, id).map_err(|e| DesktopError::Win32Error {
            context: "UnregisterHotKey",
            code: e.code().0,
        })
    }
}

// ============================================================================
// Non-Activating Monitor Identify OSD Overlay (`S02` IdentifyMonitors)
// ============================================================================

const IDENTIFY_TIMER_ID: usize = 0x5257_4501;

static OVERLAY_LABELS: OnceLock<Mutex<std::collections::HashMap<isize, String>>> = OnceLock::new();
static OVERLAY_CLASS_REG: OnceLock<Result<(), i32>> = OnceLock::new();

fn overlay_labels() -> &'static Mutex<std::collections::HashMap<isize, String>> {
    OVERLAY_LABELS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Displays brief, non-activating topmost `#1`, `#2`, ... OSD number badges centered on each
/// monitor for `duration` (e.g. `2s`) without stealing keyboard focus (`S02` IdentifyMonitors).
/// Spawns a self-terminating background thread so callers never block.
pub fn show_monitor_identify_overlay(
    monitors: &[MonitorInfo],
    duration: Duration,
) -> Result<(), DesktopError> {
    if monitors.is_empty() {
        return Ok(());
    }
    let duration_ms = duration.as_millis().clamp(200, 10_000) as u32;
    let specs: Vec<(i32, i32, String)> = monitors
        .iter()
        .enumerate()
        .map(|(idx, mon)| {
            let badge_w = 240i32;
            let badge_h = 128i32;
            let cx = mon.x + (mon.width as i32 - badge_w) / 2;
            let cy = mon.y + (mon.height as i32 - badge_h) / 2;
            let label = format!("#{}  ({}×{})", idx + 1, mon.width, mon.height);
            (cx, cy, label)
        })
        .collect();

    std::thread::Builder::new()
        .name("rwe-monitor-identify".to_string())
        .spawn(move || {
            if let Err(err) = run_identify_overlay_thread(specs, duration_ms) {
                warn!(%err, "Monitor identify overlay thread exited with error");
            }
        })
        .map_err(|e| DesktopError::UnsupportedEnvironment(e.to_string()))?;

    Ok(())
}

fn ensure_overlay_window_class() -> Result<(), DesktopError> {
    let res = *OVERLAY_CLASS_REG.get_or_init(|| unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(identify_overlay_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("RweMonitorIdentifyOverlay"),
            ..Default::default()
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let code = windows::Win32::Foundation::GetLastError().0 as i32;
            if code == 1410 { Ok(()) } else { Err(code) }
        } else {
            Ok(())
        }
    });

    res.map_err(|code| DesktopError::Win32Error {
        context: "RegisterClassExW(RweMonitorIdentifyOverlay)",
        code,
    })
}

fn run_identify_overlay_thread(
    specs: Vec<(i32, i32, String)>,
    duration_ms: u32,
) -> Result<(), DesktopError> {
    ensure_overlay_window_class()?;

    let hinstance = unsafe {
        GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    };

    let mut hwnds = Vec::with_capacity(specs.len());
    for (x, y, label) in specs {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                w!("RweMonitorIdentifyOverlay"),
                w!("Monitor Identify"),
                WS_POPUP,
                x,
                y,
                240,
                128,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map_err(|e| DesktopError::Win32Error {
                context: "CreateWindowExW(IdentifyOverlay)",
                code: e.code().0,
            })?
        };
        if let Ok(mut map) = overlay_labels().lock() {
            map.insert(hwnd.0 as isize, label);
        }
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        hwnds.push(hwnd);
    }

    if let Some(&first) = hwnds.first() {
        unsafe {
            SetTimer(Some(first), IDENTIFY_TIMER_ID, duration_ms, None);
        }

        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        unsafe {
            let _ = KillTimer(Some(first), IDENTIFY_TIMER_ID);
        }
    }

    for hwnd in hwnds {
        if let Ok(mut map) = overlay_labels().lock() {
            map.remove(&(hwnd.0 as isize));
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    Ok(())
}

unsafe extern "system" fn identify_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER if wparam.0 == IDENTIFY_TIMER_ID => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 240,
                    bottom: 128,
                };
                // Obsidian Studio surface (#0B0E13 -> BGR 0x00130E0B) & Signal Teal border (#2DD4BF -> BGR 0x00BFD42D)
                let bg_brush = CreateSolidBrush(COLORREF(0x0013_0E0B));
                let border_brush = CreateSolidBrush(COLORREF(0x00BF_D42D));
                let _ = FillRect(hdc, &rect, bg_brush);
                let _ = FrameRect(hdc, &rect, border_brush);

                let font = CreateFontW(
                    32,
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    FF_DONTCARE.0 as u32,
                    w!("Segoe UI"),
                );
                let old_font = SelectObject(hdc, HGDIOBJ(font.0));
                let _ = SetBkMode(hdc, TRANSPARENT);
                let _ = SetTextColor(hdc, COLORREF(0x00BF_D42D));

                let label = overlay_labels()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&(hwnd.0 as isize)).cloned())
                    .unwrap_or_else(|| "#1".to_string());
                let mut wide: Vec<u16> = label.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut wide,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                let _ = SelectObject(hdc, old_font);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteObject(HGDIOBJ(bg_brush.0));
                let _ = DeleteObject(HGDIOBJ(border_brush.0));
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
