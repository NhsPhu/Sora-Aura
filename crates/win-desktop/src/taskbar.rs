//! Pure Out-of-Process Win32 Taskbar Styler (`SetWindowCompositionAttribute` + DWM).
//!
//! Zero DLL injection, zero `SetParent` / subclassing of `Shell_TrayWnd`, zero `explorer.exe`
//! crashes, and guaranteed idempotent panic-safe restoration via [`restore_all_taskbars`].

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rwe_core::{
    MonitorInfo, TaskbarArchitecture, TaskbarRuleAppearance, TaskbarRuntimeStatus,
    TaskbarSettings, TaskbarStyle,
};
use tracing::{debug, trace};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{AppVisibility, IAppVisibility};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow, SMTO_ABORTIFHUNG,
    SMTO_NORMAL, SendMessageTimeoutW, SendNotifyMessageW, WM_DWMCOMPOSITIONCHANGED,
    WM_SETTINGCHANGE,
};
use windows_core::{BOOL, PCWSTR, PWSTR, s, w};

use crate::host::{PhysicalRect, query_os_build_number};
use crate::occlusion::{
    DesktopWindowInfo, FULLSCREEN_COVERAGE_THRESHOLD, MAXIMIZED_COVERAGE_THRESHOLD,
    UserNotificationState, coverage_ratio, list_running_processes, resolve_primary_monitor_key,
};
use crate::power::PowerSnapshot;
use crate::taskbar_tap_client::{
    TapTargetEntry, TaskbarTapClient, is_tested_tap_windows_build, restore_global_tap,
};

/// Sliding window (10 minutes) for Explorer crash kill-switch detection.
pub const TAP_KILL_SWITCH_WINDOW_SECS: i64 = 600;

/// Maximum Explorer restarts within [`TAP_KILL_SWITCH_WINDOW_SECS`] before TAP auto-disables.
pub const TAP_KILL_SWITCH_THRESHOLD: usize = 2;

/// Records an Explorer restart timestamp (`now_unix`), prunes entries older than 10 minutes,
/// and returns `true` if the experimental TAP kill-switch must trip (`>= 2` crashes in 10 min).
pub fn record_explorer_crash_and_check_kill_switch(
    timestamps: &mut Vec<i64>,
    now_unix: i64,
) -> bool {
    timestamps.retain(|&ts| now_unix.saturating_sub(ts) <= TAP_KILL_SWITCH_WINDOW_SECS && ts <= now_unix + 60);
    timestamps.push(now_unix);
    timestamps.len() >= TAP_KILL_SWITCH_THRESHOLD
}

/// Windows 11 initial release build (`21H2`). Builds `>= 22000` upgrade `Blur` to `Acrylic`.
pub const WIN11_MIN_BUILD: u32 = 22000;

/// Win32 undocumented `WINDOWCOMPOSITIONATTRIB::WCA_ACCENT_POLICY` (`0x13` = `19`).
pub const WCA_ACCENT_POLICY: u32 = 0x13;

/// `ACCENT_STATE` values verified against `TranslucentTB/Common/undoc/user32.hpp`.
pub const ACCENT_DISABLED: u32 = 0;
pub const ACCENT_ENABLE_GRADIENT: u32 = 1;
pub const ACCENT_ENABLE_TRANSPARENTGRADIENT: u32 = 2;
pub const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
pub const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

/// Win11 `DWMWA_BORDER_COLOR` special sentinels.
const DWMWA_COLOR_NONE_VAL: u32 = 0xFFFF_FFFE;
const DWMWA_COLOR_DEFAULT_VAL: u32 = 0xFFFF_FFFF;

/// Win32 `ACCENT_POLICY` structure passed to `user32!SetWindowCompositionAttribute`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AccentPolicy {
    pub accent_state: u32,
    pub accent_flags: u32,
    pub gradient_color: u32,
    pub animation_id: i32,
}

/// Win32 `WINDOWCOMPOSITIONATTRIBDATA` wrapper for `SetWindowCompositionAttribute`.
#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;

static SWCA_FN: OnceLock<Option<SetWindowCompositionAttributeFn>> = OnceLock::new();
static TRACKED_STYLED_HWNDS: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();

fn tracked_hwnds() -> &'static Mutex<HashSet<isize>> {
    TRACKED_STYLED_HWNDS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn load_swca_fn() -> Option<SetWindowCompositionAttributeFn> {
    *SWCA_FN.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        let proc = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))?;
        Some(core::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            SetWindowCompositionAttributeFn,
        >(proc))
    })
}

/// Packs `[R, G, B, A]` (`0..=255`) into Win32 `0xAABBGGRR` (`ABGR`) color order used by
/// `ACCENT_POLICY::GradientColor`.
#[inline]
pub const fn rgba_to_abgr(rgba: [u8; 4]) -> u32 {
    ((rgba[3] as u32) << 24)
        | ((rgba[2] as u32) << 16)
        | ((rgba[1] as u32) << 8)
        | (rgba[0] as u32)
}

/// Pure, deterministic builder translating a [`TaskbarRuleAppearance`] + `os_build` into the exact
/// Win32 [`AccentPolicy`] contract verified against `TranslucentTB`:
/// - `Normal`: `ACCENT_DISABLED` (`0`), `flags = 0`, `color = 0`
/// - `Clear`: `ACCENT_ENABLE_TRANSPARENTGRADIENT` (`2`), `flags = 2`, `0x00000000` when `alpha == 0`
/// - `Opaque`: `ACCENT_ENABLE_GRADIENT` (`1`) if `alpha == 255` else `2`, `flags = 2`
/// - `Blur`: `ACCENT_ENABLE_BLURBEHIND` (`3`, `flags = 2`) on Win10; auto-upgrades to `Acrylic`
///   (`4`, `flags = 0`, `alpha.max(1)`) on Win11 (`os_build >= 22000`)
/// - `Acrylic`: `ACCENT_ENABLE_ACRYLICBLURBEHIND` (`4`), **`flags = 0`**, **`alpha.max(1)`**
pub fn build_accent_policy(appearance: TaskbarRuleAppearance, os_build: u32) -> AccentPolicy {
    let [r, g, b, a] = appearance.color_rgba;
    match appearance.style {
        TaskbarStyle::Normal => AccentPolicy {
            accent_state: ACCENT_DISABLED,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        },
        TaskbarStyle::Clear => {
            let color = if a == 0 {
                0x0000_0000
            } else {
                rgba_to_abgr([r, g, b, a])
            };
            AccentPolicy {
                accent_state: ACCENT_ENABLE_TRANSPARENTGRADIENT,
                accent_flags: 2,
                gradient_color: color,
                animation_id: 0,
            }
        }
        TaskbarStyle::Opaque => AccentPolicy {
            accent_state: if a == 255 {
                ACCENT_ENABLE_GRADIENT
            } else {
                ACCENT_ENABLE_TRANSPARENTGRADIENT
            },
            accent_flags: 2,
            gradient_color: rgba_to_abgr([r, g, b, a]),
            animation_id: 0,
        },
        TaskbarStyle::Blur => {
            if os_build >= WIN11_MIN_BUILD {
                // Win11 22H2+ breaks ACCENT_ENABLE_BLURBEHIND; auto-upgrade to Acrylic safely.
                AccentPolicy {
                    accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                    accent_flags: 0,
                    gradient_color: rgba_to_abgr([r, g, b, a.max(1)]),
                    animation_id: 0,
                }
            } else {
                AccentPolicy {
                    accent_state: ACCENT_ENABLE_BLURBEHIND,
                    accent_flags: 2,
                    gradient_color: rgba_to_abgr([r, g, b, a]),
                    animation_id: 0,
                }
            }
        }
        TaskbarStyle::Acrylic => AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 0,
            gradient_color: rgba_to_abgr([r, g, b, a.max(1)]),
            animation_id: 0,
        },
    }
}

/// Pure, deterministic per-monitor rule resolver following exact spec precedence:
/// 1. `!settings.enabled` -> `Normal`
/// 2. `rules.restore_on_fullscreen && monitor_has_fullscreen` -> `Normal`
/// 3. `rules.on_battery` when `Some(...)` and `(power.on_battery || power.battery_saver)`
/// 4. `rules.on_start_open` when `Some(...)` and `start_open_on_monitor`
/// 5. `rules.on_maximized` when `Some(...)` and `monitor_has_maximized`
/// 6. `settings.desktop`
pub fn resolve_taskbar_appearance(
    settings: &TaskbarSettings,
    monitor_has_fullscreen: bool,
    monitor_has_maximized: bool,
    start_open_on_monitor: bool,
    power: &PowerSnapshot,
) -> TaskbarRuleAppearance {
    if !settings.enabled {
        return TaskbarRuleAppearance {
            style: TaskbarStyle::Normal,
            color_rgba: [0, 0, 0, 0],
            show_border_line: true,
        };
    }

    if settings.rules.restore_on_fullscreen && monitor_has_fullscreen {
        return TaskbarRuleAppearance {
            style: TaskbarStyle::Normal,
            color_rgba: [0, 0, 0, 0],
            show_border_line: true,
        };
    }

    if (power.on_battery || power.battery_saver)
        && let Some(rule) = settings.rules.on_battery
    {
        return rule.clamped();
    }

    if start_open_on_monitor
        && let Some(rule) = settings.rules.on_start_open
    {
        return rule.clamped();
    }

    if monitor_has_maximized
        && let Some(rule) = settings.rules.on_maximized
    {
        return rule.clamped();
    }

    settings.desktop.clamped()
}

/// Applies `SetWindowCompositionAttribute(WCA_ACCENT_POLICY)` to `hwnd`.
/// NEVER calls `SetLayeredWindowAttributes` on taskbar HWNDs.
fn apply_swca_policy(hwnd: HWND, mut policy: AccentPolicy) -> bool {
    let Some(swca) = load_swca_fn() else {
        return false;
    };
    let mut data = WindowCompositionAttribData {
        attrib: WCA_ACCENT_POLICY,
        pv_data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
        cb_data: size_of::<AccentPolicy>(),
    };
    // SAFETY: `swca` is loaded from `user32.dll`, `data` points to stack-local `AccentPolicy`
    // with exact byte size for the duration of the synchronous call.
    unsafe { swca(hwnd, &mut data).as_bool() }
}

/// Applies or clears `DWMWA_BORDER_COLOR` (`DWMWA_COLOR_NONE` vs `DWMWA_COLOR_DEFAULT`).
fn apply_border_line(hwnd: HWND, show_border_line: bool, os_build: u32) {
    if os_build < WIN11_MIN_BUILD {
        return;
    }
    let color: u32 = if show_border_line {
        DWMWA_COLOR_DEFAULT_VAL
    } else {
        DWMWA_COLOR_NONE_VAL
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&color as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
    }
}

/// Win32 `WM_DWMCOLORIZATIONCOLORCHANGED` (`0x0320`) prompting stock taskbar chrome repaint.
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;

/// Detects conflicting third-party taskbar XAML-injection tools (e.g. `TranslucentTB.exe`)
/// so Sora Aura skips experimental TAP instead of fighting over Explorer's XAML slot.
pub fn detect_conflicting_taskbar_process<'a>(
    process_names: impl IntoIterator<Item = &'a str>,
) -> Option<&'static str> {
    for name in process_names {
        if name.eq_ignore_ascii_case("translucenttb.exe") {
            return Some("TranslucentTB.exe");
        }
    }
    None
}

/// Sends targeted, non-broadcast repaint messages directly to a taskbar `HWND` so Explorer
/// cleanly repaints stock Win10/11 chrome without stuttering fullscreen games (`HWND_BROADCAST`).
fn notify_taskbar_stock_repaint(hwnd: HWND) {
    unsafe {
        let _ = SendNotifyMessageW(hwnd, WM_DWMCOMPOSITIONCHANGED, WPARAM(1), LPARAM(0));
        let _ = SendNotifyMessageW(hwnd, WM_DWMCOLORIZATIONCOLORCHANGED, WPARAM(0), LPARAM(0));
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            500,
            None,
        );
    }
}

/// Global, idempotent, panic-safe restoration of every taskbar HWND styled by Sora Aura.
/// Also signals any connected Win11 XAML TAP (`sora_taskbar_tap.dll`) to restore native opacity.
/// Safe to invoke from `std::panic::set_hook`, `WM_ENDSESSION`, `Drop`, and clean shutdown.
pub fn restore_all_taskbars() {
    restore_global_tap();

    let hwnds: Vec<isize> = match tracked_hwnds().lock() {
        Ok(mut guard) => guard.drain().collect(),
        Err(poisoned) => poisoned.into_inner().drain().collect(),
    };
    if hwnds.is_empty() {
        return;
    }
    let os_build = query_os_build_number();
    let normal_policy = AccentPolicy {
        accent_state: ACCENT_DISABLED,
        accent_flags: 0,
        gradient_color: 0,
        animation_id: 0,
    };

    for raw in hwnds {
        if raw == 0 {
            continue;
        }
        let hwnd = HWND(raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            continue;
        }
        let _ = apply_swca_policy(hwnd, normal_policy);
        apply_border_line(hwnd, true, os_build);
        notify_taskbar_stock_repaint(hwnd);
    }
    debug!("Restored all tracked taskbar HWNDs to stock Windows appearance");
}

/// Classifies the running `explorer.exe` taskbar architecture (`Classic`, `Mixed`, or `Xaml`)
/// using child XAML island count on `Shell_TrayWnd` + OS build number (out-of-process, zero injection).
pub fn detect_taskbar_architecture() -> TaskbarArchitecture {
    let os_build = query_os_build_number();
    if os_build > 0 && os_build < WIN11_MIN_BUILD {
        return TaskbarArchitecture::Classic;
    }

    let primary = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) };
    let Ok(tray_hwnd) = primary else {
        return if os_build >= 22621 {
            TaskbarArchitecture::Xaml
        } else if os_build >= WIN11_MIN_BUILD {
            TaskbarArchitecture::Mixed
        } else {
            TaskbarArchitecture::Unknown
        };
    };
    if tray_hwnd.0.is_null() {
        return TaskbarArchitecture::Unknown;
    }

    let mut xaml_islands: usize = 0;
    unsafe extern "system" fn count_xaml_children(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let count_ptr = lparam.0 as *mut usize;
        if count_ptr.is_null() {
            return BOOL(0);
        }
        let cls = read_class_name(hwnd);
        if cls == "Windows.UI.Composition.DesktopWindowContentBridge" {
            let title = read_window_text(hwnd);
            if title == "DesktopWindowXamlSource" || title.is_empty() {
                unsafe {
                    *count_ptr += 1;
                }
            }
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumChildWindows(
            Some(tray_hwnd),
            Some(count_xaml_children),
            LPARAM((&mut xaml_islands as *mut usize) as isize),
        );
    }

    classify_architecture_from_probe(os_build, xaml_islands)
}

/// Pure classifier mapping `(os_build, xaml_island_count)` to [`TaskbarArchitecture`].
pub fn classify_architecture_from_probe(
    os_build: u32,
    xaml_island_count: usize,
) -> TaskbarArchitecture {
    if os_build > 0 && os_build < WIN11_MIN_BUILD {
        return TaskbarArchitecture::Classic;
    }
    match xaml_island_count {
        0 => {
            if os_build >= 22621 {
                TaskbarArchitecture::Xaml
            } else if os_build >= WIN11_MIN_BUILD {
                TaskbarArchitecture::Mixed
            } else {
                TaskbarArchitecture::Classic
            }
        }
        1 => TaskbarArchitecture::Xaml,
        _ => TaskbarArchitecture::Mixed,
    }
}

/// Detects whether Windows Start Menu, Search, Notification Center, Quick Settings, or Widgets
/// flyout is currently open, returning the matching monitor key if detected.
pub fn detect_shell_flyout_monitor(monitors: &[MonitorInfo]) -> Option<String> {
    if monitors.is_empty() {
        return None;
    }

    let fg = unsafe { GetForegroundWindow() };
    let launcher_visible = query_app_visibility_launcher_visible();

    if !fg.0.is_null() && is_shell_flyout_hwnd(fg) {
        return resolve_hwnd_monitor_key(fg, monitors).or_else(|| primary_monitor_key(monitors));
    }

    if launcher_visible {
        if !fg.0.is_null()
            && let Some(key) = resolve_hwnd_monitor_key(fg, monitors)
        {
            return Some(key);
        }
        return primary_monitor_key(monitors);
    }

    None
}

thread_local! {
    static CACHED_APP_VISIBILITY: std::cell::RefCell<Option<IAppVisibility>> =
        const { std::cell::RefCell::new(None) };
}

fn query_app_visibility_launcher_visible() -> bool {
    CACHED_APP_VISIBILITY.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else {
            return false;
        };
        if slot.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                *slot = CoCreateInstance(&AppVisibility, None, CLSCTX_ALL).ok();
            }
        }
        let Some(vis) = slot.as_ref() else {
            return false;
        };
        match unsafe { vis.IsLauncherVisible() } {
            Ok(b) => b.as_bool(),
            Err(_) => {
                // Explorer restarted its COM server; drop cached proxy so next tick reconnects cleanly.
                *slot = None;
                false
            }
        }
    })
}

/// Returns `true` when `class_name` and `process_name` correspond to a Windows Shell flyout
/// (Start Menu, Search, Quick Settings / Notification Center, Widgets).
pub fn is_shell_flyout_process_and_class(process_name: &str, class_name: &str) -> bool {
    let is_host_proc = process_name.eq_ignore_ascii_case("StartMenuExperienceHost.exe")
        || process_name.eq_ignore_ascii_case("SearchHost.exe")
        || process_name.eq_ignore_ascii_case("SearchApp.exe")
        || process_name.eq_ignore_ascii_case("ShellExperienceHost.exe")
        || process_name.eq_ignore_ascii_case("Widgets.exe");
    if !is_host_proc {
        return false;
    }
    matches!(
        class_name,
        "Windows.UI.Core.CoreWindow"
            | "ApplicationFrameWindow"
            | "XamlExplorerHostIslandWindow"
            | "Windows.UI.Composition.DesktopWindowContentBridge"
    ) || !class_name.is_empty()
}

fn is_shell_flyout_hwnd(hwnd: HWND) -> bool {
    let class_name = read_class_name(hwnd);
    if class_name.is_empty() {
        return false;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return false;
    }
    let Some(proc_name) = query_process_basename(pid) else {
        return false;
    };
    is_shell_flyout_process_and_class(&proc_name, &class_name)
}

fn resolve_hwnd_monitor_key(hwnd: HWND, monitors: &[MonitorInfo]) -> Option<String> {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.0.is_null() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        let rect = PhysicalRect {
            x: mi.rcMonitor.left,
            y: mi.rcMonitor.top,
            width: (mi.rcMonitor.right - mi.rcMonitor.left).max(0) as u32,
            height: (mi.rcMonitor.bottom - mi.rcMonitor.top).max(0) as u32,
        };
        if let Some(key) = resolve_primary_monitor_key(rect, monitors) {
            return Some(key);
        }
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        let rect = PhysicalRect {
            x: rc.left,
            y: rc.top,
            width: (rc.right - rc.left).max(0) as u32,
            height: (rc.bottom - rc.top).max(0) as u32,
        };
        return resolve_primary_monitor_key(rect, monitors);
    }
    None
}

fn primary_monitor_key(monitors: &[MonitorInfo]) -> Option<String> {
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| m.monitor_key.clone())
}

/// Discovered Windows taskbar HWND mapped to its host monitor.
#[derive(Debug, Clone)]
pub struct TaskbarWindowInfo {
    pub hwnd: isize,
    pub is_primary: bool,
    pub monitor_key: Option<String>,
    pub rect: PhysicalRect,
}

/// Enumerates primary `Shell_TrayWnd` and (optionally) all `Shell_SecondaryTrayWnd` taskbars.
pub fn enumerate_taskbar_windows(
    monitors: &[MonitorInfo],
    include_secondary: bool,
) -> Vec<TaskbarWindowInfo> {
    let mut out = Vec::with_capacity(monitors.len().max(1));

    if let Ok(primary) = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        && !primary.0.is_null()
    {
        let rect = read_hwnd_rect(primary);
        let mon_key =
            resolve_hwnd_monitor_key(primary, monitors).or_else(|| primary_monitor_key(monitors));
        out.push(TaskbarWindowInfo {
            hwnd: primary.0 as isize,
            is_primary: true,
            monitor_key: mon_key,
            rect,
        });
    }

    if include_secondary {
        let mut cursor: Option<HWND> = None;
        while out.len() < 16 {
            match unsafe {
                FindWindowExW(None, cursor, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
            } {
                Ok(hwnd) if !hwnd.0.is_null() => {
                    cursor = Some(hwnd);
                    let rect = read_hwnd_rect(hwnd);
                    let mon_key = resolve_hwnd_monitor_key(hwnd, monitors);
                    out.push(TaskbarWindowInfo {
                        hwnd: hwnd.0 as isize,
                        is_primary: false,
                        monitor_key: mon_key,
                        rect,
                    });
                }
                _ => break,
            }
        }
    }

    out
}

/// Periodic SWCA re-assert cadence preventing Explorer from silently resetting taskbar blur/clear
/// on primary or secondary monitors after window focus or taskbar hover changes.
const SWCA_REASSERT_INTERVAL: Duration = Duration::from_secs(5);

/// Stateful Windows Taskbar Styler managing primary & secondary taskbar HWNDs
/// via SWCA + opt-in Win11 XAML Diagnostics TAP (`sora_taskbar_tap.dll`).
#[derive(Debug)]
pub struct TaskbarStyler {
    os_build: u32,
    architecture: TaskbarArchitecture,
    tap_client: TaskbarTapClient,
    /// Cached `(AccentPolicy, show_border_line)` last applied to each taskbar HWND.
    last_applied: HashMap<isize, (AccentPolicy, bool)>,
    /// Cached `show_border_line` last pushed via `DWMWA_BORDER_COLOR` per HWND.
    last_border_applied: HashMap<isize, bool>,
    /// Set of HWNDs that have already received `WM_DWMCOMPOSITIONCHANGED` upon entering `Normal`
    /// (prevents flooding Explorer on every tick!).
    restored_normal_hwnds: HashSet<isize>,
    last_swca_reassert: Instant,
    cached_conflict: Option<(Instant, Option<&'static str>)>,
    tap_connected_since: Option<Instant>,
    last_status: TaskbarRuntimeStatus,
    was_enabled: bool,
}

impl Default for TaskbarStyler {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarStyler {
    pub fn new() -> Self {
        let os_build = query_os_build_number();
        let architecture = detect_taskbar_architecture();
        Self {
            os_build,
            architecture,
            tap_client: TaskbarTapClient::new(),
            last_applied: HashMap::new(),
            last_border_applied: HashMap::new(),
            restored_normal_hwnds: HashSet::new(),
            last_swca_reassert: Instant::now() - SWCA_REASSERT_INTERVAL,
            cached_conflict: None,
            tap_connected_since: None,
            last_status: TaskbarRuntimeStatus {
                architecture,
                active_style: TaskbarStyle::Normal,
                styled_taskbar_count: 0,
                tap_active: false,
                tap_build_supported: is_tested_tap_windows_build(os_build),
                tap_kill_switch_tripped: false,
                tap_warning: None,
                widget_visible: false,
                widget_hidden_reason: None,
            },
            was_enabled: false,
        }
    }

    pub fn architecture(&self) -> TaskbarArchitecture {
        self.architecture
    }

    pub fn last_status(&self) -> &TaskbarRuntimeStatus {
        &self.last_status
    }

    /// Re-probes taskbar architecture (e.g. after `TaskbarCreated` Explorer restart).
    pub fn reset_after_explorer_restart(&mut self) {
        self.architecture = detect_taskbar_architecture();
        self.tap_client.reset_after_explorer_restart();
        self.tap_connected_since = None;
        self.cached_conflict = None;
        self.last_applied.clear();
        self.last_border_applied.clear();
        self.restored_normal_hwnds.clear();
    }

    fn check_conflicting_taskbar_app(&mut self, now: Instant) -> Option<&'static str> {
        const CONFLICT_CACHE_TTL: Duration = Duration::from_secs(10);
        if let Some((checked_at, cached)) = self.cached_conflict
            && now.saturating_duration_since(checked_at) < CONFLICT_CACHE_TTL
        {
            return cached;
        }
        let procs = list_running_processes();
        let found = detect_conflicting_taskbar_process(
            procs.iter().map(|p| p.process_name.as_str()),
        );
        self.cached_conflict = Some((now, found));
        found
    }

    /// Evaluates dynamic rules per monitor and applies styling to primary/secondary taskbars.
    /// When `settings.enabled == false`, cleanly restores all styled taskbars once.
    pub fn apply(
        &mut self,
        settings: &TaskbarSettings,
        monitors: &[MonitorInfo],
        windows: &[DesktopWindowInfo],
        power: &PowerSnapshot,
        quns: UserNotificationState,
        force_reapply: bool,
    ) -> TaskbarRuntimeStatus {
        let tap_build_supported = is_tested_tap_windows_build(self.os_build);
        if !settings.enabled {
            if self.was_enabled || !self.last_applied.is_empty() {
                self.restore_all();
                self.was_enabled = false;
            }
            self.last_status = TaskbarRuntimeStatus {
                architecture: self.architecture,
                active_style: TaskbarStyle::Normal,
                styled_taskbar_count: 0,
                tap_active: false,
                tap_build_supported,
                tap_kill_switch_tripped: settings.tap_kill_switch_tripped,
                tap_warning: None,
                widget_visible: self.last_status.widget_visible,
                widget_hidden_reason: self.last_status.widget_hidden_reason.clone(),
            };
            return self.last_status.clone();
        }

        self.was_enabled = true;

        // If `apply_all_monitors` changed from true -> false, restore secondary taskbars immediately.
        let all_taskbars = enumerate_taskbar_windows(monitors, true);
        let start_monitor = detect_shell_flyout_monitor(monitors);

        let mut primary_active_style = settings.desktop.style;
        let mut primary_hwnd: Option<HWND> = None;
        let mut styled_count = 0usize;
        let mut tap_targets: Vec<TapTargetEntry> = Vec::with_capacity(all_taskbars.len());
        let mut live_hwnds = HashSet::with_capacity(all_taskbars.len());

        let now = Instant::now();
        let periodic_reassert = now.duration_since(self.last_swca_reassert) >= SWCA_REASSERT_INTERVAL;
        if force_reapply || periodic_reassert {
            self.last_swca_reassert = now;
        }
        let effective_force = force_reapply || periodic_reassert;

        for tb in &all_taskbars {
            live_hwnds.insert(tb.hwnd);
            let hwnd = HWND(tb.hwnd as *mut c_void);
            if tb.is_primary {
                primary_hwnd = Some(hwnd);
            }

            if !tb.is_primary && !settings.apply_all_monitors {
                self.apply_normal_throttled(hwnd, tb.hwnd);
                continue;
            }

            let mon_opt = tb
                .monitor_key
                .as_deref()
                .and_then(|k| monitors.iter().find(|m| m.monitor_key == k));

            let (has_fullscreen, has_maximized) = if let Some(mon) = mon_opt {
                evaluate_monitor_window_flags(mon, windows, quns)
            } else {
                (quns.is_fullscreen_or_busy(), false)
            };

            let start_open_here = match (start_monitor.as_deref(), tb.monitor_key.as_deref()) {
                (Some(sm), Some(mk)) => sm == mk,
                (Some(_), None) => tb.is_primary,
                _ => false,
            };

            let appearance = resolve_taskbar_appearance(
                settings,
                has_fullscreen,
                has_maximized,
                start_open_here,
                power,
            );

            if tb.is_primary {
                primary_active_style = appearance.style;
            }

            let policy = build_accent_policy(appearance, self.os_build);
            let is_normal = appearance.style == TaskbarStyle::Normal;

            if is_normal {
                self.apply_normal_throttled(hwnd, tb.hwnd);
            } else {
                tap_targets.push(TapTargetEntry {
                    hwnd: tb.hwnd as u64,
                    fill_opacity_milli: 0,
                    stroke_opacity_milli: if appearance.show_border_line { 1000 } else { 0 },
                });
                let prev = self.last_applied.get(&tb.hwnd).copied();
                let policy_changed = effective_force
                    || prev != Some((policy, appearance.show_border_line));
                if policy_changed && apply_swca_policy(hwnd, policy) {
                    let border_changed = force_reapply
                        || self.last_border_applied.get(&tb.hwnd) != Some(&appearance.show_border_line);
                    if border_changed {
                        apply_border_line(hwnd, appearance.show_border_line, self.os_build);
                        self.last_border_applied
                            .insert(tb.hwnd, appearance.show_border_line);
                    }
                    self.last_applied
                        .insert(tb.hwnd, (policy, appearance.show_border_line));
                    self.restored_normal_hwnds.remove(&tb.hwnd);
                    if let Ok(mut guard) = tracked_hwnds().lock() {
                        guard.insert(tb.hwnd);
                    }
                    trace!(
                        hwnd = tb.hwnd,
                        style = appearance.style.as_str(),
                        state = policy.accent_state,
                        flags = policy.accent_flags,
                        abgr = format_args!("0x{:08X}", policy.gradient_color),
                        "Applied taskbar SWCA policy"
                    );
                }
                styled_count += 1;
            }
        }

        // Coordinate opt-in experimental Win11 XAML TAP (`sora_taskbar_tap.dll`).
        // Disabled by default, gated on tested Windows builds and Explorer crash kill-switch.
        let mut tap_warning: Option<String> = None;
        let tap_active = if self.architecture == TaskbarArchitecture::Xaml {
            if !settings.experimental_tap_enabled {
                self.tap_client.send_restore();
                self.tap_connected_since = None;
                false
            } else if settings.tap_kill_switch_tripped {
                self.tap_client.send_restore();
                self.tap_connected_since = None;
                tap_warning = Some(
                    "Experimental TAP auto-disabled after >=2 Explorer restarts in 10 minutes."
                        .to_string(),
                );
                false
            } else if !tap_build_supported {
                self.tap_client.send_restore();
                self.tap_connected_since = None;
                tap_warning = Some(format!(
                    "Windows build {} is outside the verified TAP range (22621-27999); using SWCA-only.",
                    self.os_build
                ));
                false
            } else if !tap_targets.is_empty() {
                // Non-blocking warning when TranslucentTB.exe is also running: MusicBar-grade
                // blind-mode TAP still works, while alerting the user if styles compete.
                if let Some(conflict) = self.check_conflicting_taskbar_app(now) {
                    tap_warning = Some(format!(
                        "{conflict} đang chạy song song — hãy thoát {conflict} nếu thanh tác vụ bị tranh chấp hiệu ứng. / {conflict} is also running; exit it if taskbar styles conflict."
                    ));
                }
                self.tap_client.publish_targets(&tap_targets);
                let ready = primary_hwnd
                    .map(|hwnd| self.tap_client.ensure_injected(hwnd))
                    .unwrap_or_else(|| self.tap_client.is_ready());
                let cleared = self.tap_client.is_confirmed_cleared();
                if cleared {
                    self.tap_connected_since.get_or_insert(now);
                    true
                } else if ready {
                    let since = *self.tap_connected_since.get_or_insert(now);
                    if now.saturating_duration_since(since) >= Duration::from_secs(3) {
                        if tap_warning.is_none() {
                            tap_warning = Some(
                                "TAP đã gắn vào Explorer nhưng chưa ẩn được lớp nền XAML; đang giữ SWCA. / TAP attached to Explorer but XAML backdrop is not cleared yet."
                                    .to_string(),
                            );
                        }
                        false
                    } else {
                        true
                    }
                } else {
                    self.tap_connected_since = None;
                    false
                }
            } else {
                self.tap_client.send_restore();
                self.tap_connected_since = None;
                false
            }
        } else {
            false
        };

        self.last_applied.retain(|h, _| live_hwnds.contains(h));
        self.last_border_applied.retain(|h, _| live_hwnds.contains(h));
        self.restored_normal_hwnds
            .retain(|h| live_hwnds.contains(h));

        self.last_status = TaskbarRuntimeStatus {
            architecture: self.architecture,
            active_style: primary_active_style,
            styled_taskbar_count: styled_count,
            tap_active,
            tap_build_supported,
            tap_kill_switch_tripped: settings.tap_kill_switch_tripped,
            tap_warning,
            widget_visible: self.last_status.widget_visible,
            widget_hidden_reason: self.last_status.widget_hidden_reason.clone(),
        };
        self.last_status.clone()
    }

    fn apply_normal_throttled(&mut self, hwnd: HWND, raw: isize) {
        if self.restored_normal_hwnds.contains(&raw) {
            return;
        }
        let normal_policy = AccentPolicy {
            accent_state: ACCENT_DISABLED,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        };
        let _ = apply_swca_policy(hwnd, normal_policy);
        apply_border_line(hwnd, true, self.os_build);
        self.last_border_applied.remove(&raw);
        // Send targeted stock repaint messages strictly ONCE per transition into Normal!
        if self.last_applied.remove(&raw).is_some() {
            notify_taskbar_stock_repaint(hwnd);
        }
        self.restored_normal_hwnds.insert(raw);
        if let Ok(mut guard) = tracked_hwnds().lock() {
            guard.remove(&raw);
        }
    }

    /// Restores every taskbar HWND styled by this instance (and globally tracked HWNDs + TAP).
    pub fn restore_all(&mut self) {
        self.tap_client.send_restore();
        restore_all_taskbars();
        self.last_applied.clear();
        self.last_border_applied.clear();
        self.restored_normal_hwnds.clear();
        self.last_status.active_style = TaskbarStyle::Normal;
        self.last_status.styled_taskbar_count = 0;
        self.last_status.tap_active = false;
    }
}

impl Drop for TaskbarStyler {
    fn drop(&mut self) {
        if self.was_enabled || !self.last_applied.is_empty() {
            self.restore_all();
        }
        self.tap_client.shutdown();
    }
}

/// Evaluates whether a monitor currently has a fullscreen or maximized visible window.
pub fn evaluate_monitor_window_flags(
    mon: &MonitorInfo,
    windows: &[DesktopWindowInfo],
    quns: UserNotificationState,
) -> (bool, bool) {
    let mon_rect = PhysicalRect {
        x: mon.x,
        y: mon.y,
        width: mon.width,
        height: mon.height,
    };
    let work_rect = PhysicalRect {
        x: mon.work_x,
        y: mon.work_y,
        width: mon.work_width,
        height: mon.work_height,
    };

    let mut has_fullscreen = false;
    let mut has_maximized = false;

    for win in windows {
        let same_monitor = win
            .monitor_key
            .as_deref()
            .is_some_and(|k| k == mon.monitor_key)
            || coverage_ratio(win.rect, work_rect) >= MAXIMIZED_COVERAGE_THRESHOLD;
        if !same_monitor {
            continue;
        }
        if coverage_ratio(win.rect, mon_rect) >= FULLSCREEN_COVERAGE_THRESHOLD {
            has_fullscreen = true;
        }
        if win.is_maximized || coverage_ratio(win.rect, work_rect) >= MAXIMIZED_COVERAGE_THRESHOLD {
            has_maximized = true;
        }
    }

    // Only true exclusive D3D fullscreen (never `QUNS_BUSY`, which fires on ordinary maximized
    // desktop windows) should force fullscreen taskbar fallback when no window covers >= 98%.
    if !has_fullscreen
        && matches!(quns, UserNotificationState::RunningD3dFullScreen)
        && mon.is_primary
    {
        has_fullscreen = true;
    }

    (has_fullscreen, has_maximized)
}

fn read_hwnd_rect(hwnd: HWND) -> PhysicalRect {
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        PhysicalRect {
            x: rc.left,
            y: rc.top,
            width: (rc.right - rc.left).max(0) as u32,
            height: (rc.bottom - rc.top).max(0) as u32,
        }
    } else {
        PhysicalRect::default()
    }
}

fn read_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn read_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn query_process_basename(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::detect_conflicting_taskbar_process;

    #[test]
    fn detect_conflicting_taskbar_process_matches_translucenttb_case_insensitively() {
        assert_eq!(
            detect_conflicting_taskbar_process(["explorer.exe", "TranslucentTB.exe", "SoraAura.exe"]),
            Some("TranslucentTB.exe")
        );
        assert_eq!(
            detect_conflicting_taskbar_process(["translucenttb.exe"]),
            Some("TranslucentTB.exe")
        );
        assert_eq!(
            detect_conflicting_taskbar_process(["explorer.exe", "SoraAura.exe", "SoraAuraDaemon.exe"]),
            None
        );
    }
}
