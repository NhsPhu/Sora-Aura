//! Native Direct2D + DirectWrite Windows 11 Fluent Taskbar Telemetry Widget (`0% GPU`, `< 4 MB RAM`).
//!
//! Architecture:
//! - Independent top-level layered window (`WS_POPUP`, `WS_EX_LAYERED | WS_EX_TOOLWINDOW |
//!   WS_EX_TOPMOST | WS_EX_NOACTIVATE`, `WM_MOUSEACTIVATE => MA_NOACTIVATE`) — NEVER cross-process
//!   `SetParent` to `Shell_TrayWnd`!
//! - Native **Direct2D (`ID2D1DCRenderTarget`, software) + DirectWrite (`Segoe UI Variable Text` +
//!   OpenType `tnum` tabular figures + `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`)** bound directly to a
//!   32-bit premultiplied `CreateDIBSection` -> atomic `UpdateLayeredWindow(ULW_ALPHA)`.
//! - Two visual styles: **`GlassPill`** (34dp Fluent obsidian-navy glass capsule with cyan shimmer)
//!   and **`MinimalFloating`** (zero background box, readability shadow directly over transparent taskbar).
//! - **Zero System Tray Overlap**: cached `IUIAutomation` live Win11 XAML taskbar probe reading exact
//!   `SystemTray.*` / `NotificationChevron` / `WidgetsButton` / `StartButton` / app-icon bounds, with
//!   safe `320dp` Win11 fallback, hard right-edge clamping, and far-left empty-zone `Auto` placement.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use rwe_core::{
    DaemonTelemetry, SystemMetricsSnapshot, TaskbarWidgetAnchor, TaskbarWidgetSettings,
    TaskbarWidgetStyle,
};
use rwe_win_desktop::{
    PhysicalRect, PowerSnapshot, UserNotificationState, format_bytes_rate,
};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{
    COLORREF, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Brush, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW,
    FindWindowW, GetWindowRect, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MA_NOACTIVATE,
    RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
    ULW_ALPHA, UpdateLayeredWindow, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows_core::{BOOL, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

/// Standard Win32 `WM_MOUSELEAVE` (`0x02A3`, emitted after `TrackMouseEvent(TME_LEAVE)`).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Registered Win32 window class name (explicitly ignored by `rwe_win_desktop::occlusion`).
#[allow(dead_code)]
pub const TASKBAR_WIDGET_CLASS_NAME: &str = "SoraAuraTaskbarWidget";

/// Refresh interval for cached `IUIAutomation` taskbar zone scan (avoids overhead on hover redraws).
const UIA_PROBE_REFRESH_INTERVAL: Duration = Duration::from_secs(4);

/// Maximum descendant UIA elements inspected per taskbar scan (bounds latency `< 1 ms`).
const MAX_UIA_SCAN_ELEMENTS: i32 = 256;

/// Interactive action emitted when the user clicks a zone on the taskbar widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetAction {
    TogglePause,
    ToggleMute,
    NextWallpaper,
    OpenUi,
}

/// Interactive zone rectangle in widget-local physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitZone {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub action: WidgetAction,
}

impl HitZone {
    #[inline]
    pub const fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Snapshot of Windows taskbar bounds & live UIA zones used for collision-free DPI-aware placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskbarGeometryEnv {
    pub tray_rect: PhysicalRect,
    pub monitor_rect: PhysicalRect,
    /// Exact UIA physical pixel left edge of Win11 XAML System Tray (`SystemTray.*` / chevron).
    pub system_tray_left: Option<i32>,
    /// Legacy `TrayNotifyWnd` left edge (validated against sane min width before trusting).
    pub tray_notify_left: Option<i32>,
    /// Exact UIA physical pixel right edge of Win11 `WidgetsButton` when actually present.
    pub widgets_right: Option<i32>,
    /// Exact UIA physical pixel left edge of Start/Search/TaskView/app icon cluster.
    pub taskbar_icons_left: Option<i32>,
    /// Exact UIA physical pixel right edge of Start/Search/TaskView/app icon cluster.
    pub taskbar_icons_right: Option<i32>,
    pub start_right: Option<i32>,
    /// `true` on Windows 11 (`os_build >= 22000`) where System Tray is rendered via XAML.
    pub is_win11_xaml: bool,
    /// `true` = centered (Win11 default), `false` = left-aligned (Win10 / Win11 Left).
    pub taskbar_align_center: bool,
    /// `true` = Win11 Widgets button shown on far left.
    pub widgets_button_shown: bool,
    /// `true` when taskbar auto-hide (`ABS_AUTOHIDE`) is enabled.
    pub auto_hide_enabled: bool,
    /// Taskbar edge (`0` = left, `1` = top, `2` = right, `3` = bottom).
    pub edge: u32,
    /// Monitor DPI (96 = 100%, 120 = 125%, 144 = 150%, 192 = 200%).
    pub dpi: u32,
}

impl TaskbarGeometryEnv {
    #[inline]
    pub fn dpi_px(&self, logical_px: i32) -> i32 {
        ((logical_px as f32) * (self.dpi.max(96) as f32 / 96.0)).round() as i32
    }

    /// Returns `true` when auto-hide taskbar is enabled and currently slid off-screen
    /// (visible overlap with the primary monitor is `<= 4 px`).
    pub fn is_autohide_slid_offscreen(&self) -> bool {
        if !self.auto_hide_enabled {
            return false;
        }
        let tx0 = self.tray_rect.x;
        let ty0 = self.tray_rect.y;
        let tx1 = tx0.saturating_add(self.tray_rect.width as i32);
        let ty1 = ty0.saturating_add(self.tray_rect.height as i32);

        let mx0 = self.monitor_rect.x;
        let my0 = self.monitor_rect.y;
        let mx1 = mx0.saturating_add(self.monitor_rect.width as i32);
        let my1 = my0.saturating_add(self.monitor_rect.height as i32);

        let overlap_w = (tx1.min(mx1) - tx0.max(mx0)).max(0);
        let overlap_h = (ty1.min(my1) - ty0.max(my0)).max(0);
        overlap_w <= 4 || overlap_h <= 4
    }
}

/// Computed widget placement in virtual desktop physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetPlacement {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Formatted 2-line Fluent telemetry pill segments rendered via Direct2D + DirectWrite.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetRenderModel {
    pub style: TaskbarWidgetStyle,
    pub cpu_value: Option<String>,
    pub cpu_ratio: f32,
    pub ram_value: Option<String>,
    pub ram_ratio: f32,
    pub net_down: Option<String>,
    pub net_up: Option<String>,
    pub gpu_value: Option<String>,
    pub gpu_idle: bool,
    pub battery_value: Option<String>,
    pub show_controls: bool,
    pub is_paused: bool,
    pub is_muted: bool,
    pub compact: bool,
    pub opacity: u8,
}

/// Pure telemetry formatter producing sleek Windows 11 2-line Fluent readouts.
///
/// Formats GPU cleanly as `"198M · 30f"` when active and `"IDLE"` when `vram == 0 && fps < 0.5`
/// (eliminating ugly `"0M 0fps"` noise!).
pub fn build_widget_render_model(
    settings: &TaskbarWidgetSettings,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
) -> WidgetRenderModel {
    let compact = settings.compact;

    let cpu_value = settings.show_cpu.then(|| {
        let pct = metrics.cpu_percent.clamp(0.0, 100.0).round() as u32;
        format!("{pct}%")
    });

    let ram_value = settings.show_ram.then(|| {
        let pct = metrics.ram_percent.min(100);
        format!("{pct}%")
    });

    let (net_down, net_up) = if settings.show_network {
        (
            Some(format!("↓{}", format_bytes_rate(metrics.net_down_bps))),
            Some(format!("↑{}", format_bytes_rate(metrics.net_up_bps))),
        )
    } else {
        (None, None)
    };

    let max_fps = telemetry
        .monitors
        .iter()
        .map(|m| m.fps)
        .fold(0.0f32, f32::max);
    let vram_mb = telemetry.vram_bytes / (1024 * 1024);
    let gpu_idle = vram_mb == 0 && max_fps < 0.5;
    let gpu_value = settings.show_vram_fps.then(|| {
        if gpu_idle {
            "IDLE".to_string()
        } else {
            format!("{vram_mb}M · {:.0}f", max_fps.round())
        }
    });

    let battery_value = if settings.show_battery {
        metrics.battery_percent.map(|pct| {
            let suffix = if metrics.on_ac_power { "+" } else { "" };
            format!("{pct}%{suffix}")
        })
    } else {
        None
    };

    WidgetRenderModel {
        style: settings.style,
        cpu_value,
        cpu_ratio: (metrics.cpu_percent / 100.0).clamp(0.0, 1.0),
        ram_value,
        ram_ratio: (f32::from(metrics.ram_percent) / 100.0).clamp(0.0, 1.0),
        net_down,
        net_up,
        gpu_value,
        gpu_idle,
        battery_value,
        show_controls: settings.show_controls,
        is_paused: telemetry.global_paused,
        is_muted: telemetry.global_muted,
        compact,
        opacity: settings.opacity,
    }
}

/// Pure auto-hide predicate determining whether the widget should be visible or hidden (and why).
pub fn evaluate_widget_visibility(
    settings: &TaskbarWidgetSettings,
    env: Option<&TaskbarGeometryEnv>,
    fullscreen_on_primary: bool,
    quns: UserNotificationState,
    power: &PowerSnapshot,
) -> (bool, Option<&'static str>) {
    if !settings.enabled {
        return (false, Some("disabled"));
    }
    if power.is_sleep_or_locked() {
        return (false, Some("session_locked"));
    }
    if settings.hide_in_fullscreen && (fullscreen_on_primary || quns.is_fullscreen_or_busy()) {
        return (false, Some("fullscreen_app"));
    }
    let Some(env) = env else {
        return (false, Some("taskbar_unavailable"));
    };
    if env.tray_rect.width < 100 || env.tray_rect.height < 16 {
        return (false, Some("taskbar_unavailable"));
    }
    if env.is_autohide_slid_offscreen() {
        return (false, Some("taskbar_autohidden"));
    }
    (true, None)
}

/// Computes `(left_safe_edge, right_safe_edge)` in physical pixels, guaranteeing the System Tray
/// is NEVER overlapped even when legacy `TrayNotifyWnd` reports a collapsed Win11 stub rect.
pub fn compute_safe_taskbar_bounds(env: &TaskbarGeometryEnv) -> (i32, i32) {
    let tray_x = env.tray_rect.x;
    let tray_w = env.tray_rect.width as i32;
    let tray_right = tray_x + tray_w;
    let mid_x = tray_x + tray_w / 2;

    let min_legacy_tray_w = env.dpi_px(if env.is_win11_xaml { 200 } else { 48 });
    let fallback_tray_w = env.dpi_px(if env.is_win11_xaml { 320 } else { 180 });

    let safe_tray_left = env
        .system_tray_left
        .filter(|&l| l > mid_x && l < tray_right)
        .or_else(|| {
            env.tray_notify_left.filter(|&l| {
                let w = tray_right - l;
                w >= min_legacy_tray_w && l > mid_x
            })
        })
        .unwrap_or_else(|| tray_right - fallback_tray_w);

    let right_safe_edge = (safe_tray_left - env.dpi_px(10)).max(tray_x + 4);

    let left_safe_edge = env
        .widgets_right
        .filter(|&r| r > tray_x && r < mid_x)
        .map(|r| r + env.dpi_px(8))
        .unwrap_or_else(|| {
            tray_x
                + if env.widgets_button_shown {
                    env.dpi_px(164)
                } else {
                    env.dpi_px(10)
                }
        });

    (left_safe_edge, right_safe_edge)
}

/// Resolves the effective horizontal anchor (`Left` or `Right`) for `Auto` mode.
///
/// On centered Windows 11 taskbars, defaults cleanly to the **far-left empty zone** (respecting
/// `WidgetsButton` only when actually present) and only switches to `Right` if the left zone is
/// narrower than `desired_w` AND the right zone has strictly more room.
pub fn resolve_effective_anchor(
    env: &TaskbarGeometryEnv,
    settings: &TaskbarWidgetSettings,
    desired_w: i32,
) -> TaskbarWidgetAnchor {
    match settings.anchor {
        TaskbarWidgetAnchor::Auto => {
            if !env.taskbar_align_center {
                return TaskbarWidgetAnchor::Right;
            }
            let (left_safe, right_safe) = compute_safe_taskbar_bounds(env);
            let tray_mid = env.tray_rect.x + (env.tray_rect.width as i32) / 2;
            let left_empty = env.taskbar_icons_left.unwrap_or(tray_mid) - left_safe;
            let right_empty = right_safe - env.taskbar_icons_right.unwrap_or(tray_mid);
            if left_empty >= desired_w || left_empty >= right_empty {
                TaskbarWidgetAnchor::Left
            } else {
                TaskbarWidgetAnchor::Right
            }
        }
        explicit => explicit,
    }
}

/// Returns the available physical pixel width in the chosen taskbar empty zone.
pub fn available_zone_width(env: &TaskbarGeometryEnv, anchor: TaskbarWidgetAnchor) -> i32 {
    let (left_safe, right_safe) = compute_safe_taskbar_bounds(env);
    let gap = env.dpi_px(8);
    match anchor {
        TaskbarWidgetAnchor::Left | TaskbarWidgetAnchor::Auto => {
            let right_bound = env
                .taskbar_icons_left
                .map(|l| (l - gap).min(right_safe))
                .unwrap_or(right_safe);
            (right_bound - left_safe).max(env.dpi_px(120))
        }
        TaskbarWidgetAnchor::Right => {
            let left_bound = env
                .taskbar_icons_right
                .map(|r| (r + gap).max(left_safe))
                .unwrap_or(left_safe);
            (right_safe - left_bound).max(env.dpi_px(120))
        }
    }
}

/// Pure DPI-aware collision-free empty-zone placement calculator with hard System Tray clamping.
pub fn compute_widget_placement(
    env: &TaskbarGeometryEnv,
    settings: &TaskbarWidgetSettings,
    widget_w: i32,
    widget_h: i32,
) -> WidgetPlacement {
    let tray_x = env.tray_rect.x;
    let tray_y = env.tray_rect.y;
    let tray_w = env.tray_rect.width as i32;
    let tray_h = env.tray_rect.height as i32;

    let (left_safe_edge, right_safe_edge) = compute_safe_taskbar_bounds(env);

    let max_usable_w = (right_safe_edge - (tray_x + 4)).max(40);
    let clamped_w = widget_w.min((tray_w - 8).max(40)).min(max_usable_w);
    let clamped_h = widget_h.min((tray_h - 4).max(20));

    let effective_anchor = resolve_effective_anchor(env, settings, clamped_w);
    let offset_px = env.dpi_px(settings.offset_x_px.clamp(-600, 600));

    let raw_x = match effective_anchor {
        TaskbarWidgetAnchor::Right => right_safe_edge - clamped_w + offset_px,
        TaskbarWidgetAnchor::Left | TaskbarWidgetAnchor::Auto => left_safe_edge + offset_px,
    };

    // Hard anti-overlap clamp: `x + clamped_w <= right_safe_edge` ALWAYS holds (NEVER overlaps System Tray!).
    let min_x = tray_x + 4;
    let max_x = (right_safe_edge - clamped_w).max(min_x);
    let x = raw_x.clamp(min_x, max_x);
    let y = tray_y + ((tray_h - clamped_h) / 2).max(0);

    WidgetPlacement {
        x,
        y,
        width: clamped_w,
        height: clamped_h,
    }
}

/// Fallback logical DIP metric/zone estimator (used by pure unit tests).
#[cfg(test)]
pub fn compute_widget_metrics_and_zones(
    model: &WidgetRenderModel,
    dpi: u32,
) -> (i32, i32, Vec<HitZone>) {
    let scale = dpi.max(96) as f32 / 96.0;
    let px = |dip: f32| -> i32 { (dip * scale).round() as i32 };

    let height_dip: f32 = if model.compact { 30.0 } else { 34.0 };
    let pad_x: f32 = if model.compact { 9.0 } else { 12.0 };
    let group_gap: f32 = if model.compact { 8.0 } else { 11.0 };
    let mut cursor: f32 = pad_x;
    let mut zones = Vec::with_capacity(5);

    // Far-left Sora Aura Diamond badge -> OpenUi.
    let badge_w: f32 = 16.0;
    zones.push(HitZone {
        x: px((cursor - 4.0).max(0.0)),
        y: px(2.0),
        w: px(badge_w + 8.0),
        h: px(height_dip - 4.0),
        action: WidgetAction::OpenUi,
    });
    cursor += badge_w + 9.0;

    let metrics_start = cursor;
    let est_w = |s: &str, char_dip: f32, min_dip: f32| -> f32 {
        ((s.chars().count() as f32) * char_dip).max(min_dip)
    };
    let val_char = if model.compact { 6.2 } else { 6.8 };

    let mut add_col = |w_dip: f32, first: &mut bool| {
        if !*first {
            cursor += group_gap;
        }
        *first = false;
        cursor += w_dip;
    };
    let mut first = true;

    if let Some(cpu) = &model.cpu_value {
        add_col(est_w(cpu, val_char, if model.compact { 30.0 } else { 34.0 }), &mut first);
    }
    if let Some(ram) = &model.ram_value {
        add_col(est_w(ram, val_char, if model.compact { 30.0 } else { 34.0 }), &mut first);
    }
    if let (Some(dn), Some(up)) = (&model.net_down, &model.net_up) {
        let w = est_w(dn, 5.6, 40.0).max(est_w(up, 5.6, 40.0));
        add_col(w, &mut first);
    }
    if let Some(gpu) = &model.gpu_value {
        add_col(est_w(gpu, val_char, if model.compact { 38.0 } else { 44.0 }), &mut first);
    }
    if let Some(bat) = &model.battery_value {
        add_col(est_w(bat, val_char, 34.0), &mut first);
    }

    if cursor > metrics_start {
        zones.push(HitZone {
            x: px(metrics_start),
            y: px(2.0),
            w: px(cursor - metrics_start),
            h: px(height_dip - 4.0),
            action: WidgetAction::OpenUi,
        });
    }

    if model.show_controls {
        cursor += if model.compact { 8.0 } else { 11.0 }; // hairline divider + breathing room
        let btn_w: f32 = if model.compact { 20.0 } else { 24.0 };
        let btn_h: f32 = if model.compact { 22.0 } else { 24.0 };
        let btn_y: f32 = (height_dip - btn_h) * 0.5;
        let btn_gap: f32 = 3.0;

        for action in [
            WidgetAction::TogglePause,
            WidgetAction::ToggleMute,
            WidgetAction::NextWallpaper,
        ] {
            zones.push(HitZone {
                x: px(cursor),
                y: px(btn_y),
                w: px(btn_w),
                h: px(btn_h),
                action,
            });
            cursor += btn_w + btn_gap;
        }
        cursor = cursor - btn_gap + pad_x;
    } else {
        cursor += pad_x;
    }

    let width = px(cursor.max(96.0));
    let height = px(height_dip);
    (width, height, zones)
}

/// Pure hit-test resolver returning the clicked [`WidgetAction`] if `(px, py)` falls in a zone.
pub fn hit_test_zones(zones: &[HitZone], px: i32, py: i32) -> Option<WidgetAction> {
    zones.iter().find(|z| z.contains(px, py)).map(|z| z.action)
}

// ============================================================================
// Thread-Local STA Window State for `RweTaskbarWidgetOverlay`
// ============================================================================

#[derive(Default)]
struct WidgetWndShared {
    zones: Vec<HitZone>,
    hovered_idx: Option<usize>,
    mouse_inside: bool,
    tracking_leave: bool,
    hover_dirty: bool,
    pending_actions: VecDeque<WidgetAction>,
}

thread_local! {
    static WIDGET_SHARED: RefCell<WidgetWndShared> = RefCell::new(WidgetWndShared::default());
}

static WIDGET_CLASS_REG: OnceLock<Result<(), u32>> = OnceLock::new();

fn ensure_widget_window_class() -> Result<(), String> {
    let res = *WIDGET_CLASS_REG.get_or_init(|| unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(taskbar_widget_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: w!("SoraAuraTaskbarWidget"),
            ..Default::default()
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = windows::Win32::Foundation::GetLastError().0;
            if err == 1410 { Ok(()) } else { Err(err) }
        } else {
            Ok(())
        }
    });
    res.map_err(|code| format!("RegisterClassExW(SoraAuraTaskbarWidget) failed (code {code})"))
}

unsafe extern "system" fn taskbar_widget_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let need_track = WIDGET_SHARED.with(|cell| {
                let Ok(mut st) = cell.try_borrow_mut() else {
                    return false;
                };
                let new_hovered = st.zones.iter().position(|z| z.contains(x, y));
                if !st.mouse_inside || st.hovered_idx != new_hovered {
                    st.mouse_inside = true;
                    st.hovered_idx = new_hovered;
                    st.hover_dirty = true;
                }
                if !st.tracking_leave {
                    st.tracking_leave = true;
                    true
                } else {
                    false
                }
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            WIDGET_SHARED.with(|cell| {
                let Ok(mut st) = cell.try_borrow_mut() else {
                    return;
                };
                st.mouse_inside = false;
                st.tracking_leave = false;
                st.hovered_idx = None;
                st.hover_dirty = true;
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            WIDGET_SHARED.with(|cell| {
                let Ok(mut st) = cell.try_borrow_mut() else {
                    return;
                };
                if let Some(action) = hit_test_zones(&st.zones, x, y) {
                    st.pending_actions.push_back(action);
                }
            });
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ============================================================================
// Reusable 32-bit Top-Down Premultiplied DIB Surface (Zero Scratch DIB!)
// ============================================================================

struct DibSurface {
    dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    width: i32,
    height: i32,
}

impl DibSurface {
    fn create(width: i32, height: i32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down 32-bit BGRA DIB for Direct2D BindDC + UpdateLayeredWindow
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_ptr: *mut c_void = core::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0).map_err(
                    |e| {
                        let _ = DeleteDC(dc);
                        format!("CreateDIBSection failed: {e}")
                    },
                )?;
            if bitmap.0.is_null() || bits_ptr.is_null() {
                let _ = DeleteDC(dc);
                return Err("CreateDIBSection returned null buffer".into());
            }
            let old_obj = SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(Self {
                dc,
                bitmap,
                old_obj,
                width: w,
                height: h,
            })
        }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.0.is_null() {
                let _ = SelectObject(self.dc, self.old_obj);
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

// ============================================================================
// Cached `IUIAutomation` Win11 XAML Taskbar Zone Probe
// ============================================================================

#[derive(Debug, Default, Clone, Copy)]
struct UiaTaskbarZones {
    probed: bool,
    system_tray_left: Option<i32>,
    widgets_right: Option<i32>,
    taskbar_icons_left: Option<i32>,
    taskbar_icons_right: Option<i32>,
}

#[derive(Default)]
struct CachedUiaProbe {
    uia: Option<IUIAutomation>,
    init_attempted: bool,
    last_tray_rect: Option<PhysicalRect>,
    last_probed_at: Option<Instant>,
    cached: UiaTaskbarZones,
}

impl CachedUiaProbe {
    fn probe(&mut self, tray_hwnd: HWND, tray_rect: PhysicalRect) -> UiaTaskbarZones {
        let rect_same = self.last_tray_rect == Some(tray_rect);
        let fresh = self
            .last_probed_at
            .is_some_and(|t| t.elapsed() < UIA_PROBE_REFRESH_INTERVAL);
        if rect_same && fresh {
            return self.cached;
        }

        if !self.init_attempted {
            self.init_attempted = true;
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                match CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                    Ok(uia) => self.uia = Some(uia),
                    Err(err) => {
                        debug!(error = %err, "IUIAutomation unavailable; using safe Win11 fallback bounds");
                    }
                }
            }
        }

        let Some(uia) = self.uia.as_ref() else {
            return UiaTaskbarZones::default();
        };

        let zones = scan_taskbar_zones_uia(uia, tray_hwnd, tray_rect);
        self.last_tray_rect = Some(tray_rect);
        self.last_probed_at = Some(Instant::now());
        self.cached = zones;
        zones
    }
}

fn scan_taskbar_zones_uia(
    uia: &IUIAutomation,
    tray_hwnd: HWND,
    tray_rect: PhysicalRect,
) -> UiaTaskbarZones {
    let Ok(root) = (unsafe { uia.ElementFromHandle(tray_hwnd) }) else {
        return UiaTaskbarZones::default();
    };
    let Ok(true_cond) = (unsafe { uia.CreateTrueCondition() }) else {
        return UiaTaskbarZones::default();
    };
    let Ok(arr) = (unsafe { root.FindAll(TreeScope_Descendants, &true_cond) }) else {
        return UiaTaskbarZones::default();
    };
    let Ok(count) = (unsafe { arr.Length() }) else {
        return UiaTaskbarZones::default();
    };

    let tray_x = tray_rect.x;
    let tray_w = tray_rect.width as i32;
    let tray_right = tray_x + tray_w;
    let mid_x = tray_x + tray_w / 2;
    let left_third = tray_x + tray_w / 3;

    let mut out = UiaTaskbarZones {
        probed: true,
        ..Default::default()
    };

    let limit = count.min(MAX_UIA_SCAN_ELEMENTS);
    for idx in 0..limit {
        let Ok(elem) = (unsafe { arr.GetElement(idx) }) else {
            continue;
        };
        let Ok(rc) = (unsafe { elem.CurrentBoundingRectangle() }) else {
            continue;
        };
        if rc.right <= rc.left || rc.bottom <= rc.top {
            continue;
        }
        if rc.right <= tray_x || rc.left >= tray_right {
            continue;
        }

        let cls = unsafe { elem.CurrentClassName() }
            .map(|b| String::from_utf16_lossy(&b))
            .unwrap_or_default();
        let aid = unsafe { elem.CurrentAutomationId() }
            .map(|b| String::from_utf16_lossy(&b))
            .unwrap_or_default();

        // 1. System Tray elements in the right half of the taskbar.
        if rc.left >= mid_x
            && (cls.starts_with("SystemTray.")
                || aid.starts_with("SystemTray.")
                || matches!(
                    aid.as_str(),
                    "SystemTrayIcon"
                        | "NotifyItemIcon"
                        | "NotificationChevron"
                        | "ShowHiddenIconsButton"
                        | "ClockButton"
                        | "OmniButton"
                ))
        {
            out.system_tray_left = Some(
                out.system_tray_left
                    .map_or(rc.left, |cur| cur.min(rc.left)),
            );
            continue;
        }

        // 2. Win11 Widgets button on far left (only if actually visible & present!).
        if aid == "WidgetsButton" && rc.left < left_third {
            out.widgets_right = Some(out.widgets_right.map_or(rc.right, |cur| cur.max(rc.right)));
            continue;
        }

        // 3. Start / Search / TaskView / pinned & running app buttons.
        if matches!(
            aid.as_str(),
            "StartButton" | "SearchButton" | "TaskViewButton"
        ) || aid.starts_with("Appid:")
        {
            out.taskbar_icons_left = Some(
                out.taskbar_icons_left
                    .map_or(rc.left, |cur| cur.min(rc.left)),
            );
            out.taskbar_icons_right = Some(
                out.taskbar_icons_right
                    .map_or(rc.right, |cur| cur.max(rc.right)),
            );
        }
    }

    out
}

// ============================================================================
// Native Direct2D + DirectWrite Fluent Renderer (`Segoe UI Variable Text`)
// ============================================================================

#[inline]
fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn metric_threshold_color_f(ratio: f32) -> D2D1_COLOR_F {
    if ratio > 0.90 {
        rgba_f(248, 113, 113, 1.0) // #F87171 Soft Coral (>90%)
    } else if ratio > 0.75 {
        rgba_f(245, 185, 76, 1.0) // #F5B94C Soft Amber (>75%)
    } else {
        rgba_f(147, 186, 252, 1.0) // #93BAFC Calm Soft Sapphire
    }
}

struct MeasuredColumn {
    x_dip: f32,
    width_dip: f32,
    kind: MeasuredColumnKind,
}

enum MeasuredColumnKind {
    MetricWithBar {
        label: IDWriteTextLayout,
        value: IDWriteTextLayout,
        ratio: f32,
        value_color: D2D1_COLOR_F,
    },
    NetStacked {
        down: IDWriteTextLayout,
        up: IDWriteTextLayout,
    },
    MetricPlain {
        label: IDWriteTextLayout,
        value: IDWriteTextLayout,
        value_color: D2D1_COLOR_F,
    },
}

struct MeasuredWidgetFrame {
    width_dip: f32,
    height_dip: f32,
    badge_cx: f32,
    columns: Vec<MeasuredColumn>,
    dividers_x: Vec<f32>,
    control_rects_dip: Vec<(D2D_RECT_F, WidgetAction, usize)>,
    zones_phys: Vec<HitZone>,
}

struct D2dWidgetRenderer {
    d2d_factory: ID2D1Factory,
    dc_rt: ID2D1DCRenderTarget,
    dwrite: IDWriteFactory,
    tabular_typo: IDWriteTypography,
    fmt_label: IDWriteTextFormat,
    fmt_value: IDWriteTextFormat,
    fmt_value_compact: IDWriteTextFormat,
    fmt_net: IDWriteTextFormat,
}

impl D2dWidgetRenderer {
    fn create() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let dc_rt = d2d_factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let tabular_typo = dwrite
                .CreateTypography()
                .map_err(|e| format!("CreateTypography failed: {e}"))?;
            tabular_typo
                .AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })
                .map_err(|e| format!("AddFontFeature(tnum) failed: {e}"))?;

            let font_family = if system_has_font(&dwrite, w!("Segoe UI Variable Text")) {
                w!("Segoe UI Variable Text")
            } else {
                w!("Segoe UI")
            };

            let fmt_label = create_text_format(
                &dwrite,
                font_family,
                DWRITE_FONT_WEIGHT_MEDIUM,
                9.0,
            )?;
            let fmt_value = create_text_format(
                &dwrite,
                font_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                11.0,
            )?;
            let fmt_value_compact = create_text_format(
                &dwrite,
                font_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                10.0,
            )?;
            let fmt_net = create_text_format(
                &dwrite,
                font_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                9.5,
            )?;

            Ok(Self {
                d2d_factory,
                dc_rt,
                dwrite,
                tabular_typo,
                fmt_label,
                fmt_value,
                fmt_value_compact,
                fmt_net,
            })
        }
    }

    fn measure_text(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        height_dip: f32,
    ) -> Result<(IDWriteTextLayout, f32), String> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&utf16, fmt, 1000.0, height_dip)
                .map_err(|e| format!("CreateTextLayout failed: {e}"))?;
            let _ = layout.SetTypography(
                &self.tabular_typo,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: utf16.len() as u32,
                },
            );
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout
                .GetMetrics(&mut metrics)
                .map_err(|e| format!("GetMetrics failed: {e}"))?;
            Ok((layout, metrics.widthIncludingTrailingWhitespace.ceil()))
        }
    }

    fn measure_frame(
        &self,
        model: &WidgetRenderModel,
        dpi: u32,
    ) -> Result<MeasuredWidgetFrame, String> {
        let scale = dpi.max(96) as f32 / 96.0;
        let to_px = |dip: f32| -> i32 { (dip * scale).round() as i32 };

        let height_dip: f32 = if model.compact { 30.0 } else { 34.0 };
        let pad_x: f32 = if model.compact { 9.0 } else { 12.0 };
        let inner_gap: f32 = if model.compact { 8.0 } else { 11.0 };
        let group_gap: f32 = if model.compact { 12.0 } else { 16.0 };
        let val_fmt = if model.compact {
            &self.fmt_value_compact
        } else {
            &self.fmt_value
        };

        let mut cursor = pad_x;
        let mut zones_phys = Vec::with_capacity(5);
        let mut columns = Vec::with_capacity(5);
        let mut dividers_x = Vec::with_capacity(4);

        // 1. Far-left Sora Aura Diamond brand mark -> OpenUi.
        let badge_w: f32 = 14.0;
        let badge_cx = cursor + badge_w * 0.5;
        zones_phys.push(HitZone {
            x: to_px((cursor - 4.0).max(0.0)),
            y: to_px(2.0),
            w: to_px(badge_w + 8.0),
            h: to_px(height_dip - 4.0),
            action: WidgetAction::OpenUi,
        });
        cursor += badge_w + if model.compact { 8.0 } else { 10.0 };

        let metrics_start = cursor;
        let mut has_prev_metric = false;
        let mut has_cpu_or_ram = false;

        // 2. CPU column (label + value + 2dp gradient micro-bar).
        if let Some(cpu_val) = &model.cpu_value {
            let (lbl, lbl_w) = self.measure_text(&self.fmt_label, "CPU", 11.0)?;
            let (val, val_w) = self.measure_text(val_fmt, cpu_val, 14.0)?;
            let col_w = lbl_w.max(val_w).max(if model.compact { 28.0 } else { 32.0 });
            columns.push(MeasuredColumn {
                x_dip: cursor,
                width_dip: col_w,
                kind: MeasuredColumnKind::MetricWithBar {
                    label: lbl,
                    value: val,
                    ratio: model.cpu_ratio,
                    value_color: metric_threshold_color_f(model.cpu_ratio),
                },
            });
            cursor += col_w;
            has_prev_metric = true;
            has_cpu_or_ram = true;
        }

        // 3. RAM column (label + value + 2dp gradient micro-bar).
        if let Some(ram_val) = &model.ram_value {
            if has_prev_metric {
                cursor += inner_gap;
            }
            let (lbl, lbl_w) = self.measure_text(&self.fmt_label, "RAM", 11.0)?;
            let (val, val_w) = self.measure_text(val_fmt, ram_val, 14.0)?;
            let col_w = lbl_w.max(val_w).max(if model.compact { 28.0 } else { 32.0 });
            columns.push(MeasuredColumn {
                x_dip: cursor,
                width_dip: col_w,
                kind: MeasuredColumnKind::MetricWithBar {
                    label: lbl,
                    value: val,
                    ratio: model.ram_ratio,
                    value_color: metric_threshold_color_f(model.ram_ratio),
                },
            });
            cursor += col_w;
            has_prev_metric = true;
            has_cpu_or_ram = true;
        }

        // 4. Network column (clean 2-line stacked ↓down / ↑up).
        if let (Some(dn), Some(up)) = (&model.net_down, &model.net_up) {
            if has_prev_metric {
                if has_cpu_or_ram {
                    dividers_x.push(cursor + group_gap * 0.5);
                    cursor += group_gap;
                } else {
                    cursor += inner_gap;
                }
            }
            let (dn_l, dn_w) = self.measure_text(&self.fmt_net, dn, 13.0)?;
            let (up_l, up_w) = self.measure_text(&self.fmt_net, up, 13.0)?;
            let col_w = dn_w.max(up_w).max(if model.compact { 38.0 } else { 44.0 });
            columns.push(MeasuredColumn {
                x_dip: cursor,
                width_dip: col_w,
                kind: MeasuredColumnKind::NetStacked {
                    down: dn_l,
                    up: up_l,
                },
            });
            cursor += col_w;
            has_prev_metric = true;
        }

        // 5. GPU column (`198M · 30f` or `IDLE`).
        if let Some(gpu_val) = &model.gpu_value {
            if has_prev_metric {
                dividers_x.push(cursor + group_gap * 0.5);
                cursor += group_gap;
            }
            let (lbl, lbl_w) = self.measure_text(&self.fmt_label, "GPU", 11.0)?;
            let (val, val_w) = self.measure_text(val_fmt, gpu_val, 14.0)?;
            let col_w = lbl_w.max(val_w).max(if model.compact { 34.0 } else { 38.0 });
            let value_color = if model.gpu_idle {
                rgba_f(148, 163, 184, 0.90) // calm muted slate when IDLE
            } else {
                rgba_f(241, 245, 255, 1.0) // #F1F5FF crisp white
            };
            columns.push(MeasuredColumn {
                x_dip: cursor,
                width_dip: col_w,
                kind: MeasuredColumnKind::MetricPlain {
                    label: lbl,
                    value: val,
                    value_color,
                },
            });
            cursor += col_w;
            has_prev_metric = true;
        }

        // 6. Battery column (optional).
        if let Some(bat_val) = &model.battery_value {
            if has_prev_metric {
                cursor += inner_gap;
            }
            let (lbl, lbl_w) = self.measure_text(&self.fmt_label, "BAT", 11.0)?;
            let (val, val_w) = self.measure_text(val_fmt, bat_val, 14.0)?;
            let col_w = lbl_w.max(val_w).max(30.0);
            columns.push(MeasuredColumn {
                x_dip: cursor,
                width_dip: col_w,
                kind: MeasuredColumnKind::MetricPlain {
                    label: lbl,
                    value: val,
                    value_color: rgba_f(74, 222, 128, 1.0), // #4ADE80
                },
            });
            cursor += col_w;
            has_prev_metric = true;
        }

        if cursor > metrics_start {
            zones_phys.push(HitZone {
                x: to_px(metrics_start),
                y: to_px(2.0),
                w: to_px(cursor - metrics_start),
                h: to_px(height_dip - 4.0),
                action: WidgetAction::OpenUi,
            });
        }

        // 7. Quick-control vector buttons (`Play/Pause`, `Volume/Mute`, `Next`).
        let mut control_rects_dip = Vec::with_capacity(3);
        if model.show_controls {
            if has_prev_metric {
                dividers_x.push(cursor + group_gap * 0.5);
                cursor += group_gap;
            }
            let btn_w: f32 = if model.compact { 20.0 } else { 24.0 };
            let btn_h: f32 = if model.compact { 22.0 } else { 24.0 };
            let btn_y: f32 = (height_dip - btn_h) * 0.5;
            let btn_gap: f32 = 3.0;

            for action in [
                WidgetAction::TogglePause,
                WidgetAction::ToggleMute,
                WidgetAction::NextWallpaper,
            ] {
                let zone_idx = zones_phys.len();
                let rect_dip = D2D_RECT_F {
                    left: cursor,
                    top: btn_y,
                    right: cursor + btn_w,
                    bottom: btn_y + btn_h,
                };
                zones_phys.push(HitZone {
                    x: to_px(cursor),
                    y: to_px(btn_y),
                    w: to_px(btn_w),
                    h: to_px(btn_h),
                    action,
                });
                control_rects_dip.push((rect_dip, action, zone_idx));
                cursor += btn_w + btn_gap;
            }
            cursor = cursor - btn_gap + pad_x;
        } else {
            cursor += pad_x;
        }

        Ok(MeasuredWidgetFrame {
            width_dip: cursor.max(96.0),
            height_dip,
            badge_cx,
            columns,
            dividers_x,
            control_rects_dip,
            zones_phys,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        dib: &DibSurface,
        frame: &MeasuredWidgetFrame,
        model: &WidgetRenderModel,
        mouse_inside: bool,
        hovered_idx: Option<usize>,
        dpi: u32,
    ) -> Result<(), String> {
        let subrect = RECT {
            left: 0,
            top: 0,
            right: dib.width,
            bottom: dib.height,
        };
        let dpi_f = dpi.max(96) as f32;
        let w_dip = dib.width as f32 * 96.0 / dpi_f;
        let h_dip = dib.height as f32 * 96.0 / dpi_f;

        unsafe {
            self.dc_rt
                .BindDC(dib.dc, &subrect)
                .map_err(|e| format!("BindDC failed: {e}"))?;
            self.dc_rt.SetDpi(dpi_f, dpi_f);
            self.dc_rt.BeginDraw();
            self.dc_rt.SetTransform(&Matrix3x2::identity());
            self.dc_rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            // CRITICAL: ALWAYS use grayscale AA on premultiplied alpha layered render targets!
            self.dc_rt
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.dc_rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let is_minimal = model.style == TaskbarWidgetStyle::MinimalFloating;
            let shadow_brush = self
                .dc_rt
                .CreateSolidColorBrush(&rgba_f(0, 0, 0, 0.68), None)
                .ok();

            // 1. Background capsule (GlassPill only; MinimalFloating draws zero box/border!).
            if !is_minimal {
                let bg_alpha = (f32::from(model.opacity) / 255.0).clamp(0.15, 0.96);
                let radius = (h_dip * 0.30).min(10.0);
                let outer_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 0.5,
                        top: 0.5,
                        right: w_dip - 0.5,
                        bottom: h_dip - 0.5,
                    },
                    radiusX: radius,
                    radiusY: radius,
                };

                if let Ok(bg_grad) = self.create_vertical_gradient(
                    0.0,
                    h_dip,
                    rgba_f(20, 22, 27, bg_alpha),
                    rgba_f(25, 28, 34, (bg_alpha * 0.96).min(1.0)),
                ) {
                    self.dc_rt.FillRoundedRectangle(&outer_rr, &bg_grad);
                }

                // Subtle inner top specular glass highlight
                let inner_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 1.5,
                        top: 1.5,
                        right: w_dip - 1.5,
                        bottom: h_dip - 1.5,
                    },
                    radiusX: (radius - 1.0).max(2.0),
                    radiusY: (radius - 1.0).max(2.0),
                };
                if let Ok(shimmer) = self.create_vertical_gradient(
                    1.0,
                    h_dip * 0.45,
                    rgba_f(255, 255, 255, 0.09),
                    rgba_f(255, 255, 255, 0.0),
                ) {
                    self.dc_rt
                        .DrawRoundedRectangle(&inner_rr, &shimmer, 1.0, None);
                }

                // Crisp 1px outer Fluent border (highlights Soft Sapphire on hover)
                let border_col = if mouse_inside {
                    rgba_f(91, 138, 240, 0.78) // #5B8AF0 Soft Sapphire hover
                } else {
                    rgba_f(255, 255, 255, 0.12)
                };
                if let Ok(border_brush) = self.dc_rt.CreateSolidColorBrush(&border_col, None) {
                    self.dc_rt
                        .DrawRoundedRectangle(&outer_rr, &border_brush, 1.0, None);
                }
            }

            // 2. Sora Aura Diamond brand mark (`#8CE7FF` -> `#296CFF` gradient + glow).
            let cy = h_dip * 0.5;
            self.draw_aura_diamond(frame.badge_cx, cy, 5.5, is_minimal, shadow_brush.as_ref());

            // 3. Vertical hairlines (`1px`, `rgba(255,255,255,0.08)`).
            let div_col = if is_minimal {
                rgba_f(255, 255, 255, 0.16)
            } else {
                rgba_f(255, 255, 255, 0.09)
            };
            if let Ok(div_brush) = self.dc_rt.CreateSolidColorBrush(&div_col, None) {
                for &dx in &frame.dividers_x {
                    let x_snap = dx.floor() + 0.5;
                    self.dc_rt.DrawLine(
                        Vector2::new(x_snap, 7.0),
                        Vector2::new(x_snap, h_dip - 7.0),
                        &div_brush,
                        1.0,
                        None,
                    );
                }
            }

            // 4. Crisp 2-line Fluent metric columns & smooth 2dp rounded micro-bars.
            let label_col = if is_minimal {
                rgba_f(203, 213, 225, 0.90)
            } else {
                rgba_f(155, 164, 184, 1.0) // #9BA4B8
            };
            let label_brush = self.dc_rt.CreateSolidColorBrush(&label_col, None).ok();
            let bar_track_col = if is_minimal {
                rgba_f(255, 255, 255, 0.18)
            } else {
                rgba_f(255, 255, 255, 0.10)
            };
            let bar_track_brush = self.dc_rt.CreateSolidColorBrush(&bar_track_col, None).ok();

            let label_y = if model.compact { 2.0 } else { 3.0 };
            let value_y = if model.compact { 12.0 } else { 13.0 };
            let bar_y = h_dip - 4.5;
            let bar_h = 2.0;

            for col in &frame.columns {
                match &col.kind {
                    MeasuredColumnKind::MetricWithBar {
                        label,
                        value,
                        ratio,
                        value_color,
                    } => {
                        if let Some(lb) = &label_brush {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, label_y),
                                label,
                                lb,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                        if let Ok(vb) = self.dc_rt.CreateSolidColorBrush(value_color, None) {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, value_y),
                                value,
                                &vb,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }

                        // Smooth 2dp rounded gradient micro-bar underneath CPU/RAM
                        let track_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: col.x_dip,
                                top: bar_y,
                                right: col.x_dip + col.width_dip,
                                bottom: bar_y + bar_h,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        };
                        if let Some(tb) = &bar_track_brush {
                            self.dc_rt.FillRoundedRectangle(&track_rr, tb);
                        }
                        let fill_w = (col.width_dip * ratio.clamp(0.0, 1.0)).max(2.0);
                        let fill_rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: col.x_dip,
                                top: bar_y,
                                right: col.x_dip + fill_w.min(col.width_dip),
                                bottom: bar_y + bar_h,
                            },
                            radiusX: 1.0,
                            radiusY: 1.0,
                        };
                        let start_col = rgba_f(41, 108, 255, 0.95);
                        if let Ok(bar_grad) = self.create_horizontal_gradient(
                            col.x_dip,
                            col.x_dip + col.width_dip,
                            start_col,
                            *value_color,
                        ) {
                            self.dc_rt.FillRoundedRectangle(&fill_rr, &bar_grad);
                        }
                    }
                    MeasuredColumnKind::NetStacked { down, up } => {
                        let dn_y = if model.compact { 2.5 } else { 4.0 };
                        let up_y = if model.compact { 14.5 } else { 17.0 };
                        if let Ok(dn_brush) = self
                            .dc_rt
                            .CreateSolidColorBrush(&rgba_f(123, 208, 255, 1.0), None)
                        {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, dn_y),
                                down,
                                &dn_brush,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                        if let Ok(up_brush) = self
                            .dc_rt
                            .CreateSolidColorBrush(&rgba_f(147, 168, 255, 0.96), None)
                        {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, up_y),
                                up,
                                &up_brush,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                    }
                    MeasuredColumnKind::MetricPlain {
                        label,
                        value,
                        value_color,
                    } => {
                        let plain_val_y = if model.compact { 13.0 } else { 14.5 };
                        if let Some(lb) = &label_brush {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, label_y),
                                label,
                                lb,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                        if let Ok(vb) = self.dc_rt.CreateSolidColorBrush(value_color, None) {
                            self.draw_text_with_optional_shadow(
                                Vector2::new(col.x_dip, plain_val_y),
                                value,
                                &vb,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                    }
                }
            }

            // 5. Anti-aliased Direct2D vector quick-control icons with rounded hover chips.
            for &(rect_dip, action, zone_idx) in &frame.control_rects_dip {
                let is_hov = hovered_idx == Some(zone_idx);
                if is_hov {
                    let chip_rr = D2D1_ROUNDED_RECT {
                        rect: rect_dip,
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    let chip_fill = if is_minimal {
                        rgba_f(10, 14, 23, 0.50)
                    } else {
                        rgba_f(45, 183, 242, 0.20)
                    };
                    if let Ok(cb) = self.dc_rt.CreateSolidColorBrush(&chip_fill, None) {
                        self.dc_rt.FillRoundedRectangle(&chip_rr, &cb);
                    }
                    if let Ok(sb) = self
                        .dc_rt
                        .CreateSolidColorBrush(&rgba_f(140, 231, 255, 0.35), None)
                    {
                        self.dc_rt.DrawRoundedRectangle(&chip_rr, &sb, 0.8, None);
                    }
                }

                let cx = (rect_dip.left + rect_dip.right) * 0.5;
                let cy_btn = (rect_dip.top + rect_dip.bottom) * 0.5;
                let icon_col = match action {
                    WidgetAction::TogglePause if model.is_paused => rgba_f(251, 191, 36, 1.0),
                    WidgetAction::ToggleMute if model.is_muted => rgba_f(255, 113, 108, 1.0),
                    _ if is_hov => rgba_f(140, 231, 255, 1.0),
                    _ => rgba_f(230, 236, 248, 0.95),
                };

                if let Ok(icon_brush) = self.dc_rt.CreateSolidColorBrush(&icon_col, None) {
                    match action {
                        WidgetAction::TogglePause => {
                            if model.is_paused {
                                self.draw_play_vector(
                                    cx,
                                    cy_btn,
                                    &icon_brush,
                                    is_minimal,
                                    shadow_brush.as_ref(),
                                );
                            } else {
                                self.draw_pause_vector(
                                    cx,
                                    cy_btn,
                                    &icon_brush,
                                    is_minimal,
                                    shadow_brush.as_ref(),
                                );
                            }
                        }
                        WidgetAction::ToggleMute => {
                            self.draw_volume_vector(
                                cx,
                                cy_btn,
                                model.is_muted,
                                &icon_brush,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                        WidgetAction::NextWallpaper => {
                            self.draw_next_vector(
                                cx,
                                cy_btn,
                                &icon_brush,
                                is_minimal,
                                shadow_brush.as_ref(),
                            );
                        }
                        WidgetAction::OpenUi => {}
                    }
                }
            }

            self.dc_rt
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw failed: {e}"))?;
        }

        Ok(())
    }

    unsafe fn draw_text_with_optional_shadow(
        &self,
        origin: Vector2,
        layout: &IDWriteTextLayout,
        brush: &ID2D1SolidColorBrush,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        if with_shadow && let Some(sb) = shadow_brush {
            unsafe {
                self.dc_rt.DrawTextLayout(
                    Vector2::new(origin.x, origin.y + 1.0),
                    layout,
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                self.dc_rt.DrawTextLayout(
                    Vector2::new(origin.x + 0.8, origin.y + 1.0),
                    layout,
                    sb,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
        unsafe {
            self.dc_rt
                .DrawTextLayout(origin, layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    unsafe fn create_vertical_gradient(
        &self,
        y0: f32,
        y1: f32,
        top: D2D1_COLOR_F,
        bottom: D2D1_COLOR_F,
    ) -> windows_core::Result<ID2D1LinearGradientBrush> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom,
            },
        ];
        unsafe {
            let collection = self.dc_rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(0.0, y0),
                endPoint: Vector2::new(0.0, y1),
            };
            self.dc_rt
                .CreateLinearGradientBrush(&props, None, &collection)
        }
    }

    unsafe fn create_horizontal_gradient(
        &self,
        x0: f32,
        x1: f32,
        left: D2D1_COLOR_F,
        right: D2D1_COLOR_F,
    ) -> windows_core::Result<ID2D1LinearGradientBrush> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: left,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: right,
            },
        ];
        unsafe {
            let collection = self.dc_rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(x0, 0.0),
                endPoint: Vector2::new(x1, 0.0),
            };
            self.dc_rt
                .CreateLinearGradientBrush(&props, None, &collection)
        }
    }

    unsafe fn create_polygon_geometry(
        &self,
        points: &[Vector2],
    ) -> windows_core::Result<ID2D1PathGeometry> {
        unsafe {
            let geom = self.d2d_factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            if let Some((&first, rest)) = points.split_first() {
                sink.BeginFigure(first, D2D1_FIGURE_BEGIN_FILLED);
                for &pt in rest {
                    sink.AddLine(pt);
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()?;
            Ok(geom)
        }
    }

    unsafe fn draw_aura_diamond(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        // Subtle cyan glow halo behind the Sora Aura diamond
        if let Ok(glow_brush) = unsafe {
            self.dc_rt
                .CreateSolidColorBrush(&rgba_f(45, 183, 242, 0.22), None)
        } {
            let halo = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r + 2.5,
                radiusY: r + 2.5,
            };
            unsafe {
                self.dc_rt.FillEllipse(&halo, &glow_brush);
            }
        }

        let diamond_pts = |ox: f32, oy: f32, rad: f32| {
            [
                Vector2::new(cx + ox, cy + oy - rad),
                Vector2::new(cx + ox + rad, cy + oy),
                Vector2::new(cx + ox, cy + oy + rad),
                Vector2::new(cx + ox - rad, cy + oy),
            ]
        };

        if with_shadow
            && let Some(sb) = shadow_brush
            && let Ok(shadow_geom) = unsafe { self.create_polygon_geometry(&diamond_pts(0.5, 1.0, r)) }
        {
            unsafe {
                self.dc_rt.FillGeometry(&shadow_geom, sb, None);
            }
        }

        if let Ok(geom) = unsafe { self.create_polygon_geometry(&diamond_pts(0.0, 0.0, r)) }
            && let Ok(grad) = unsafe {
                self.create_vertical_gradient(
                    cy - r,
                    cy + r,
                    rgba_f(140, 231, 255, 1.0), // #8CE7FF
                    rgba_f(41, 108, 255, 1.0),  // #296CFF
                )
            }
        {
            unsafe {
                self.dc_rt.FillGeometry(&geom, &grad, None);
            }
        }

        // Inner bright crystal core
        if let Ok(core_geom) = unsafe { self.create_polygon_geometry(&diamond_pts(0.0, 0.0, r * 0.42)) }
            && let Ok(core_brush) = unsafe {
                self.dc_rt
                    .CreateSolidColorBrush(&rgba_f(235, 248, 255, 0.92), None)
            }
        {
            unsafe {
                self.dc_rt.FillGeometry(&core_geom, &core_brush, None);
            }
        }
    }

    unsafe fn draw_play_vector(
        &self,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        let pts = |ox: f32, oy: f32| {
            [
                Vector2::new(cx - 3.2 + ox, cy - 4.6 + oy),
                Vector2::new(cx + 4.4 + ox, cy + oy),
                Vector2::new(cx - 3.2 + ox, cy + 4.6 + oy),
            ]
        };
        if with_shadow
            && let Some(sb) = shadow_brush
            && let Ok(sg) = unsafe { self.create_polygon_geometry(&pts(0.0, 1.0)) }
        {
            unsafe { self.dc_rt.FillGeometry(&sg, sb, None) };
        }
        if let Ok(g) = unsafe { self.create_polygon_geometry(&pts(0.0, 0.0)) } {
            unsafe { self.dc_rt.FillGeometry(&g, brush, None) };
        }
    }

    unsafe fn draw_pause_vector(
        &self,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        let draw_bars = |ox: f32, oy: f32, b: &ID2D1Brush| {
            let left_bar = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - 3.6 + ox,
                    top: cy - 4.5 + oy,
                    right: cx - 1.1 + ox,
                    bottom: cy + 4.5 + oy,
                },
                radiusX: 0.9,
                radiusY: 0.9,
            };
            let right_bar = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx + 1.1 + ox,
                    top: cy - 4.5 + oy,
                    right: cx + 3.6 + ox,
                    bottom: cy + 4.5 + oy,
                },
                radiusX: 0.9,
                radiusY: 0.9,
            };
            unsafe {
                self.dc_rt.FillRoundedRectangle(&left_bar, b);
                self.dc_rt.FillRoundedRectangle(&right_bar, b);
            }
        };
        if with_shadow && let Some(sb) = shadow_brush {
            draw_bars(0.0, 1.0, sb.into());
        }
        draw_bars(0.0, 0.0, brush.into());
    }

    unsafe fn draw_volume_vector(
        &self,
        cx: f32,
        cy: f32,
        muted: bool,
        brush: &ID2D1SolidColorBrush,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        let speaker_pts = |ox: f32, oy: f32| {
            [
                Vector2::new(cx - 5.2 + ox, cy - 2.2 + oy),
                Vector2::new(cx - 2.6 + ox, cy - 2.2 + oy),
                Vector2::new(cx + 0.6 + ox, cy - 4.6 + oy),
                Vector2::new(cx + 0.6 + ox, cy + 4.6 + oy),
                Vector2::new(cx - 2.6 + ox, cy + 2.2 + oy),
                Vector2::new(cx - 5.2 + ox, cy + 2.2 + oy),
            ]
        };

        if with_shadow
            && let Some(sb) = shadow_brush
            && let Ok(sg) = unsafe { self.create_polygon_geometry(&speaker_pts(0.0, 1.0)) }
        {
            unsafe { self.dc_rt.FillGeometry(&sg, sb, None) };
        }
        if let Ok(g) = unsafe { self.create_polygon_geometry(&speaker_pts(0.0, 0.0)) } {
            unsafe { self.dc_rt.FillGeometry(&g, brush, None) };
        }

        if muted {
            unsafe {
                self.dc_rt.DrawLine(
                    Vector2::new(cx + 2.2, cy - 2.4),
                    Vector2::new(cx + 5.6, cy + 2.4),
                    brush,
                    1.5,
                    None,
                );
                self.dc_rt.DrawLine(
                    Vector2::new(cx + 5.6, cy - 2.4),
                    Vector2::new(cx + 2.2, cy + 2.4),
                    brush,
                    1.5,
                    None,
                );
            }
        } else if let Ok(arc_geom) = unsafe { self.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { arc_geom.Open() }
        {
            // Clean two-segment vector sound wave
            unsafe {
                sink.BeginFigure(Vector2::new(cx + 2.6, cy - 2.8), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(Vector2::new(cx + 4.2, cy));
                sink.AddLine(Vector2::new(cx + 2.6, cy + 2.8));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sink.Close();
                self.dc_rt.DrawGeometry(&arc_geom, brush, 1.4, None);
            }
        }
    }

    unsafe fn draw_next_vector(
        &self,
        cx: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
        with_shadow: bool,
        shadow_brush: Option<&ID2D1SolidColorBrush>,
    ) {
        let tri_pts = |ox: f32, oy: f32| {
            [
                Vector2::new(cx - 4.4 + ox, cy - 4.4 + oy),
                Vector2::new(cx + 1.8 + ox, cy + oy),
                Vector2::new(cx - 4.4 + ox, cy + 4.4 + oy),
            ]
        };
        let bar_rect = |ox: f32, oy: f32| D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + 2.4 + ox,
                top: cy - 4.3 + oy,
                right: cx + 4.4 + ox,
                bottom: cy + 4.3 + oy,
            },
            radiusX: 0.8,
            radiusY: 0.8,
        };

        if with_shadow && let Some(sb) = shadow_brush {
            if let Ok(sg) = unsafe { self.create_polygon_geometry(&tri_pts(0.0, 1.0)) } {
                unsafe { self.dc_rt.FillGeometry(&sg, sb, None) };
            }
            unsafe {
                self.dc_rt.FillRoundedRectangle(&bar_rect(0.0, 1.0), sb);
            }
        }
        if let Ok(g) = unsafe { self.create_polygon_geometry(&tri_pts(0.0, 0.0)) } {
            unsafe { self.dc_rt.FillGeometry(&g, brush, None) };
        }
        unsafe {
            self.dc_rt.FillRoundedRectangle(&bar_rect(0.0, 0.0), brush);
        }
    }
}

fn system_has_font(dwrite: &IDWriteFactory, family: PCWSTR) -> bool {
    let mut col: Option<IDWriteFontCollection> = None;
    if unsafe { dwrite.GetSystemFontCollection(&mut col, false) }.is_err() {
        return false;
    }
    let Some(col) = col else {
        return false;
    };
    let mut idx = 0u32;
    let mut exists = BOOL(0);
    unsafe { col.FindFamilyName(family, &mut idx, &mut exists).is_ok() && exists.as_bool() }
}

fn create_text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    size_dip: f32,
) -> Result<IDWriteTextFormat, String> {
    unsafe {
        let fmt = dwrite
            .CreateTextFormat(
                family,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                w!("en-us"),
            )
            .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        Ok(fmt)
    }
}

// ============================================================================
// TaskbarWidgetOverlay (Main Daemon Handle)
// ============================================================================

/// Owns the independent topmost layered taskbar widget window, single 32-bit DIB,
/// cached Direct2D + DirectWrite renderer, and cached `IUIAutomation` taskbar probe.
pub struct TaskbarWidgetOverlay {
    hwnd: Option<HWND>,
    target_dib: Option<DibSurface>,
    d2d: Option<D2dWidgetRenderer>,
    uia_probe: CachedUiaProbe,
    visible: bool,
    last_placement: Option<WidgetPlacement>,
    last_hidden_reason: Option<String>,
}

impl Default for TaskbarWidgetOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarWidgetOverlay {
    pub fn new() -> Self {
        Self {
            hwnd: None,
            target_dib: None,
            d2d: None,
            uia_probe: CachedUiaProbe::default(),
            visible: false,
            last_placement: None,
            last_hidden_reason: Some("disabled".to_string()),
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn hidden_reason(&self) -> Option<String> {
        self.last_hidden_reason.clone()
    }

    /// Returns `true` if hover state changed since the last render so the daemon can repaint immediately.
    pub fn take_hover_dirty(&self) -> bool {
        WIDGET_SHARED.with(|cell| {
            let mut st = cell.borrow_mut();
            let dirty = st.hover_dirty;
            st.hover_dirty = false;
            dirty
        })
    }

    /// Drains any pending user click actions (`TogglePause`, `ToggleMute`, `NextWallpaper`, `OpenUi`).
    pub fn poll_actions(&self) -> Vec<WidgetAction> {
        WIDGET_SHARED.with(|cell| cell.borrow_mut().pending_actions.drain(..).collect())
    }

    /// Re-asserts `HWND_TOPMOST` without stealing focus.
    pub fn reassert_topmost(&self) {
        if !self.visible {
            return;
        }
        let (Some(hwnd), Some(pl)) = (self.hwnd, self.last_placement) else {
            return;
        };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                pl.x,
                pl.y,
                pl.width,
                pl.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// Updates visibility, UIA-verified collision-free geometry, and Direct2D/DirectWrite layered content.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        settings: &TaskbarWidgetSettings,
        metrics: &SystemMetricsSnapshot,
        telemetry: &DaemonTelemetry,
        primary_monitor: Option<PhysicalRect>,
        fullscreen_on_primary: bool,
        quns: UserNotificationState,
        power: &PowerSnapshot,
    ) {
        let env = primary_monitor.and_then(|r| query_taskbar_geometry_env(r, &mut self.uia_probe));
        let (should_show, reason) = evaluate_widget_visibility(
            settings,
            env.as_ref(),
            fullscreen_on_primary,
            quns,
            power,
        );

        if !should_show {
            self.hide(reason);
            return;
        }

        let Some(env) = env else {
            self.hide(reason);
            return;
        };
        if self.hwnd.is_none()
            && let Err(err) = self.create_window()
        {
            warn!(error = %err, "Failed to create TaskbarWidgetOverlay window");
            self.last_hidden_reason = Some("window_create_failed".to_string());
            return;
        }

        if self.d2d.is_none() {
            match D2dWidgetRenderer::create() {
                Ok(renderer) => self.d2d = Some(renderer),
                Err(err) => {
                    warn!(error = %err, "Failed to initialize Direct2D/DirectWrite widget renderer");
                    self.last_hidden_reason = Some("d2d_init_failed".to_string());
                    return;
                }
            }
        }

        let mut model = build_widget_render_model(settings, metrics, telemetry);
        let scale = env.dpi.max(96) as f32 / 96.0;

        let Some(d2d) = self.d2d.as_ref() else {
            return;
        };
        let mut frame = match d2d.measure_frame(&model, env.dpi) {
            Ok(f) => f,
            Err(err) => {
                warn!(error = %err, "DirectWrite measure_frame failed");
                return;
            }
        };

        let mut desired_w = (frame.width_dip * scale).round() as i32;
        let mut desired_h = (frame.height_dip * scale).round() as i32;

        // Auto-compact if space in the chosen zone is tight so we never collide with icons or System Tray.
        let eff_anchor = resolve_effective_anchor(&env, settings, desired_w);
        let avail_w = available_zone_width(&env, eff_anchor);
        if !model.compact && desired_w > avail_w {
            model.compact = true;
            if let Ok(compact_frame) = d2d.measure_frame(&model, env.dpi) {
                desired_w = (compact_frame.width_dip * scale).round() as i32;
                desired_h = (compact_frame.height_dip * scale).round() as i32;
                frame = compact_frame;
            }
        }

        let placement = compute_widget_placement(&env, settings, desired_w, desired_h);

        let (mouse_inside, hovered_idx) = WIDGET_SHARED.with(|cell| {
            let mut st = cell.borrow_mut();
            st.zones = frame.zones_phys.clone();
            st.hover_dirty = false;
            (st.mouse_inside, st.hovered_idx)
        });

        if let Err(err) = self.ensure_dib(placement.width, placement.height) {
            warn!(error = %err, "Failed to allocate TaskbarWidgetOverlay DIB surface");
            return;
        }

        let (Some(hwnd), Some(target), Some(d2d)) =
            (self.hwnd, self.target_dib.as_ref(), self.d2d.as_ref())
        else {
            return;
        };

        if let Err(err) = d2d.draw(target, &frame, &model, mouse_inside, hovered_idx, env.dpi) {
            warn!(error = %err, "Direct2D widget draw failed");
            return;
        }

        // Present atomically via UpdateLayeredWindow(ULW_ALPHA) & keep topmost without focus theft.
        let pt_dst = POINT {
            x: placement.x,
            y: placement.y,
        };
        let size = SIZE {
            cx: placement.width,
            cy: placement.height,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(target.dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }

        if self.last_placement != Some(placement) {
            let (left_safe_edge, right_safe_edge) = compute_safe_taskbar_bounds(&env);
            let anchor = resolve_effective_anchor(&env, settings, placement.width);
            info!(
                x = placement.x,
                y = placement.y,
                w = placement.width,
                h = placement.height,
                dpi = env.dpi,
                tray_rect = ?env.tray_rect,
                left_safe_edge,
                right_safe_edge,
                system_tray_left = ?env.system_tray_left,
                taskbar_icons_left = ?env.taskbar_icons_left,
                anchor = ?anchor,
                "Updated TaskbarWidgetOverlay placement"
            );
        }

        self.visible = true;
        self.last_placement = Some(placement);
        self.last_hidden_reason = None;
    }

    pub fn hide(&mut self, reason: Option<&str>) {
        if self.visible
            && let Some(hwnd) = self.hwnd
        {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        self.visible = false;
        self.last_hidden_reason = reason.map(str::to_string);
    }

    fn create_window(&mut self) -> Result<(), String> {
        ensure_widget_window_class()?;
        let hinstance = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map(|m| HINSTANCE(m.0))
                .unwrap_or_default()
        };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("SoraAuraTaskbarWidget"),
                w!("Sora Aura Taskbar Widget"),
                WS_POPUP,
                0,
                0,
                220,
                34,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map_err(|e| format!("CreateWindowExW(SoraAuraTaskbarWidget) failed: {e}"))?
        };
        debug!(
            hwnd = hwnd.0 as isize,
            "Created Direct2D TaskbarWidgetOverlay layered window"
        );
        self.hwnd = Some(hwnd);
        Ok(())
    }

    fn ensure_dib(&mut self, w: i32, h: i32) -> Result<(), String> {
        let need_dib = match self.target_dib.as_ref() {
            Some(d) => d.width != w || d.height != h,
            None => true,
        };
        if need_dib {
            self.target_dib = Some(DibSurface::create(w, h)?);
        }
        Ok(())
    }
}

impl Drop for TaskbarWidgetOverlay {
    fn drop(&mut self) {
        self.d2d = None;
        self.target_dib = None;
        if let Some(hwnd) = self.hwnd.take() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

// ============================================================================
// Win32 Taskbar Geometry & Registry Queries
// ============================================================================

fn query_taskbar_geometry_env(
    monitor_rect: PhysicalRect,
    uia_probe: &mut CachedUiaProbe,
) -> Option<TaskbarGeometryEnv> {
    let tray_hwnd = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()?;
    if tray_hwnd.0.is_null() {
        return None;
    }

    let mut tray_rc = RECT::default();
    if unsafe { GetWindowRect(tray_hwnd, &mut tray_rc) }.is_err() {
        return None;
    }
    let tray_rect = PhysicalRect {
        x: tray_rc.left,
        y: tray_rc.top,
        width: (tray_rc.right - tray_rc.left).max(0) as u32,
        height: (tray_rc.bottom - tray_rc.top).max(0) as u32,
    };

    let tray_notify_left = unsafe {
        FindWindowExW(Some(tray_hwnd), None, w!("TrayNotifyWnd"), PCWSTR::null())
            .ok()
            .filter(|h| !h.0.is_null())
            .and_then(|h| {
                let mut rc = RECT::default();
                GetWindowRect(h, &mut rc)
                    .ok()
                    .filter(|()| rc.right > rc.left)
                    .map(|()| rc.left)
            })
    };

    let start_right = unsafe {
        FindWindowExW(Some(tray_hwnd), None, w!("Start"), PCWSTR::null())
            .ok()
            .filter(|h| !h.0.is_null())
            .and_then(|h| {
                let mut rc = RECT::default();
                GetWindowRect(h, &mut rc)
                    .ok()
                    .filter(|()| rc.right > rc.left)
                    .map(|()| rc.right)
            })
    };

    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: tray_hwnd,
        ..Default::default()
    };
    let state_flags = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32;
    let auto_hide_enabled = (state_flags & ABS_AUTOHIDE) != 0;

    let mut pos_abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: tray_hwnd,
        ..Default::default()
    };
    let edge = if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut pos_abd) } != 0 {
        pos_abd.uEdge
    } else {
        3 // ABE_BOTTOM
    };

    let is_win11 = rwe_win_desktop::query_os_build_number() >= rwe_win_desktop::WIN11_MIN_BUILD;
    let taskbar_al =
        read_hkcu_explorer_advanced_dword(w!("TaskbarAl")).unwrap_or(if is_win11 { 1 } else { 0 });
    let taskbar_da =
        read_hkcu_explorer_advanced_dword(w!("TaskbarDa")).unwrap_or(if is_win11 { 1 } else { 0 });

    let dpi = unsafe { GetDpiForWindow(tray_hwnd) };
    let dpi = if dpi >= 96 { dpi } else { 96 };

    let uia_zones = uia_probe.probe(tray_hwnd, tray_rect);
    // Respect WidgetsButton ONLY when actually shown/present if UIA succeeded; otherwise fallback to TaskbarDa.
    let widgets_button_shown = if uia_zones.probed {
        uia_zones.widgets_right.is_some()
    } else {
        is_win11 && taskbar_da != 0
    };

    Some(TaskbarGeometryEnv {
        tray_rect,
        monitor_rect,
        system_tray_left: uia_zones.system_tray_left,
        tray_notify_left,
        widgets_right: uia_zones.widgets_right,
        taskbar_icons_left: uia_zones.taskbar_icons_left,
        taskbar_icons_right: uia_zones.taskbar_icons_right,
        start_right,
        is_win11_xaml: is_win11,
        taskbar_align_center: taskbar_al != 0,
        widgets_button_shown,
        auto_hide_enabled,
        edge,
        dpi,
    })
}

fn read_hkcu_explorer_advanced_dword(value: PCWSTR) -> Option<u32> {
    let mut out: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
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

// ============================================================================
// Pure Unit Tests (UIA Safe Bounds, Zero Tray Overlap, Anchoring, Styles, Hit-Testing)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn win11_centered_env() -> TaskbarGeometryEnv {
        TaskbarGeometryEnv {
            tray_rect: PhysicalRect {
                x: 0,
                y: 1032,
                width: 1920,
                height: 48,
            },
            monitor_rect: PhysicalRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            system_tray_left: Some(1560),
            tray_notify_left: Some(1912), // bogus collapsed Win11 stub
            widgets_right: None,
            taskbar_icons_left: Some(680),
            taskbar_icons_right: Some(1240),
            start_right: Some(740),
            is_win11_xaml: true,
            taskbar_align_center: true,
            widgets_button_shown: false,
            auto_hide_enabled: false,
            edge: 3,
            dpi: 96,
        }
    }

    #[test]
    fn auto_anchor_places_on_far_left_empty_zone_on_centered_win11_taskbar() {
        let mut env = win11_centered_env();
        let settings = TaskbarWidgetSettings {
            enabled: true,
            anchor: TaskbarWidgetAnchor::Auto,
            ..Default::default()
        };

        // Without WidgetsButton present -> cleanly at far-left empty zone (x = 10)!
        let pl = compute_widget_placement(&env, &settings, 320, 34);
        assert_eq!(pl.x, 10);
        assert_eq!(pl.y, 1032 + (48 - 34) / 2);
        assert_eq!(pl.width, 320);
        assert_eq!(pl.height, 34);
        assert!(pl.x + pl.width < env.taskbar_icons_left.unwrap());

        // When UIA reports WidgetsButton present at right=152 -> places right after Widgets (152 + 8 = 160)!
        env.widgets_button_shown = true;
        env.widgets_right = Some(152);
        let pl_widgets = compute_widget_placement(&env, &settings, 320, 34);
        assert_eq!(pl_widgets.x, 160);
    }

    #[test]
    fn right_edge_clamping_never_overlaps_win11_320dp_system_tray_even_with_bogus_tray_notify_wnd() {
        // Simulate Win11 26H2 @ 125% DPI (120 DPI) where UIA is unavailable AND legacy TrayNotifyWnd
        // reports a bogus collapsed rect near the far-right edge (left = 1900 on 1920px screen).
        let env = TaskbarGeometryEnv {
            tray_rect: PhysicalRect {
                x: 0,
                y: 1020,
                width: 1920,
                height: 60,
            },
            monitor_rect: PhysicalRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            system_tray_left: None,
            tray_notify_left: Some(1900), // bogus collapsed 20px stub!
            widgets_right: None,
            taskbar_icons_left: Some(680),
            taskbar_icons_right: Some(1240),
            start_right: None,
            is_win11_xaml: true,
            taskbar_align_center: false, // Left-aligned -> Auto chooses Right
            widgets_button_shown: false,
            auto_hide_enabled: false,
            edge: 3,
            dpi: 120, // 125% DPI: 320dp = 400px, gap 10dp = 13px -> safe right edge = 1920 - 400 - 13 = 1507
        };

        let mut settings = TaskbarWidgetSettings {
            enabled: true,
            anchor: TaskbarWidgetAnchor::Right,
            offset_x_px: 0,
            ..Default::default()
        };

        let pl = compute_widget_placement(&env, &settings, 340, 42);
        let fallback_tray_left = 1920 - env.dpi_px(320); // 1520
        let right_safe_edge = fallback_tray_left - env.dpi_px(10); // 1507
        assert!(
            pl.x + pl.width <= right_safe_edge,
            "widget right ({}) must NEVER overlap Win11 320dp system tray (safe edge {})",
            pl.x + pl.width,
            right_safe_edge
        );
        assert_eq!(pl.x + pl.width, right_safe_edge);

        // Even with extreme positive offset (+600), hard right clamp protects System Tray!
        settings.offset_x_px = 600;
        let pl_nudged = compute_widget_placement(&env, &settings, 340, 42);
        assert!(pl_nudged.x + pl_nudged.width <= right_safe_edge);

        // Extreme negative offset clamps safely inside [tray.left + 4, ...].
        settings.anchor = TaskbarWidgetAnchor::Left;
        settings.offset_x_px = -600;
        let pl_clamped_left = compute_widget_placement(&env, &settings, 340, 42);
        assert_eq!(pl_clamped_left.x, 4);
    }

    #[test]
    fn glass_pill_and_minimal_floating_models_format_cleanly_without_ugly_zero_fps() {
        let mut settings = TaskbarWidgetSettings {
            enabled: true,
            style: TaskbarWidgetStyle::GlassPill,
            show_controls: true,
            ..Default::default()
        };
        let metrics = SystemMetricsSnapshot {
            cpu_percent: 10.4,
            ram_percent: 74,
            net_down_bps: 1_258_291, // 1.2M
            net_up_bps: 86_016,      // 84K
            ..Default::default()
        };

        // Idle wallpaper telemetry (`vram_bytes = 0`, `fps = 0`) -> renders "IDLE", NEVER "0M 0fps"!
        let idle_tel = DaemonTelemetry::default();
        let idle_model = build_widget_render_model(&settings, &metrics, &idle_tel);
        assert_eq!(idle_model.style, TaskbarWidgetStyle::GlassPill);
        assert_eq!(idle_model.cpu_value.as_deref(), Some("10%"));
        assert_eq!(idle_model.ram_value.as_deref(), Some("74%"));
        assert_eq!(idle_model.net_down.as_deref(), Some("↓1.2M"));
        assert_eq!(idle_model.net_up.as_deref(), Some("↑84K"));
        assert_eq!(idle_model.gpu_value.as_deref(), Some("IDLE"));
        assert!(idle_model.gpu_idle);

        // Active wallpaper telemetry + MinimalFloating style -> renders "198M · 30f"
        settings.style = TaskbarWidgetStyle::MinimalFloating;
        let active_tel = DaemonTelemetry {
            vram_bytes: 198 * 1024 * 1024,
            monitors: vec![rwe_core::MonitorTelemetry {
                fps: 30.0,
                ..Default::default()
            }],
            ..Default::default()
        };
        let active_model = build_widget_render_model(&settings, &metrics, &active_tel);
        assert_eq!(active_model.style, TaskbarWidgetStyle::MinimalFloating);
        assert_eq!(active_model.gpu_value.as_deref(), Some("198M · 30f"));
        assert!(!active_model.gpu_idle);
    }

    #[test]
    fn widget_hit_zones_dispatch_exact_actions() {
        let settings = TaskbarWidgetSettings {
            enabled: true,
            show_controls: true,
            ..Default::default()
        };
        let metrics = SystemMetricsSnapshot {
            cpu_percent: 24.6,
            ram_percent: 52,
            net_down_bps: 1_572_864,
            net_up_bps: 65_536,
            ..Default::default()
        };
        let tel = DaemonTelemetry {
            vram_bytes: 120 * 1024 * 1024,
            ..Default::default()
        };
        let model = build_widget_render_model(&settings, &metrics, &tel);

        let (w, h, zones) = compute_widget_metrics_and_zones(&model, 96);
        assert!(w > 200);
        assert_eq!(h, 34);

        let pause_zone = zones
            .iter()
            .find(|z| z.action == WidgetAction::TogglePause)
            .expect("pause hit zone");
        let mute_zone = zones
            .iter()
            .find(|z| z.action == WidgetAction::ToggleMute)
            .expect("mute hit zone");
        let next_zone = zones
            .iter()
            .find(|z| z.action == WidgetAction::NextWallpaper)
            .expect("next hit zone");

        assert_eq!(
            hit_test_zones(&zones, pause_zone.x + 2, pause_zone.y + 2),
            Some(WidgetAction::TogglePause)
        );
        assert_eq!(
            hit_test_zones(&zones, mute_zone.x + 2, mute_zone.y + 2),
            Some(WidgetAction::ToggleMute)
        );
        assert_eq!(
            hit_test_zones(&zones, next_zone.x + 2, next_zone.y + 2),
            Some(WidgetAction::NextWallpaper)
        );
        // Far-left Sora Aura diamond opens UI.
        assert_eq!(hit_test_zones(&zones, 14, 16), Some(WidgetAction::OpenUi));
    }

    #[test]
    fn widget_auto_hide_predicate_covers_disabled_fullscreen_lock_and_autohide_taskbar() {
        let mut settings = TaskbarWidgetSettings::default();
        let env = win11_centered_env();
        let ac = PowerSnapshot::default();

        // Disabled
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&env),
                false,
                UserNotificationState::AcceptsNotifications,
                &ac
            ),
            (false, Some("disabled"))
        );

        settings.enabled = true;

        // Visible normally
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&env),
                false,
                UserNotificationState::AcceptsNotifications,
                &ac
            ),
            (true, None)
        );

        // Hidden on fullscreen window
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&env),
                true,
                UserNotificationState::AcceptsNotifications,
                &ac
            ),
            (false, Some("fullscreen_app"))
        );

        // Hidden on QUNS D3D fullscreen
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&env),
                false,
                UserNotificationState::RunningD3dFullScreen,
                &ac
            ),
            (false, Some("fullscreen_app"))
        );

        // Hidden when session locked
        let locked = PowerSnapshot {
            is_locked: true,
            ..PowerSnapshot::default()
        };
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&env),
                false,
                UserNotificationState::AcceptsNotifications,
                &locked
            ),
            (false, Some("session_locked"))
        );

        // Hidden when auto-hide taskbar is slid off-screen (only 2px peeking at y=1078)
        let mut offscreen_env = env;
        offscreen_env.auto_hide_enabled = true;
        offscreen_env.tray_rect.y = 1078;
        assert_eq!(
            evaluate_widget_visibility(
                &settings,
                Some(&offscreen_env),
                false,
                UserNotificationState::AcceptsNotifications,
                &ac
            ),
            (false, Some("taskbar_autohidden"))
        );
    }
}
