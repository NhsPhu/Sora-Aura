//! Native Win11 Fluent Acrylic System Tray Popup Menu (`SoraAuraTrayMenu`).
//!
//! Pure-Rust Direct2D + DirectWrite + DWM Acrylic (`DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW`
//! and `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`) popup menu with crisp 16dp monochrome
//! vector line icons, rounded hover pills, hairline dividers, bilingual VI/EN labels, and
//! floating Fluent Acrylic submenus — 0 extra dependencies and 0 CPU/FPS when hidden.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use rwe_core::model::{TaskbarStyle, UiLanguage};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, EndPaint, GetMonitorInfoW, HBITMAP,
    HDC, HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    PAINTSTRUCT, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect,
    IDC_ARROW, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WNDCLASSEXW,
    WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::{HRESULT, PCWSTR, w};
use windows_numerics::Vector2;

use crate::tray::TrayAction;

/// Win32 window class registered for both the main tray popup and its floating submenu.
#[allow(dead_code)]
pub const TRAY_MENU_CLASS_NAME: &str = "SoraAuraTrayMenu";

// Layout metrics (in DIPs, scaled dynamically by per-monitor DPI)
pub const MAIN_MENU_WIDTH_DIP: f32 = 288.0;
pub const SUBMENU_WIDTH_DIP: f32 = 228.0;
pub const ROW_HEIGHT_DIP: f32 = 34.0;
pub const SEP_HEIGHT_DIP: f32 = 9.0;
pub const PAD_Y_DIP: f32 = 6.0;
pub const PAD_X_DIP: f32 = 5.0;

// Win32 mouse-leave constant
const WM_MOUSELEAVE: u32 = 0x02A3;

// DWM attribute constants (Win11 22H2+)
const DWMWA_WINDOW_CORNER_PREFERENCE_ID: u32 = 33;
const DWMWA_SYSTEMBACKDROP_TYPE_ID: u32 = 38;
const DWMWCP_ROUND_VAL: u32 = 2;
const DWMSBT_TRANSIENTWINDOW_VAL: u32 = 3; // Win11 native Dark Acrylic transient popup

// Palette (Win11 Fluent Dark Acrylic inspired by MusicBar)
const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

const COL_ACRYLIC_VEIL: D2D1_COLOR_F = rgba(20, 22, 28, 0.36);
const COL_FALLBACK_BG: D2D1_COLOR_F = rgba(24, 27, 34, 0.96);
const COL_BORDER_FALLBACK: D2D1_COLOR_F = rgba(255, 255, 255, 0.12);
const COL_TEXT_NORMAL: D2D1_COLOR_F = rgba(236, 240, 248, 0.96);
const COL_TEXT_MUTED: D2D1_COLOR_F = rgba(142, 151, 168, 0.90);
const COL_TEXT_DISABLED: D2D1_COLOR_F = rgba(122, 130, 146, 0.62);
const COL_TEXT_DANGER: D2D1_COLOR_F = rgba(252, 165, 165, 0.98);
const COL_ACCENT: D2D1_COLOR_F = rgba(96, 165, 250, 1.0); // #60A5FA Aura Ice Blue
const COL_HOVER_PILL: D2D1_COLOR_F = rgba(255, 255, 255, 0.085);
const COL_HOVER_DANGER: D2D1_COLOR_F = rgba(239, 68, 68, 0.22);
const COL_DIVIDER: D2D1_COLOR_F = rgba(255, 255, 255, 0.09);
const COL_CHEVRON: D2D1_COLOR_F = rgba(164, 173, 190, 0.85);

/// Crisp 16dp monochrome vector line icons drawn via Direct2D geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuIcon {
    Sparkle,
    ExternalLink,
    Pause,
    Play,
    VolumeMute,
    VolumeOn,
    SkipForward,
    Taskbar,
    Widgets,
    Lock,
    Gauge,
    Globe,
    Refresh,
    Settings,
    Power,
    Reset,
    EyeOff,
    None,
}

/// Declarative item inside a Fluent tray popup or submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayMenuItem {
    Header {
        icon: TrayMenuIcon,
        text: String,
    },
    Separator,
    Action {
        icon: TrayMenuIcon,
        label: String,
        action: TrayAction,
        enabled: bool,
        checked: bool,
        radio: bool,
        danger: bool,
    },
    Submenu {
        icon: TrayMenuIcon,
        label: String,
        items: Vec<TrayMenuItem>,
    },
}

/// Live daemon snapshot synchronized into the Fluent tray popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuStateSnapshot {
    pub status_header: String,
    pub lang: UiLanguage,
    pub global_paused: bool,
    pub global_muted: bool,
    pub has_active_playlist: bool,
    pub widgets_locked: bool,
    pub taskbar_enabled: bool,
    pub taskbar_style: TaskbarStyle,
    pub fps_cap: u32,
}

impl Default for TrayMenuStateSnapshot {
    fn default() -> Self {
        Self {
            status_header: format!("Sora Aura v{}", rwe_core::APP_VERSION),
            lang: UiLanguage::Vietnamese,
            global_paused: false,
            global_muted: false,
            has_active_playlist: false,
            widgets_locked: false,
            taskbar_enabled: false,
            taskbar_style: TaskbarStyle::Normal,
            fps_cap: 30,
        }
    }
}

/// Builds the complete bilingual Win11 Fluent tray menu item tree from live daemon state.
pub fn build_fluent_tray_menu_items(snap: &TrayMenuStateSnapshot) -> Vec<TrayMenuItem> {
    let vi = snap.lang == UiLanguage::Vietnamese;
    let t = |vn: &str, en: &str| if vi { vn.to_string() } else { en.to_string() };

    let taskbar_sub = vec![
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Taskbar,
            label: t("Bật làm trong suốt", "Enable Transparency"),
            action: TrayAction::ToggleTaskbarEnabled,
            enabled: true,
            checked: snap.taskbar_enabled,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Trong suốt (Clear)", "Clear"),
            action: TrayAction::SetTaskbarStyle(TaskbarStyle::Clear),
            enabled: true,
            checked: snap.taskbar_enabled && snap.taskbar_style == TaskbarStyle::Clear,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Kính mờ (Acrylic)", "Acrylic"),
            action: TrayAction::SetTaskbarStyle(TaskbarStyle::Acrylic),
            enabled: true,
            checked: snap.taskbar_enabled && snap.taskbar_style == TaskbarStyle::Acrylic,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Làm mờ (Blur)", "Blur"),
            action: TrayAction::SetTaskbarStyle(TaskbarStyle::Blur),
            enabled: true,
            checked: snap.taskbar_enabled && snap.taskbar_style == TaskbarStyle::Blur,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Mặc định (Normal)", "Normal"),
            action: TrayAction::SetTaskbarStyle(TaskbarStyle::Normal),
            enabled: true,
            checked: !snap.taskbar_enabled || snap.taskbar_style == TaskbarStyle::Normal,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Reset,
            label: t("Khôi phục mặc định", "Restore Stock"),
            action: TrayAction::RestoreStockTaskbar,
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
    ];

    let widgets_sub = vec![
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Lock,
            label: t("Khóa bố cục tiện ích", "Lock Widget Layout"),
            action: TrayAction::ToggleLockWidgets,
            enabled: true,
            checked: snap.widgets_locked,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Sparkle,
            label: t("Mẫu: Sora Classic", "Preset: Sora Classic"),
            action: TrayAction::ApplyWidgetPreset("sora_classic"),
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Sparkle,
            label: t("Mẫu: Minimal HUD", "Preset: Minimal HUD"),
            action: TrayAction::ApplyWidgetPreset("minimal_hud"),
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Sparkle,
            label: t("Mẫu: Liquid Glass", "Preset: Liquid Glass"),
            action: TrayAction::ApplyWidgetPreset("liquid_glass"),
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Sparkle,
            label: t("Mẫu: Anime Editorial", "Preset: Anime Editorial"),
            action: TrayAction::ApplyWidgetPreset("anime_editorial"),
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: TrayMenuIcon::EyeOff,
            label: t("Tắt tất cả tiện ích", "Turn All Off"),
            action: TrayAction::TurnAllWidgetsOff,
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
    ];

    let perf_sub = vec![
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Tiết kiệm (15 FPS)", "Eco (15 FPS)"),
            action: TrayAction::SetFpsCap(15),
            enabled: true,
            checked: snap.fps_cap <= 15,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Cân bằng (30 FPS)", "Balanced (30 FPS)"),
            action: TrayAction::SetFpsCap(30),
            enabled: true,
            checked: snap.fps_cap > 15 && snap.fps_cap <= 30,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: t("Mượt mà (60 FPS)", "Smooth (60 FPS)"),
            action: TrayAction::SetFpsCap(60),
            enabled: true,
            checked: snap.fps_cap > 30,
            radio: true,
            danger: false,
        },
    ];

    let lang_sub = vec![
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: "Tiếng Việt".to_string(),
            action: TrayAction::SetLanguage(UiLanguage::Vietnamese),
            enabled: true,
            checked: snap.lang == UiLanguage::Vietnamese,
            radio: true,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::None,
            label: "English".to_string(),
            action: TrayAction::SetLanguage(UiLanguage::English),
            enabled: true,
            checked: snap.lang == UiLanguage::English,
            radio: true,
            danger: false,
        },
    ];

    vec![
        TrayMenuItem::Header {
            icon: TrayMenuIcon::Sparkle,
            text: snap.status_header.clone(),
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::ExternalLink,
            label: t("Mở Sora Aura", "Open Sora Aura"),
            action: TrayAction::OpenLibrary,
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: if snap.global_paused {
                TrayMenuIcon::Play
            } else {
                TrayMenuIcon::Pause
            },
            label: if snap.global_paused {
                t("Tiếp tục tất cả", "Resume All")
            } else {
                t("Tạm dừng tất cả", "Pause All")
            },
            action: TrayAction::TogglePause,
            enabled: true,
            checked: snap.global_paused,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: if snap.global_muted {
                TrayMenuIcon::VolumeOn
            } else {
                TrayMenuIcon::VolumeMute
            },
            label: if snap.global_muted {
                t("Bật tiếng", "Unmute Audio")
            } else {
                t("Tắt tiếng", "Mute Audio")
            },
            action: TrayAction::ToggleMute,
            enabled: true,
            checked: snap.global_muted,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::SkipForward,
            label: t("Hình nền tiếp theo", "Next Wallpaper"),
            action: TrayAction::NextWallpaper,
            enabled: snap.has_active_playlist,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Submenu {
            icon: TrayMenuIcon::Taskbar,
            label: t("Thanh tác vụ", "Taskbar"),
            items: taskbar_sub,
        },
        TrayMenuItem::Submenu {
            icon: TrayMenuIcon::Widgets,
            label: t("Tiện ích màn hình", "Desktop Widgets"),
            items: widgets_sub,
        },
        TrayMenuItem::Submenu {
            icon: TrayMenuIcon::Gauge,
            label: t("Hiệu năng", "Performance"),
            items: perf_sub,
        },
        TrayMenuItem::Submenu {
            icon: TrayMenuIcon::Globe,
            label: t("Ngôn ngữ", "Language"),
            items: lang_sub,
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Refresh,
            label: t("Tải lại gắn màn hình", "Reload Desktop Attachment"),
            action: TrayAction::ReloadDesktopAttachment,
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Settings,
            label: t("Cài đặt...", "Settings..."),
            action: TrayAction::OpenSettings,
            enabled: true,
            checked: false,
            radio: false,
            danger: false,
        },
        TrayMenuItem::Action {
            icon: TrayMenuIcon::Power,
            label: t("Thoát Sora Aura", "Quit Sora Aura"),
            action: TrayAction::Quit,
            enabled: true,
            checked: false,
            radio: false,
            danger: true,
        },
    ]
}

// ============================================================================
// Pure Layout, Hit-Testing & Multi-Monitor Placement Math
// ============================================================================

/// Returns the total menu height in DIPs for `items`.
pub fn measure_menu_height_dip(items: &[TrayMenuItem]) -> f32 {
    let mut y = PAD_Y_DIP * 2.0;
    for item in items {
        y += match item {
            TrayMenuItem::Separator => SEP_HEIGHT_DIP,
            _ => ROW_HEIGHT_DIP,
        };
    }
    y
}

/// Returns the `(top_dip, bottom_dip)` vertical span of item `idx`.
pub fn row_bounds_dip(items: &[TrayMenuItem], target_idx: usize) -> Option<(f32, f32)> {
    let mut y = PAD_Y_DIP;
    for (idx, item) in items.iter().enumerate() {
        let h = match item {
            TrayMenuItem::Separator => SEP_HEIGHT_DIP,
            _ => ROW_HEIGHT_DIP,
        };
        if idx == target_idx {
            return Some((y, y + h));
        }
        y += h;
    }
    None
}

/// Hit-tests a DIP vertical coordinate against interactive menu rows.
pub fn hit_test_menu_row(items: &[TrayMenuItem], y_dip: f32) -> Option<usize> {
    let mut y = PAD_Y_DIP;
    for (idx, item) in items.iter().enumerate() {
        let h = match item {
            TrayMenuItem::Separator => SEP_HEIGHT_DIP,
            _ => ROW_HEIGHT_DIP,
        };
        if y_dip >= y && y_dip < y + h {
            return match item {
                TrayMenuItem::Action { enabled: true, .. } | TrayMenuItem::Submenu { .. } => {
                    Some(idx)
                }
                _ => None,
            };
        }
        y += h;
    }
    None
}

/// Places the main tray popup neatly above `anchor` while clamping strictly inside `monitor_rect`.
pub fn place_main_popup(
    anchor_x: i32,
    anchor_y: i32,
    w_px: i32,
    h_px: i32,
    monitor_rect: RECT,
) -> (i32, i32) {
    const MARGIN: i32 = 8;
    let min_x = monitor_rect.left + MARGIN;
    let max_x = (monitor_rect.right - w_px - MARGIN).max(min_x);
    let min_y = monitor_rect.top + MARGIN;
    let max_y = (monitor_rect.bottom - h_px - MARGIN).max(min_y);

    // Prefer opening above the taskbar/cursor; flip below if near the top edge.
    let desired_y = if anchor_y - h_px - MARGIN >= min_y {
        anchor_y - h_px - 6
    } else {
        anchor_y + 6
    };
    let desired_x = anchor_x - w_px / 2;

    (desired_x.clamp(min_x, max_x), desired_y.clamp(min_y, max_y))
}

/// Places a child submenu popup adjacent to `parent_rect` (opening left when right overflows).
pub fn place_submenu_popup(
    parent_rect: RECT,
    row_top_px: i32,
    sub_w_px: i32,
    sub_h_px: i32,
    monitor_rect: RECT,
) -> (i32, i32) {
    const GAP: i32 = 4;
    const MARGIN: i32 = 8;
    let min_x = monitor_rect.left + MARGIN;
    let max_x = (monitor_rect.right - sub_w_px - MARGIN).max(min_x);
    let min_y = monitor_rect.top + MARGIN;
    let max_y = (monitor_rect.bottom - sub_h_px - MARGIN).max(min_y);

    let desired_x = if parent_rect.right + GAP + sub_w_px <= monitor_rect.right - MARGIN {
        parent_rect.right + GAP
    } else {
        parent_rect.left - GAP - sub_w_px
    };

    let desired_y = row_top_px - 6;
    (desired_x.clamp(min_x, max_x), desired_y.clamp(min_y, max_y))
}

fn is_item_interactive(item: &TrayMenuItem) -> bool {
    matches!(
        item,
        TrayMenuItem::Action { enabled: true, .. } | TrayMenuItem::Submenu { .. }
    )
}

fn next_interactive_row(items: &[TrayMenuItem], cur: Option<usize>, delta: isize) -> Option<usize> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let start = match cur {
        Some(i) => i as isize,
        None => {
            if delta >= 0 {
                -1
            } else {
                n as isize
            }
        }
    };
    for step in 1..=n {
        let idx = ((start + delta * (step as isize)).rem_euclid(n as isize)) as usize;
        if is_item_interactive(&items[idx]) {
            return Some(idx);
        }
    }
    None
}

// ============================================================================
// Direct2D + DirectWrite Renderer (Shared for Live Win32 & Offscreen Tests)
// ============================================================================

struct MenuD2dRenderer {
    factory: ID2D1Factory,
    dc_rt: ID2D1DCRenderTarget,
    stroke_round: ID2D1StrokeStyle,
    text_regular: IDWriteTextFormat,
    text_medium: IDWriteTextFormat,
    text_header: IDWriteTextFormat,
}

impl MenuD2dRenderer {
    fn create() -> Result<Self, String> {
        let factory: ID2D1Factory = unsafe {
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?
        };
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
        let dc_rt = unsafe {
            factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?
        };
        unsafe {
            dc_rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc_rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 4.0,
            ..Default::default()
        };
        let stroke_round = unsafe {
            factory
                .CreateStrokeStyle(&stroke_props, None)
                .map_err(|e| format!("CreateStrokeStyle failed: {e}"))?
        };

        let dwrite: IDWriteFactory = unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?
        };

        let make_fmt = |size: f32, weight| -> Result<IDWriteTextFormat, String> {
            let fmt = unsafe {
                dwrite
                    .CreateTextFormat(
                        w!("Segoe UI Variable Text"),
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("en-US"),
                    )
                    .or_else(|_| {
                        dwrite.CreateTextFormat(
                            w!("Segoe UI"),
                            None,
                            weight,
                            DWRITE_FONT_STYLE_NORMAL,
                            DWRITE_FONT_STRETCH_NORMAL,
                            size,
                            w!("en-US"),
                        )
                    })
                    .map_err(|e| format!("CreateTextFormat failed: {e}"))?
            };
            unsafe {
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trimming, &ellipsis);
                }
            }
            Ok(fmt)
        };

        let text_regular = make_fmt(13.2, DWRITE_FONT_WEIGHT_REGULAR)?;
        let text_medium = make_fmt(13.2, DWRITE_FONT_WEIGHT_MEDIUM)?;
        let text_header = make_fmt(12.2, DWRITE_FONT_WEIGHT_MEDIUM)?;

        Ok(Self {
            factory,
            dc_rt,
            stroke_round,
            text_regular,
            text_medium,
            text_header,
        })
    }

    fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            self.dc_rt
                .CreateSolidColorBrush(&color, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_to_dc(
        &self,
        mem_dc: HDC,
        width_px: i32,
        height_px: i32,
        dpi: u32,
        items: &[TrayMenuItem],
        hovered: Option<usize>,
        active_submenu_row: Option<usize>,
        native_backdrop: bool,
    ) -> Result<(), String> {
        let scale = (dpi.max(96) as f32) / 96.0;
        let width_dip = (width_px as f32) / scale;
        let height_dip = (height_px as f32) / scale;
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: width_px,
            bottom: height_px,
        };

        unsafe {
            self.dc_rt
                .BindDC(mem_dc, &bind_rect)
                .map_err(|e| format!("BindDC failed: {e}"))?;
            self.dc_rt.SetDpi(dpi.max(96) as f32, dpi.max(96) as f32);
            self.dc_rt.BeginDraw();

            if native_backdrop {
                self.dc_rt.Clear(Some(&COL_ACRYLIC_VEIL));
            } else {
                self.dc_rt.Clear(Some(&COL_FALLBACK_BG));
                if let Ok(border_brush) = self.brush(COL_BORDER_FALLBACK) {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: 0.5,
                            top: 0.5,
                            right: width_dip - 0.5,
                            bottom: height_dip - 0.5,
                        },
                        radiusX: 8.0,
                        radiusY: 8.0,
                    };
                    self.dc_rt.DrawRoundedRectangle(&rr, &border_brush, 1.0, None);
                }
            }

            let mut y = PAD_Y_DIP;
            for (idx, item) in items.iter().enumerate() {
                match item {
                    TrayMenuItem::Separator => {
                        if let Ok(div_brush) = self.brush(COL_DIVIDER) {
                            let line_y = (y + SEP_HEIGHT_DIP * 0.5).round() + 0.5;
                            self.dc_rt.DrawLine(
                                Vector2::new(10.0, line_y),
                                Vector2::new(width_dip - 10.0, line_y),
                                &div_brush,
                                1.0,
                                None,
                            );
                        }
                        y += SEP_HEIGHT_DIP;
                    }
                    TrayMenuItem::Header { icon, text } => {
                        if let Ok(muted_brush) = self.brush(COL_TEXT_MUTED) {
                            self.draw_icon(*icon, 14.0, y + ROW_HEIGHT_DIP * 0.5, &muted_brush);
                            let text_rect = D2D_RECT_F {
                                left: 38.0,
                                top: y,
                                right: width_dip - 14.0,
                                bottom: y + ROW_HEIGHT_DIP,
                            };
                            let wide: Vec<u16> = text.encode_utf16().collect();
                            self.dc_rt.DrawText(
                                &wide,
                                &self.text_header,
                                &text_rect,
                                &muted_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        y += ROW_HEIGHT_DIP;
                    }
                    TrayMenuItem::Action {
                        icon,
                        label,
                        enabled,
                        checked,
                        radio,
                        danger,
                        ..
                    } => {
                        let is_hovered = *enabled && hovered == Some(idx);
                        if is_hovered {
                            let pill_col = if *danger {
                                COL_HOVER_DANGER
                            } else {
                                COL_HOVER_PILL
                            };
                            if let Ok(pill_brush) = self.brush(pill_col) {
                                let rr = D2D1_ROUNDED_RECT {
                                    rect: D2D_RECT_F {
                                        left: PAD_X_DIP,
                                        top: y + 1.0,
                                        right: width_dip - PAD_X_DIP,
                                        bottom: y + ROW_HEIGHT_DIP - 1.0,
                                    },
                                    radiusX: 6.0,
                                    radiusY: 6.0,
                                };
                                self.dc_rt.FillRoundedRectangle(&rr, &pill_brush);
                            }
                        }

                        let fg_col = if !*enabled {
                            COL_TEXT_DISABLED
                        } else if *danger && is_hovered {
                            COL_TEXT_DANGER
                        } else {
                            COL_TEXT_NORMAL
                        };
                        let icon_col = if !*enabled {
                            COL_TEXT_DISABLED
                        } else if *danger && is_hovered {
                            COL_TEXT_DANGER
                        } else if *checked {
                            COL_ACCENT
                        } else {
                            COL_TEXT_NORMAL
                        };

                        let cy = y + ROW_HEIGHT_DIP * 0.5;
                        if let Ok(icon_brush) = self.brush(icon_col) {
                            if *icon != TrayMenuIcon::None {
                                self.draw_icon(*icon, 14.0, cy, &icon_brush);
                            } else if *radio {
                                self.draw_radio_indicator(21.5, cy, *checked, &icon_brush);
                            }
                        }

                        let text_left = 38.0;
                        let text_right = if *checked && !*radio {
                            width_dip - 32.0
                        } else {
                            width_dip - 14.0
                        };
                        if let Ok(fg_brush) = self.brush(fg_col) {
                            let text_rect = D2D_RECT_F {
                                left: text_left,
                                top: y,
                                right: text_right,
                                bottom: y + ROW_HEIGHT_DIP,
                            };
                            let wide: Vec<u16> = label.encode_utf16().collect();
                            let fmt = if *checked {
                                &self.text_medium
                            } else {
                                &self.text_regular
                            };
                            self.dc_rt.DrawText(
                                &wide,
                                fmt,
                                &text_rect,
                                &fg_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }

                        if *checked && !*radio
                            && let Ok(acc_brush) = self.brush(COL_ACCENT)
                        {
                            self.draw_checkmark(width_dip - 22.0, cy, &acc_brush);
                        }
                        y += ROW_HEIGHT_DIP;
                    }
                    TrayMenuItem::Submenu { icon, label, .. } => {
                        let is_active = hovered == Some(idx) || active_submenu_row == Some(idx);
                        if is_active && let Ok(pill_brush) = self.brush(COL_HOVER_PILL) {
                            let rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: PAD_X_DIP,
                                    top: y + 1.0,
                                    right: width_dip - PAD_X_DIP,
                                    bottom: y + ROW_HEIGHT_DIP - 1.0,
                                },
                                radiusX: 6.0,
                                radiusY: 6.0,
                            };
                            self.dc_rt.FillRoundedRectangle(&rr, &pill_brush);
                        }
                        let cy = y + ROW_HEIGHT_DIP * 0.5;
                        if let Ok(fg_brush) = self.brush(COL_TEXT_NORMAL) {
                            self.draw_icon(*icon, 14.0, cy, &fg_brush);
                            let text_rect = D2D_RECT_F {
                                left: 38.0,
                                top: y,
                                right: width_dip - 28.0,
                                bottom: y + ROW_HEIGHT_DIP,
                            };
                            let wide: Vec<u16> = label.encode_utf16().collect();
                            self.dc_rt.DrawText(
                                &wide,
                                &self.text_regular,
                                &text_rect,
                                &fg_brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                        if let Ok(chev_brush) = self.brush(COL_CHEVRON) {
                            self.draw_chevron_right(width_dip - 17.0, cy, &chev_brush);
                        }
                        y += ROW_HEIGHT_DIP;
                    }
                }
            }

            self.dc_rt
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw failed: {e}"))?;
        }
        Ok(())
    }

    unsafe fn draw_polyline(&self, pts: &[(f32, f32)], brush: &ID2D1SolidColorBrush, width: f32) {
        if pts.len() < 2 {
            return;
        }
        unsafe {
            let Ok(geom) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            sink.BeginFigure(Vector2::new(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(x, y) in &pts[1..] {
                sink.AddLine(Vector2::new(x, y));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                self.dc_rt
                    .DrawGeometry(&geom, brush, width, &self.stroke_round);
            }
        }
    }

    unsafe fn draw_chevron_right(&self, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.draw_polyline(
                &[(cx - 2.2, cy - 4.0), (cx + 2.2, cy), (cx - 2.2, cy + 4.0)],
                brush,
                1.4,
            );
        }
    }

    unsafe fn draw_checkmark(&self, cx: f32, cy: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            self.draw_polyline(
                &[
                    (cx - 4.5, cy + 0.2),
                    (cx - 1.2, cy + 3.4),
                    (cx + 4.8, cy - 3.2),
                ],
                brush,
                1.6,
            );
        }
    }

    unsafe fn draw_radio_indicator(
        &self,
        cx: f32,
        cy: f32,
        selected: bool,
        brush: &ID2D1SolidColorBrush,
    ) {
        unsafe {
            let outer = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: 5.5,
                radiusY: 5.5,
            };
            self.dc_rt.DrawEllipse(&outer, brush, 1.3, None);
            if selected {
                let inner = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: 2.6,
                    radiusY: 2.6,
                };
                self.dc_rt.FillEllipse(&inner, brush);
            }
        }
    }

    /// Renders crisp 16x16 monochrome vector stroke icons centered at `(left_x + 7.5, cy)`.
    unsafe fn draw_icon(
        &self,
        icon: TrayMenuIcon,
        left_x: f32,
        cy: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let cx = left_x + 7.5;
        let sw = 1.4;
        unsafe {
            match icon {
                TrayMenuIcon::None => {}
                TrayMenuIcon::Sparkle => {
                    // 4-point Sora Aura star
                    self.draw_polyline(
                        &[
                            (cx, cy - 6.5),
                            (cx + 1.8, cy - 1.8),
                            (cx + 6.5, cy),
                            (cx + 1.8, cy + 1.8),
                            (cx, cy + 6.5),
                            (cx - 1.8, cy + 1.8),
                            (cx - 6.5, cy),
                            (cx - 1.8, cy - 1.8),
                            (cx, cy - 6.5),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::ExternalLink => {
                    // Box with open top-right corner + arrow (matching MusicBar "Mở..." icon!)
                    self.draw_polyline(
                        &[
                            (cx + 1.0, cy - 5.5),
                            (cx - 5.0, cy - 5.5),
                            (cx - 5.0, cy + 5.5),
                            (cx + 5.5, cy + 5.5),
                            (cx + 5.5, cy - 0.5),
                        ],
                        brush,
                        sw,
                    );
                    self.dc_rt.DrawLine(
                        Vector2::new(cx - 0.5, cy + 0.5),
                        Vector2::new(cx + 6.0, cy - 6.0),
                        brush,
                        sw,
                        &self.stroke_round,
                    );
                    self.draw_polyline(
                        &[
                            (cx + 2.2, cy - 6.0),
                            (cx + 6.0, cy - 6.0),
                            (cx + 6.0, cy - 2.2),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::Pause => {
                    for dx in [-2.8_f32, 2.8_f32] {
                        self.dc_rt.DrawLine(
                            Vector2::new(cx + dx, cy - 5.2),
                            Vector2::new(cx + dx, cy + 5.2),
                            brush,
                            1.8,
                            &self.stroke_round,
                        );
                    }
                }
                TrayMenuIcon::Play => {
                    self.draw_polyline(
                        &[
                            (cx - 3.5, cy - 5.2),
                            (cx + 5.0, cy),
                            (cx - 3.5, cy + 5.2),
                            (cx - 3.5, cy - 5.2),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::VolumeMute => {
                    self.draw_polyline(
                        &[
                            (cx - 6.0, cy - 2.2),
                            (cx - 3.2, cy - 2.2),
                            (cx + 0.5, cy - 5.2),
                            (cx + 0.5, cy + 5.2),
                            (cx - 3.2, cy + 2.2),
                            (cx - 6.0, cy + 2.2),
                            (cx - 6.0, cy - 2.2),
                        ],
                        brush,
                        sw,
                    );
                    self.dc_rt.DrawLine(
                        Vector2::new(cx + 2.8, cy - 2.5),
                        Vector2::new(cx + 6.4, cy + 2.5),
                        brush,
                        sw,
                        &self.stroke_round,
                    );
                    self.dc_rt.DrawLine(
                        Vector2::new(cx + 6.4, cy - 2.5),
                        Vector2::new(cx + 2.8, cy + 2.5),
                        brush,
                        sw,
                        &self.stroke_round,
                    );
                }
                TrayMenuIcon::VolumeOn => {
                    self.draw_polyline(
                        &[
                            (cx - 6.0, cy - 2.2),
                            (cx - 3.2, cy - 2.2),
                            (cx + 0.5, cy - 5.2),
                            (cx + 0.5, cy + 5.2),
                            (cx - 3.2, cy + 2.2),
                            (cx - 6.0, cy + 2.2),
                            (cx - 6.0, cy - 2.2),
                        ],
                        brush,
                        sw,
                    );
                    self.draw_polyline(
                        &[
                            (cx + 3.0, cy - 2.5),
                            (cx + 4.3, cy),
                            (cx + 3.0, cy + 2.5),
                        ],
                        brush,
                        sw,
                    );
                    self.draw_polyline(
                        &[
                            (cx + 5.0, cy - 4.4),
                            (cx + 6.8, cy),
                            (cx + 5.0, cy + 4.4),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::SkipForward => {
                    self.draw_polyline(
                        &[
                            (cx - 5.2, cy - 4.6),
                            (cx + 1.5, cy),
                            (cx - 5.2, cy + 4.6),
                            (cx - 5.2, cy - 4.6),
                        ],
                        brush,
                        sw,
                    );
                    self.dc_rt.DrawLine(
                        Vector2::new(cx + 4.5, cy - 4.8),
                        Vector2::new(cx + 4.5, cy + 4.8),
                        brush,
                        1.6,
                        &self.stroke_round,
                    );
                }
                TrayMenuIcon::Taskbar => {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - 6.2,
                            top: cy - 5.0,
                            right: cx + 6.2,
                            bottom: cy + 5.0,
                        },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    self.dc_rt.DrawRoundedRectangle(&rr, brush, sw, None);
                    self.dc_rt.DrawLine(
                        Vector2::new(cx - 6.0, cy + 1.8),
                        Vector2::new(cx + 6.0, cy + 1.8),
                        brush,
                        sw,
                        None,
                    );
                }
                TrayMenuIcon::Widgets => {
                    for (ox, oy) in [(-5.8, -5.8), (1.0, -5.8), (-5.8, 1.0), (1.0, 1.0)] {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: cx + ox,
                                top: cy + oy,
                                right: cx + ox + 4.8,
                                bottom: cy + oy + 4.8,
                            },
                            radiusX: 1.2,
                            radiusY: 1.2,
                        };
                        self.dc_rt.DrawRoundedRectangle(&rr, brush, 1.3, None);
                    }
                }
                TrayMenuIcon::Lock => {
                    let body = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx - 4.8,
                            top: cy - 0.8,
                            right: cx + 4.8,
                            bottom: cy + 5.6,
                        },
                        radiusX: 1.5,
                        radiusY: 1.5,
                    };
                    self.dc_rt.DrawRoundedRectangle(&body, brush, sw, None);
                    self.draw_polyline(
                        &[
                            (cx - 2.8, cy - 0.8),
                            (cx - 2.8, cy - 4.2),
                            (cx - 1.4, cy - 5.6),
                            (cx + 1.4, cy - 5.6),
                            (cx + 2.8, cy - 4.2),
                            (cx + 2.8, cy - 0.8),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::Gauge => {
                    let ring = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy + 0.5),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    self.dc_rt.DrawEllipse(&ring, brush, sw, None);
                    self.dc_rt.DrawLine(
                        Vector2::new(cx, cy + 0.5),
                        Vector2::new(cx + 3.4, cy - 2.8),
                        brush,
                        1.5,
                        &self.stroke_round,
                    );
                }
                TrayMenuIcon::Globe => {
                    let ring = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 6.0,
                        radiusY: 6.0,
                    };
                    let inner = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 2.8,
                        radiusY: 6.0,
                    };
                    self.dc_rt.DrawEllipse(&ring, brush, 1.3, None);
                    self.dc_rt.DrawEllipse(&inner, brush, 1.1, None);
                    self.dc_rt.DrawLine(
                        Vector2::new(cx - 5.8, cy),
                        Vector2::new(cx + 5.8, cy),
                        brush,
                        1.1,
                        None,
                    );
                }
                TrayMenuIcon::Refresh | TrayMenuIcon::Reset => {
                    let ring = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 5.4,
                        radiusY: 5.4,
                    };
                    self.dc_rt.DrawEllipse(&ring, brush, sw, None);
                    self.draw_polyline(
                        &[
                            (cx + 2.5, cy - 5.8),
                            (cx + 5.6, cy - 5.4),
                            (cx + 5.2, cy - 2.2),
                        ],
                        brush,
                        sw,
                    );
                }
                TrayMenuIcon::Settings => {
                    let outer = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 5.5,
                        radiusY: 5.5,
                    };
                    let inner = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 2.2,
                        radiusY: 2.2,
                    };
                    self.dc_rt.DrawEllipse(&outer, brush, 1.35, None);
                    self.dc_rt.DrawEllipse(&inner, brush, 1.35, None);
                    for &(dx, dy) in &[
                        (0.0, -6.8),
                        (0.0, 6.8),
                        (-6.8, 0.0),
                        (6.8, 0.0),
                    ] {
                        self.dc_rt.DrawLine(
                            Vector2::new(cx + dx * 0.78, cy + dy * 0.78),
                            Vector2::new(cx + dx, cy + dy),
                            brush,
                            1.5,
                            &self.stroke_round,
                        );
                    }
                }
                TrayMenuIcon::Power => {
                    let ring = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy + 0.6),
                        radiusX: 5.4,
                        radiusY: 5.4,
                    };
                    self.dc_rt.DrawEllipse(&ring, brush, sw, None);
                    self.dc_rt.DrawLine(
                        Vector2::new(cx, cy - 6.2),
                        Vector2::new(cx, cy + 0.2),
                        brush,
                        1.6,
                        &self.stroke_round,
                    );
                }
                TrayMenuIcon::EyeOff => {
                    let eye = D2D1_ELLIPSE {
                        point: Vector2::new(cx, cy),
                        radiusX: 6.0,
                        radiusY: 3.4,
                    };
                    self.dc_rt.DrawEllipse(&eye, brush, 1.3, None);
                    self.dc_rt.DrawLine(
                        Vector2::new(cx - 5.5, cy - 5.0),
                        Vector2::new(cx + 5.5, cy + 5.0),
                        brush,
                        sw,
                        &self.stroke_round,
                    );
                }
            }
        }
    }
}

// ============================================================================
// DWM Acrylic Backdrop & 32-bit DIB Helper
// ============================================================================

#[repr(C)]
struct DwmMargins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

/// Applies Win11 native Dark Acrylic transient backdrop (`DWMSBT_TRANSIENTWINDOW`) + rounded
/// corners (`DWMWCP_ROUND`), with automatic SWCA Acrylic fallback on Win10 / older Win11.
/// Returns `true` when an OS translucent backdrop was successfully enabled.
fn apply_fluent_acrylic_backdrop(hwnd: HWND) -> bool {
    windows_core::link!("dwmapi.dll" "system" fn DwmExtendFrameIntoClientArea(
        hwnd: HWND,
        pmarinset: *const DwmMargins
    ) -> HRESULT);

    unsafe {
        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        let corner: u32 = DWMWCP_ROUND_VAL;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_WINDOW_CORNER_PREFERENCE_ID as i32),
            (&raw const corner).cast::<c_void>(),
            size_of::<u32>() as u32,
        );

        let margins = DwmMargins {
            left: -1,
            right: -1,
            top: -1,
            bottom: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let backdrop: u32 = DWMSBT_TRANSIENTWINDOW_VAL;
        let ok = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE_ID as i32),
            (&raw const backdrop).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
        .is_ok();
        if ok {
            return true;
        }

        // Win10 / Win11 21H2 fallback: SWCA ACCENT_ENABLE_ACRYLICBLURBEHIND (state = 4)
        if let Ok(user32) = GetModuleHandleW(w!("user32.dll"))
            && let Some(proc_fn) = GetProcAddress(user32, windows_core::s!("SetWindowCompositionAttribute"))
        {
            type SwcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;
            let swca: SwcaFn = std::mem::transmute(proc_fn);
            let mut policy = AccentPolicy {
                accent_state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
                accent_flags: 2,
                gradient_color: 0xCC22_1B18, // ABGR dark obsidian glass
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: 19, // WCA_ACCENT_POLICY
                pv_data: (&raw mut policy).cast::<c_void>(),
                cb_data: size_of::<AccentPolicy>(),
            };
            if swca(hwnd, &mut data) != 0 {
                return true;
            }
        }
    }
    false
}

/// Allocates a 32-bit top-down premultiplied BGRA DIBSection, renders `items` via Direct2D,
/// and invokes `on_dib(mem_dc, pixels_slice)`.
#[allow(clippy::too_many_arguments)]
fn render_menu_into_dib<F>(
    renderer: &MenuD2dRenderer,
    width_px: i32,
    height_px: i32,
    dpi: u32,
    items: &[TrayMenuItem],
    hovered: Option<usize>,
    active_submenu_row: Option<usize>,
    native_backdrop: bool,
    on_dib: F,
) -> Result<(), String>
where
    F: FnOnce(HDC, &[u8]),
{
    let w = width_px.max(1);
    let h = height_px.max(1);
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp: HBITMAP = match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !b.is_invalid() && !bits.is_null() => b,
            Ok(_) => {
                let _ = DeleteDC(mem_dc);
                return Err("CreateDIBSection returned null bitmap".to_string());
            }
            Err(e) => {
                let _ = DeleteDC(mem_dc);
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };

        let old: HGDIOBJ = SelectObject(mem_dc, HGDIOBJ(hbmp.0));
        let res = renderer.render_to_dc(
            mem_dc,
            w,
            h,
            dpi,
            items,
            hovered,
            active_submenu_row,
            native_backdrop,
        );
        if res.is_ok() {
            let byte_len = (w as usize) * (h as usize) * 4;
            let pixels = std::slice::from_raw_parts(bits as *const u8, byte_len);
            on_dib(mem_dc, pixels);
        }
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        let _ = DeleteDC(mem_dc);
        res
    }
}

// ============================================================================
// Thread-Local STA Popup State & Win32 Window Procedure
// ============================================================================

struct PopupWindowState {
    hwnd: HWND,
    native_backdrop: bool,
    visible: bool,
    dpi: u32,
    width_px: i32,
    height_px: i32,
    items: Vec<TrayMenuItem>,
    hovered: Option<usize>,
    tracking_leave: bool,
}

impl PopupWindowState {
    fn new(hwnd: HWND, native_backdrop: bool) -> Self {
        Self {
            hwnd,
            native_backdrop,
            visible: false,
            dpi: 96,
            width_px: 288,
            height_px: 300,
            items: Vec::new(),
            hovered: None,
            tracking_leave: false,
        }
    }
}

struct TrayMenuRuntime {
    renderer: Option<MenuD2dRenderer>,
    main: Option<PopupWindowState>,
    sub: Option<PopupWindowState>,
    active_submenu_row: Option<usize>,
    monitor_rect: RECT,
    pending_actions: Vec<TrayAction>,
}

impl Default for TrayMenuRuntime {
    fn default() -> Self {
        Self {
            renderer: None,
            main: None,
            sub: None,
            active_submenu_row: None,
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            pending_actions: Vec::new(),
        }
    }
}

thread_local! {
    static TRAY_MENU_RT: RefCell<TrayMenuRuntime> = RefCell::new(TrayMenuRuntime::default());
}

static CLASS_REGISTERED: OnceLock<Result<(), u32>> = OnceLock::new();

fn ensure_tray_menu_class() -> Result<(), String> {
    let res = CLASS_REGISTERED.get_or_init(|| unsafe {
        let hinstance = GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(tray_menu_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: w!("SoraAuraTrayMenu"),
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
    res.map_err(|code| format!("RegisterClassExW(SoraAuraTrayMenu) failed (code {code})"))
}

fn create_popup_hwnd(title: PCWSTR) -> Result<(HWND, bool), String> {
    ensure_tray_menu_class()?;
    let hinstance = unsafe {
        GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("SoraAuraTrayMenu"),
            title,
            WS_POPUP | WS_CLIPSIBLINGS,
            0,
            0,
            288,
            300,
            None,
            None,
            Some(hinstance),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW(SoraAuraTrayMenu) failed: {e}"))?;

    let native_backdrop = apply_fluent_acrylic_backdrop(hwnd);
    Ok((hwnd, native_backdrop))
}

fn query_monitor_and_dpi(x: i32, y: i32) -> (RECT, u32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let rect = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let dpi = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
            && dpi_x >= 96
        {
            dpi_x
        } else {
            96
        };
        (rect, dpi)
    }
}

fn hide_all_popups_locked(rt: &mut TrayMenuRuntime) {
    rt.active_submenu_row = None;
    if let Some(sub) = rt.sub.as_mut() {
        sub.visible = false;
        sub.hovered = None;
        sub.tracking_leave = false;
        unsafe {
            let _ = ShowWindow(sub.hwnd, SW_HIDE);
        }
    }
    if let Some(main) = rt.main.as_mut() {
        main.visible = false;
        main.hovered = None;
        main.tracking_leave = false;
        unsafe {
            let _ = ShowWindow(main.hwnd, SW_HIDE);
        }
    }
}

fn close_submenu_locked(rt: &mut TrayMenuRuntime) {
    rt.active_submenu_row = None;
    if let Some(sub) = rt.sub.as_mut()
        && sub.visible
    {
        sub.visible = false;
        sub.hovered = None;
        sub.tracking_leave = false;
        unsafe {
            let _ = ShowWindow(sub.hwnd, SW_HIDE);
        }
    }
    if let Some(main) = rt.main.as_ref() {
        unsafe {
            let _ = InvalidateRect(Some(main.hwnd), None, false);
        }
    }
}

fn open_submenu_for_row_locked(rt: &mut TrayMenuRuntime, row_idx: usize) {
    let (sub_items, parent_hwnd, dpi, row_top_dip) = {
        let Some(main) = rt.main.as_ref() else {
            return;
        };
        let Some(TrayMenuItem::Submenu { items, .. }) = main.items.get(row_idx) else {
            close_submenu_locked(rt);
            return;
        };
        let Some((top_dip, _)) = row_bounds_dip(&main.items, row_idx) else {
            return;
        };
        (items.clone(), main.hwnd, main.dpi, top_dip)
    };

    if rt.sub.is_none() {
        match create_popup_hwnd(w!("SoraAuraTraySubmenu")) {
            Ok((hwnd, native)) => rt.sub = Some(PopupWindowState::new(hwnd, native)),
            Err(err) => {
                tracing::warn!(error = %err, "failed to create SoraAuraTraySubmenu");
                return;
            }
        }
    }

    let mut parent_rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(parent_hwnd, &mut parent_rect);
    }

    let scale = (dpi.max(96) as f32) / 96.0;
    let sub_w_px = (SUBMENU_WIDTH_DIP * scale).round() as i32;
    let sub_h_px = (measure_menu_height_dip(&sub_items) * scale).round() as i32;
    let row_top_px = parent_rect.top + (row_top_dip * scale).round() as i32;
    let (sx, sy) = place_submenu_popup(parent_rect, row_top_px, sub_w_px, sub_h_px, rt.monitor_rect);

    rt.active_submenu_row = Some(row_idx);
    if let Some(sub) = rt.sub.as_mut() {
        sub.items = sub_items;
        sub.dpi = dpi;
        sub.width_px = sub_w_px;
        sub.height_px = sub_h_px;
        sub.hovered = None;
        sub.visible = true;
        unsafe {
            let _ = SetWindowPos(
                sub.hwnd,
                None,
                sx,
                sy,
                sub_w_px,
                sub_h_px,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(sub.hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(sub.hwnd), None, false);
        }
    }
    unsafe {
        let _ = InvalidateRect(Some(parent_hwnd), None, false);
    }
}

unsafe extern "system" fn tray_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            TRAY_MENU_RT.with(|cell| {
                let Ok(mut rt) = cell.try_borrow_mut() else {
                    return;
                };
                if rt.renderer.is_none() {
                    rt.renderer = MenuD2dRenderer::create().ok();
                }
                let is_main = rt.main.as_ref().is_some_and(|m| m.hwnd == hwnd);
                let is_sub = rt.sub.as_ref().is_some_and(|s| s.hwnd == hwnd);
                let active_sub_row = if is_main { rt.active_submenu_row } else { None };
                let Some(renderer) = rt.renderer.as_ref() else {
                    return;
                };
                let popup = if is_main {
                    rt.main.as_ref()
                } else if is_sub {
                    rt.sub.as_ref()
                } else {
                    None
                };
                if let Some(p) = popup {
                    let _ = render_menu_into_dib(
                        renderer,
                        p.width_px,
                        p.height_px,
                        p.dpi,
                        &p.items,
                        p.hovered,
                        active_sub_row,
                        p.native_backdrop,
                        |mem_dc, _| unsafe {
                            let _ = BitBlt(hdc, 0, 0, p.width_px, p.height_px, Some(mem_dc), 0, 0, SRCCOPY);
                        },
                    );
                }
            });
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            TRAY_MENU_RT.with(|cell| {
                let Ok(mut rt) = cell.try_borrow_mut() else {
                    return;
                };
                let is_main = rt.main.as_ref().is_some_and(|m| m.hwnd == hwnd);
                let is_sub = rt.sub.as_ref().is_some_and(|s| s.hwnd == hwnd);
                if !is_main && !is_sub {
                    return;
                }

                let mut open_sub_idx: Option<usize> = None;
                let mut should_close_sub = false;
                let mut needs_repaint = false;

                if is_main {
                    if let Some(m) = rt.main.as_mut() {
                        if !m.tracking_leave {
                            let mut tme = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = unsafe { TrackMouseEvent(&mut tme) };
                            m.tracking_leave = true;
                        }
                        let scale = (m.dpi.max(96) as f32) / 96.0;
                        let hit = hit_test_menu_row(&m.items, y_px / scale);
                        if hit != m.hovered {
                            m.hovered = hit;
                            needs_repaint = true;
                            match hit.and_then(|idx| m.items.get(idx)) {
                                Some(TrayMenuItem::Submenu { .. }) => open_sub_idx = hit,
                                Some(TrayMenuItem::Action { .. }) => should_close_sub = true,
                                _ => {}
                            }
                        }
                    }
                } else if let Some(s) = rt.sub.as_mut() {
                    if !s.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = unsafe { TrackMouseEvent(&mut tme) };
                        s.tracking_leave = true;
                    }
                    let scale = (s.dpi.max(96) as f32) / 96.0;
                    let hit = hit_test_menu_row(&s.items, y_px / scale);
                    if hit != s.hovered {
                        s.hovered = hit;
                        needs_repaint = true;
                    }
                }

                if let Some(idx) = open_sub_idx {
                    open_submenu_for_row_locked(&mut rt, idx);
                } else if should_close_sub {
                    close_submenu_locked(&mut rt);
                }
                if needs_repaint {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            TRAY_MENU_RT.with(|cell| {
                let Ok(mut rt) = cell.try_borrow_mut() else {
                    return;
                };
                if let Some(m) = rt.main.as_mut().filter(|m| m.hwnd == hwnd) {
                    m.tracking_leave = false;
                    m.hovered = None;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                } else if let Some(s) = rt.sub.as_mut().filter(|s| s.hwnd == hwnd) {
                    s.tracking_leave = false;
                    s.hovered = None;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            TRAY_MENU_RT.with(|cell| {
                let Ok(mut rt) = cell.try_borrow_mut() else {
                    return;
                };
                let is_main = rt.main.as_ref().is_some_and(|m| m.hwnd == hwnd);
                let is_sub = rt.sub.as_ref().is_some_and(|s| s.hwnd == hwnd);
                let chosen = if is_main {
                    rt.main.as_ref().and_then(|m| {
                        let scale = (m.dpi.max(96) as f32) / 96.0;
                        let idx = hit_test_menu_row(&m.items, y_px / scale)?;
                        Some((idx, m.items.get(idx)?.clone()))
                    })
                } else if is_sub {
                    rt.sub.as_ref().and_then(|s| {
                        let scale = (s.dpi.max(96) as f32) / 96.0;
                        let idx = hit_test_menu_row(&s.items, y_px / scale)?;
                        Some((idx, s.items.get(idx)?.clone()))
                    })
                } else {
                    None
                };

                if let Some((idx, item)) = chosen {
                    match item {
                        TrayMenuItem::Action {
                            action,
                            enabled: true,
                            ..
                        } => {
                            rt.pending_actions.push(action);
                            hide_all_popups_locked(&mut rt);
                        }
                        TrayMenuItem::Submenu { .. } if is_main => {
                            open_submenu_for_row_locked(&mut rt, idx);
                        }
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            TRAY_MENU_RT.with(|cell| {
                let Ok(mut rt) = cell.try_borrow_mut() else {
                    return;
                };
                if vk == VK_ESCAPE.0 {
                    hide_all_popups_locked(&mut rt);
                    return;
                }
                let sub_open = rt.sub.as_ref().is_some_and(|s| s.visible);
                if vk == VK_LEFT.0 && sub_open {
                    close_submenu_locked(&mut rt);
                    return;
                }
                if vk == VK_UP.0 || vk == VK_DOWN.0 {
                    let delta = if vk == VK_DOWN.0 { 1 } else { -1 };
                    if sub_open {
                        if let Some(s) = rt.sub.as_mut() {
                            s.hovered = next_interactive_row(&s.items, s.hovered, delta);
                            unsafe {
                                let _ = InvalidateRect(Some(s.hwnd), None, false);
                            }
                        }
                    } else if let Some(m) = rt.main.as_mut() {
                        m.hovered = next_interactive_row(&m.items, m.hovered, delta);
                        unsafe {
                            let _ = InvalidateRect(Some(m.hwnd), None, false);
                        }
                    }
                    return;
                }
                if vk == VK_RIGHT.0 && !sub_open {
                    let sub_row = rt.main.as_ref().and_then(|m| {
                        let idx = m.hovered?;
                        matches!(m.items.get(idx), Some(TrayMenuItem::Submenu { .. }))
                            .then_some(idx)
                    });
                    if let Some(idx) = sub_row {
                        open_submenu_for_row_locked(&mut rt, idx);
                    }
                    return;
                }
                if vk == VK_RETURN.0 {
                    if sub_open {
                        let action = rt.sub.as_ref().and_then(|s| {
                            let idx = s.hovered?;
                            match s.items.get(idx) {
                                Some(TrayMenuItem::Action {
                                    action,
                                    enabled: true,
                                    ..
                                }) => Some(*action),
                                _ => None,
                            }
                        });
                        if let Some(act) = action {
                            rt.pending_actions.push(act);
                            hide_all_popups_locked(&mut rt);
                        }
                    } else {
                        let choice = rt.main.as_ref().and_then(|m| {
                            let idx = m.hovered?;
                            Some((idx, m.items.get(idx)?.clone()))
                        });
                        if let Some((idx, item)) = choice {
                            match item {
                                TrayMenuItem::Action {
                                    action,
                                    enabled: true,
                                    ..
                                } => {
                                    rt.pending_actions.push(action);
                                    hide_all_popups_locked(&mut rt);
                                }
                                TrayMenuItem::Submenu { .. } => {
                                    open_submenu_for_row_locked(&mut rt, idx);
                                }
                                _ => {}
                            }
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let other = HWND(lparam.0 as *mut c_void);
                TRAY_MENU_RT.with(|cell| {
                    // Win32 dispatches WM_ACTIVATE synchronously inside ShowWindow/SetForegroundWindow;
                    // try_borrow_mut avoids re-entrancy panics while show_at/hide mutates state.
                    let Ok(mut rt) = cell.try_borrow_mut() else {
                        return;
                    };
                    let is_ours = rt.main.as_ref().is_some_and(|m| m.hwnd == other)
                        || rt.sub.as_ref().is_some_and(|s| s.hwnd == other);
                    if !is_ours {
                        hide_all_popups_locked(&mut rt);
                    }
                });
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ============================================================================
// Public Controller Owned by `DaemonTray`
// ============================================================================

/// Controller for the Win11 Fluent Acrylic System Tray Popup Menu.
pub struct FluentTrayMenu;

impl FluentTrayMenu {
    pub fn new() -> Self {
        Self
    }

    /// Shows (or refreshes) the Fluent Acrylic tray popup anchored at screen coordinates `(x, y)`.
    pub fn show_at(&self, anchor_x: i32, anchor_y: i32, snap: &TrayMenuStateSnapshot) {
        let items = build_fluent_tray_menu_items(snap);
        let (mon_rect, mut dpi) = query_monitor_and_dpi(anchor_x, anchor_y);

        // Perform all Win32 ShowWindow/SetForegroundWindow calls AFTER releasing the RefCell borrow
        // so synchronous WM_ACTIVATE/WM_PAINT re-entrancy can never conflict with our mutable borrow.
        let mut sub_to_hide: Option<HWND> = None;
        let mut show_plan: Option<(HWND, i32, i32, i32, i32)> = None;

        TRAY_MENU_RT.with(|cell| {
            let Ok(mut rt) = cell.try_borrow_mut() else {
                return;
            };
            if let Some(sub) = rt.sub.as_mut()
                && sub.visible
            {
                sub.visible = false;
                sub.hovered = None;
                sub.tracking_leave = false;
                sub_to_hide = Some(sub.hwnd);
            }
            rt.active_submenu_row = None;

            if rt.main.is_none() {
                match create_popup_hwnd(w!("Sora Aura Menu")) {
                    Ok((hwnd, native)) => rt.main = Some(PopupWindowState::new(hwnd, native)),
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to create SoraAuraTrayMenu window");
                        return;
                    }
                }
            }

            rt.monitor_rect = mon_rect;
            if let Some(main) = rt.main.as_mut() {
                let win_dpi = unsafe { GetDpiForWindow(main.hwnd) };
                if win_dpi >= 96 {
                    dpi = win_dpi;
                }
                let scale = (dpi.max(96) as f32) / 96.0;
                let w_px = (MAIN_MENU_WIDTH_DIP * scale).round() as i32;
                let h_px = (measure_menu_height_dip(&items) * scale).round() as i32;
                let (x, y) = place_main_popup(anchor_x, anchor_y, w_px, h_px, mon_rect);

                main.items = items;
                main.dpi = dpi;
                main.width_px = w_px;
                main.height_px = h_px;
                main.hovered = None;
                main.visible = true;
                show_plan = Some((main.hwnd, x, y, w_px, h_px));
            }
        });

        if let Some(sub_hwnd) = sub_to_hide {
            unsafe {
                let _ = ShowWindow(sub_hwnd, SW_HIDE);
            }
        }
        if let Some((hwnd, x, y, w_px, h_px)) = show_plan {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    w_px,
                    h_px,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    /// Hides both main and submenu popups if visible.
    pub fn hide(&self) {
        let mut to_hide: [Option<HWND>; 2] = [None, None];
        TRAY_MENU_RT.with(|cell| {
            let Ok(mut rt) = cell.try_borrow_mut() else {
                return;
            };
            if let Some(sub) = rt.sub.as_mut()
                && sub.visible
            {
                sub.visible = false;
                sub.hovered = None;
                sub.tracking_leave = false;
                to_hide[0] = Some(sub.hwnd);
            }
            rt.active_submenu_row = None;
            if let Some(main) = rt.main.as_mut()
                && main.visible
            {
                main.visible = false;
                main.hovered = None;
                main.tracking_leave = false;
                to_hide[1] = Some(main.hwnd);
            }
        });
        for hwnd in to_hide.into_iter().flatten() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    /// Drains any [`TrayAction`] clicked in the Fluent tray popup.
    pub fn poll_actions(&self) -> Vec<TrayAction> {
        TRAY_MENU_RT.with(|cell| {
            cell.try_borrow_mut()
                .map(|mut rt| std::mem::take(&mut rt.pending_actions))
                .unwrap_or_default()
        })
    }
}

impl Drop for FluentTrayMenu {
    fn drop(&mut self) {
        let mut hwnds: [Option<HWND>; 2] = [None, None];
        TRAY_MENU_RT.with(|cell| {
            if let Ok(mut rt) = cell.try_borrow_mut() {
                hwnds[0] = rt.sub.take().map(|s| s.hwnd);
                hwnds[1] = rt.main.take().map(|m| m.hwnd);
                rt.active_submenu_row = None;
                rt.renderer = None;
            }
        });
        for hwnd in hwnds.into_iter().flatten() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

#[allow(dead_code)]
const _UNUSED_COLORREF_KEEP: COLORREF = COLORREF(0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reentrant_tray_menu_rt_try_borrow_mut_never_panics() {
        TRAY_MENU_RT.with(|cell| {
            let _outer = cell.borrow_mut();
            // Simulate synchronous WM_ACTIVATE re-entry while outer borrow is held.
            assert!(cell.try_borrow_mut().is_err());
        });
    }

    #[test]
    fn fluent_tray_menu_builds_bilingual_items_with_live_state() {
        let mut snap = TrayMenuStateSnapshot {
            status_header: "Sora Aura · shorekeeper · 194.1 MB".to_string(),
            lang: UiLanguage::Vietnamese,
            global_paused: true,
            global_muted: true,
            has_active_playlist: false,
            widgets_locked: true,
            taskbar_enabled: true,
            taskbar_style: TaskbarStyle::Acrylic,
            fps_cap: 60,
        };
        let vi_items = build_fluent_tray_menu_items(&snap);
        assert!(matches!(vi_items[0], TrayMenuItem::Header { .. }));
        assert!(vi_items.iter().any(|i| matches!(
            i,
            TrayMenuItem::Action { label, checked: true, action: TrayAction::TogglePause, .. }
            if label == "Tiếp tục tất cả"
        )));
        assert!(vi_items.iter().any(|i| matches!(
            i,
            TrayMenuItem::Action { enabled: false, action: TrayAction::NextWallpaper, .. }
        )));
        assert!(vi_items.iter().any(|i| matches!(
            i,
            TrayMenuItem::Submenu { label, items, .. }
            if label == "Thanh tác vụ" && items.iter().any(|s| matches!(
                s,
                TrayMenuItem::Action { checked: true, radio: true, action: TrayAction::SetTaskbarStyle(TaskbarStyle::Acrylic), .. }
            ))
        )));

        snap.lang = UiLanguage::English;
        snap.global_paused = false;
        let en_items = build_fluent_tray_menu_items(&snap);
        assert!(en_items.iter().any(|i| matches!(
            i,
            TrayMenuItem::Action { label, checked: false, action: TrayAction::TogglePause, .. }
            if label == "Pause All"
        )));
        assert!(en_items.iter().any(|i| matches!(
            i,
            TrayMenuItem::Submenu { label, .. } if label == "Taskbar"
        )));
    }

    #[test]
    fn layout_hit_testing_and_screen_clamping_work_accurately() {
        let items = build_fluent_tray_menu_items(&TrayMenuStateSnapshot::default());
        let h = measure_menu_height_dip(&items);
        assert!(h > 300.0 && h < 600.0, "unexpected menu height: {h}");

        // Header row (idx 0) is non-interactive
        assert_eq!(hit_test_menu_row(&items, PAD_Y_DIP + 10.0), None);
        // Primary action row (idx 1 = Open Sora Aura) is interactive
        assert_eq!(
            hit_test_menu_row(&items, PAD_Y_DIP + ROW_HEIGHT_DIP + 10.0),
            Some(1)
        );

        let mon = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // Bottom-right tray anchor clamps cleanly inside monitor
        let (x, y) = place_main_popup(1890, 1060, 288, 450, mon);
        assert!(x >= 8 && x + 288 <= 1912);
        assert!(y >= 8 && y + 450 <= 1072);

        // Submenu opens to the LEFT when parent is near right monitor edge
        let parent = RECT {
            left: 1620,
            top: 600,
            right: 1908,
            bottom: 1050,
        };
        let (sx, sy) = place_submenu_popup(parent, 760, 228, 240, mon);
        assert!(sx + 228 <= parent.left, "submenu should flip left of parent");
        assert!(sy >= 8 && sy + 240 <= 1072);
    }

    #[test]
    fn direct2d_offscreen_renders_fluent_main_and_submenu_at_125_dpi() {
        let renderer = MenuD2dRenderer::create().expect("Direct2D/DirectWrite init");
        let items = build_fluent_tray_menu_items(&TrayMenuStateSnapshot::default());
        let dpi = 120u32; // 125% DPI
        let scale = 1.25f32;
        let w_px = (MAIN_MENU_WIDTH_DIP * scale).round() as i32;
        let h_px = (measure_menu_height_dip(&items) * scale).round() as i32;

        let mut non_zero_alpha = 0usize;
        render_menu_into_dib(&renderer, w_px, h_px, dpi, &items, Some(1), Some(6), true, |_, px| {
            non_zero_alpha = px.as_chunks::<4>().0.iter().filter(|c| c[3] > 0).count();
        })
        .expect("offscreen main menu render");
        assert!(non_zero_alpha > 1000, "rendered menu must have visible pixels");

        // Also render Taskbar submenu
        let sub_items = match &items[6] {
            TrayMenuItem::Submenu { items, .. } => items.clone(),
            other => panic!("expected Taskbar submenu at index 6, got {other:?}"),
        };
        let sub_w = (SUBMENU_WIDTH_DIP * scale).round() as i32;
        let sub_h = (measure_menu_height_dip(&sub_items) * scale).round() as i32;
        let mut sub_alpha = 0usize;
        render_menu_into_dib(&renderer, sub_w, sub_h, dpi, &sub_items, Some(0), None, false, |_, px| {
            sub_alpha = px.as_chunks::<4>().0.iter().filter(|c| c[3] > 0).count();
        })
        .expect("offscreen submenu render");
        assert!(sub_alpha > 500, "rendered submenu must have visible pixels");
    }
}
