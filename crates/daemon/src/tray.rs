//! Native Win32 System Tray quick menu (`S08`) powered by `tray-icon 0.28` + custom
//! Win11 Fluent Acrylic Direct2D popup ([`crate::tray_menu::FluentTrayMenu`]).
//!
//! Runs inside `SoraAuraDaemon.exe` so daily playback/taskbar/widget/performance controls
//! remain available with `0.0 MB` UI RAM when `SoraAura.exe` is closed.

use rwe_core::APP_VERSION;
use rwe_core::model::{DaemonTelemetry, MonitorRuntimeState, PauseReason, TaskbarStyle, UiLanguage};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::telemetry::bytes_to_mb;
use crate::tray_menu::{FluentTrayMenu, TrayMenuStateSnapshot};

/// Actions emitted by user interactions with the System Tray icon or Fluent Acrylic menu (`S08`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenLibrary,
    OpenSettings,
    TogglePause,
    ToggleMute,
    NextWallpaper,
    ToggleLockWidgets,
    ToggleTaskbarEnabled,
    SetTaskbarStyle(TaskbarStyle),
    RestoreStockTaskbar,
    ApplyWidgetPreset(&'static str),
    TurnAllWidgetsOff,
    SetFpsCap(u32),
    SetLanguage(UiLanguage),
    ReloadDesktopAttachment,
    Quit,
}

/// Stable Windows tray icon identity GUID (allows Windows to remember taskbar pin preference).
const TRAY_ICON_GUID: u128 = 0x5A7E_9B21_4C1D_4F8A_91B3_8E22_C07D_1101;

/// Base Win32 system tray tooltip branding.
const TRAY_TOOLTIP_TITLE: &str = "Sora Aura";

#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
struct TrayLabels {
    open_app: &'static str,
    pause_all: &'static str,
    resume_all: &'static str,
    mute_audio: &'static str,
    unmute_audio: &'static str,
    next_wallpaper: &'static str,
    lock_widgets: &'static str,
    reload_desktop: &'static str,
    settings: &'static str,
    quit: &'static str,
}

#[cfg(test)]
const fn tray_labels(lang: UiLanguage) -> TrayLabels {
    match lang {
        UiLanguage::Vietnamese => TrayLabels {
            open_app: "Mở Sora Aura",
            pause_all: "Tạm dừng tất cả",
            resume_all: "Tiếp tục tất cả",
            mute_audio: "Tắt tiếng",
            unmute_audio: "Bật tiếng",
            next_wallpaper: "Hình nền tiếp theo",
            lock_widgets: "Khóa bố cục tiện ích",
            reload_desktop: "Tải lại gắn màn hình",
            settings: "Cài đặt...",
            quit: "Thoát Sora Aura",
        },
        UiLanguage::English => TrayLabels {
            open_app: "Open Sora Aura",
            pause_all: "Pause All",
            resume_all: "Resume All",
            mute_audio: "Mute Audio",
            unmute_audio: "Unmute Audio",
            next_wallpaper: "Next Wallpaper",
            lock_widgets: "Lock Widget Layout",
            reload_desktop: "Reload Desktop Attachment",
            settings: "Settings...",
            quit: "Quit Sora Aura",
        },
    }
}

/// Embedded 32x32 RGBA Sora Aura brand logo PNG for the Win32 system tray icon.
const EMBEDDED_SORA_AURA_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/sora_aura_32.png");

/// Decodes the embedded Sora Aura 32x32 PNG logo into `(rgba, width, height)` for `tray-icon`.
pub fn decode_embedded_tray_icon_rgba() -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory(EMBEDDED_SORA_AURA_ICON_PNG)
        .map_err(|e| format!("failed to decode embedded sora_aura_32.png: {e}"))?
        .into_rgba8();
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return Err("embedded sora_aura_32.png decoded to zero dimensions".to_string());
    }
    Ok((img.into_raw(), width, height))
}

/// Sora Aura (Blue & Black) palette colors for the fallback programmatic 32x32 RGBA tray icon.
const RGBA_TRANSPARENT: [u8; 4] = [0, 0, 0, 0];
const RGBA_OBSIDIAN_BG: [u8; 4] = [0x0A, 0x0E, 0x17, 0xFF]; // #0A0E17 Obsidian
const RGBA_FRAME_DARK: [u8; 4] = [0x00, 0x17, 0x4B, 0xFF]; // #00174B Deep Navy
const RGBA_FRAME_COBALT: [u8; 4] = [0x00, 0x3E, 0xA8, 0xFF]; // #003EA8 Cobalt Frame
const RGBA_ELECTRIC_BLUE: [u8; 4] = [0x29, 0x6C, 0xFF, 0xFF]; // #296CFF Electric Blue
const RGBA_SKY_PULSE: [u8; 4] = [0x2D, 0xB7, 0xF2, 0xFF]; // #2DB7F2 Sky Pulse
const RGBA_ICE_CYAN: [u8; 4] = [0x8C, 0xE7, 0xFF, 0xFF]; // #8CE7FF Ice Cyan

fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let mix = |ca: u8, cb: u8| -> u8 {
        ((f32::from(ca) + (f32::from(cb) - f32::from(ca)) * t).round()).clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2]), 0xFF]
}

/// Generates a fallback 32x32 RGBA Sora Aura (Blue & Black) geometric tray icon:
/// `#0A0E17` Obsidian rounded tile, `#00174B`/`#003EA8` display frame, `#296CFF` -> `#2DB7F2`
/// diagonal blue accent ribbon, and an `#8CE7FF` Ice Cyan highlight dot.
pub fn generate_obsidian_icon_rgba() -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let mut buf = vec![0u8; W * H * 4];

    let mut set_px = |x: usize, y: usize, rgba: [u8; 4]| {
        if x < W && y < H {
            let idx = (y * W + x) * 4;
            buf[idx..idx + 4].copy_from_slice(&rgba);
        }
    };

    // 1. Rounded Obsidian tile (#0A0E17) with crisp 1px Cobalt/Deep Navy outer frame.
    for y in 0..H {
        for x in 0..W {
            let corner_cut = (x < 3 && y < 3 && (x + y) < 3)
                || (x >= W - 3 && y < 3 && ((W - 1 - x) + y) < 3)
                || (x < 3 && y >= H - 3 && (x + (H - 1 - y)) < 3)
                || (x >= W - 3 && y >= H - 3 && ((W - 1 - x) + (H - 1 - y)) < 3);

            if corner_cut {
                set_px(x, y, RGBA_TRANSPARENT);
                continue;
            }

            let is_edge = x == 0
                || y == 0
                || x == W - 1
                || y == H - 1
                || (!(4..W - 4).contains(&x) && !(4..H - 4).contains(&y) && {
                    let dx = x.min(W - 1 - x);
                    let dy = y.min(H - 1 - y);
                    dx + dy == 3
                });

            if is_edge {
                set_px(x, y, RGBA_FRAME_COBALT);
            } else {
                set_px(x, y, RGBA_OBSIDIAN_BG);
            }
        }
    }

    // 2. Geometric monitor bezel (#00174B outer, #003EA8 inner): x in 5..=26, y in 6..=20.
    for y in 6..=20 {
        for x in 5..=26 {
            let on_outer_frame = x == 5 || x == 26 || y == 6 || y == 20;
            let on_inner_frame = x == 6 || x == 25 || y == 7 || y == 19;
            if on_outer_frame {
                set_px(x, y, RGBA_FRAME_DARK);
            } else if on_inner_frame {
                set_px(x, y, RGBA_FRAME_COBALT);
            } else {
                // Diagonal blue accent (#296CFF -> #2DB7F2) sweeping across the viewport.
                let t = (x as f32 - 7.0) / 17.0;
                let diag_y = 16.5 - t * 6.5 + (t * std::f32::consts::PI).sin() * 1.4;
                let dist = (y as f32 - diag_y).abs();
                if dist <= 1.25 {
                    set_px(x, y, lerp_rgba(RGBA_ELECTRIC_BLUE, RGBA_SKY_PULSE, t));
                } else if dist <= 2.35 {
                    set_px(x, y, RGBA_FRAME_DARK);
                }
            }
        }
    }

    // 2b. Crisp 2x2 Ice Cyan (#8CE7FF) highlight dot at the upper-right accent crest.
    for y in 9..=10 {
        for x in 21..=22 {
            set_px(x, y, RGBA_ICE_CYAN);
        }
    }

    // 3. Minimalist monitor neck (x in 14..=17, y in 21..=23) and base (x in 10..=21, y in 24..=25).
    for y in 21..=23 {
        for x in 14..=17 {
            set_px(x, y, RGBA_FRAME_COBALT);
        }
    }
    for y in 24..=25 {
        for x in 10..=21 {
            let t = (x as f32 - 10.0) / 11.0;
            set_px(x, y, lerp_rgba(RGBA_ELECTRIC_BLUE, RGBA_SKY_PULSE, t));
        }
    }

    buf
}

/// Formats the disabled S08 status header string from live daemon telemetry in the active language.
pub fn format_tray_status_header_i18n(telemetry: &DaemonTelemetry, lang: UiLanguage) -> String {
    let ram_mb = bytes_to_mb(telemetry.private_ram_bytes);
    let default_title = match lang {
        UiLanguage::Vietnamese => "Chưa có hình nền",
        UiLanguage::English => "No Active Wallpaper",
    };
    let active_title = telemetry
        .monitors
        .iter()
        .find_map(|m| m.wallpaper_title.as_deref())
        .unwrap_or(default_title);

    let state_label = if telemetry.global_paused {
        match lang {
            UiLanguage::Vietnamese => "Tạm dừng (Thủ công)",
            UiLanguage::English => "Paused (Manual)",
        }
    } else if let Some(paused_mon) = telemetry.monitors.iter().find(|m| {
        matches!(
            m.state,
            MonitorRuntimeState::Paused | MonitorRuntimeState::StoppedFreeMemory
        ) && m.pause_reason != PauseReason::None
    }) {
        match (lang, paused_mon.pause_reason) {
            (UiLanguage::Vietnamese, PauseReason::Manual) => "Tạm dừng (Thủ công)",
            (UiLanguage::Vietnamese, PauseReason::OtherAppFullscreen) => "Tạm dừng (Toàn màn hình)",
            (UiLanguage::Vietnamese, PauseReason::OtherAppMaximized) => "Tạm dừng (Phóng to)",
            (UiLanguage::Vietnamese, PauseReason::OtherAppFocused) => "Tạm dừng (Ứng dụng khác)",
            (UiLanguage::Vietnamese, PauseReason::OtherAppAudio) => "Tắt tiếng (Âm thanh khác)",
            (UiLanguage::Vietnamese, PauseReason::Battery | PauseReason::BatterySaver) => {
                "Tạm dừng (Pin)"
            }
            (UiLanguage::Vietnamese, PauseReason::SleepOrLock) => "Đã dừng (Khóa máy)",
            (UiLanguage::Vietnamese, PauseReason::RdpSession) => "Tạm dừng (RDP)",
            (UiLanguage::Vietnamese, PauseReason::AppRule) => "Tạm dừng (Quy tắc ứng dụng)",
            (UiLanguage::Vietnamese, PauseReason::None) => "Tạm dừng",
            (UiLanguage::English, PauseReason::Manual) => "Paused (Manual)",
            (UiLanguage::English, PauseReason::OtherAppFullscreen) => "Paused (Fullscreen)",
            (UiLanguage::English, PauseReason::OtherAppMaximized) => "Paused (Maximized)",
            (UiLanguage::English, PauseReason::OtherAppFocused) => "Paused (App Focused)",
            (UiLanguage::English, PauseReason::OtherAppAudio) => "Muted (Other Audio)",
            (UiLanguage::English, PauseReason::Battery | PauseReason::BatterySaver) => {
                "Paused (Battery)"
            }
            (UiLanguage::English, PauseReason::SleepOrLock) => "Stopped (Locked)",
            (UiLanguage::English, PauseReason::RdpSession) => "Paused (RDP)",
            (UiLanguage::English, PauseReason::AppRule) => "Paused (App Rule)",
            (UiLanguage::English, PauseReason::None) => "Paused",
        }
    } else if telemetry
        .monitors
        .iter()
        .any(|m| m.state == MonitorRuntimeState::Active)
    {
        match lang {
            UiLanguage::Vietnamese => "Đang phát",
            UiLanguage::English => "Playing",
        }
    } else {
        match lang {
            UiLanguage::Vietnamese => "Nghỉ",
            UiLanguage::English => "Idle",
        }
    };

    format!("Sora Aura v{APP_VERSION} · {active_title} · {ram_mb:.1} MB · {state_label}")
}

/// English compatibility wrapper for [`format_tray_status_header_i18n`].
#[cfg(test)]
pub fn format_tray_status_header(telemetry: &DaemonTelemetry) -> String {
    format_tray_status_header_i18n(telemetry, UiLanguage::English)
}

/// Formats the Win32 hover tooltip for the tray icon (kept compact under Windows 127-char limit).
pub fn format_tray_tooltip_i18n(telemetry: &DaemonTelemetry, lang: UiLanguage) -> String {
    let mut tip = format_tray_status_header_i18n(telemetry, lang);
    if tip.len() > 120 {
        let mut end = 120;
        while !tip.is_char_boundary(end) {
            end -= 1;
        }
        tip.truncate(end);
    }
    tip
}

/// Formats a compact header line for the 288dp Win11 Fluent Acrylic popup menu.
pub fn format_tray_compact_header_i18n(telemetry: &DaemonTelemetry, lang: UiLanguage) -> String {
    let ram_mb = bytes_to_mb(telemetry.private_ram_bytes);
    if let Some(title) = telemetry
        .monitors
        .iter()
        .find_map(|m| m.wallpaper_title.as_deref())
        .filter(|s| !s.trim().is_empty())
    {
        format!("{title} · {ram_mb:.0} MB")
    } else {
        match lang {
            UiLanguage::Vietnamese => format!("Sora Aura v{APP_VERSION} · {ram_mb:.0} MB"),
            UiLanguage::English => format!("Sora Aura v{APP_VERSION} · {ram_mb:.0} MB"),
        }
    }
}

/// Native Win32 system tray icon + custom Win11 Fluent Acrylic popup menu owned by `SoraAuraDaemon`.
pub struct DaemonTray {
    tray_icon: Option<TrayIcon>,
    fluent_menu: FluentTrayMenu,
    snapshot: TrayMenuStateSnapshot,
    last_tooltip: String,
}

impl DaemonTray {
    /// Creates and registers the native Win32 system tray icon and Fluent Acrylic popup controller.
    ///
    /// Must be called on the STA Win32 message-loop thread.
    pub fn new(initial_snapshot: TrayMenuStateSnapshot) -> Result<Self, String> {
        let tray_icon = build_tray_icon(TRAY_TOOLTIP_TITLE)?;
        Ok(Self {
            tray_icon: Some(tray_icon),
            fluent_menu: FluentTrayMenu::new(),
            snapshot: initial_snapshot,
            last_tooltip: TRAY_TOOLTIP_TITLE.to_string(),
        })
    }

    /// Re-registers the system tray icon after an `explorer.exe` restart (`TaskbarCreated`).
    pub fn rebuild_after_taskbar_created(&mut self) -> Result<(), String> {
        self.fluent_menu.hide();
        self.tray_icon = None;
        let tray_icon = build_tray_icon(&self.last_tooltip)?;
        self.tray_icon = Some(tray_icon);
        Ok(())
    }

    /// Synchronizes live daemon state, language, taskbar, widgets, FPS cap, and hover tooltip.
    #[allow(clippy::too_many_arguments)]
    pub fn update_state(
        &mut self,
        telemetry: &DaemonTelemetry,
        has_active_playlist: bool,
        lang: UiLanguage,
        widgets_locked: bool,
        taskbar_enabled: bool,
        taskbar_style: TaskbarStyle,
        fps_cap: u32,
    ) {
        let compact_header = format_tray_compact_header_i18n(telemetry, lang);
        self.snapshot = TrayMenuStateSnapshot {
            status_header: compact_header,
            lang,
            global_paused: telemetry.global_paused,
            global_muted: telemetry.global_muted,
            has_active_playlist,
            widgets_locked,
            taskbar_enabled,
            taskbar_style,
            fps_cap,
        };

        let tooltip = format_tray_tooltip_i18n(telemetry, lang);
        if tooltip != self.last_tooltip {
            if let Some(icon) = &self.tray_icon {
                let _ = icon.set_tooltip(Some(&tooltip));
            }
            self.last_tooltip = tooltip;
        }
    }

    /// Non-blockingly drains pending Fluent popup menu actions and tray icon click events.
    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = self.fluent_menu.poll_actions();

        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            match event {
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } => {
                    self.fluent_menu.show_at(
                        position.x.round() as i32,
                        position.y.round() as i32,
                        &self.snapshot,
                    );
                }
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    self.fluent_menu.hide();
                    actions.push(TrayAction::OpenLibrary);
                }
                _ => {}
            }
        }

        actions
    }
}

fn build_tray_icon(tooltip: &str) -> Result<TrayIcon, String> {
    let (rgba, width, height) = match decode_embedded_tray_icon_rgba() {
        Ok(decoded) => decoded,
        Err(err) => {
            tracing::warn!(error = %err, "falling back to programmatic 32x32 tray icon");
            (generate_obsidian_icon_rgba(), 32, 32)
        }
    };
    let icon = Icon::from_rgba(rgba, width, height)
        .map_err(|e| format!("failed to build {width}x{height} Sora Aura tray icon: {e}"))?;

    TrayIconBuilder::new()
        .with_tooltip(tooltip)
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(false)
        .with_guid(TRAY_ICON_GUID)
        .build()
        .map_err(|e| format!("failed to register Win32 tray icon: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rwe_core::model::MonitorTelemetry;

    #[test]
    fn embedded_sora_aura_tray_logo_decodes_to_valid_32x32_rgba() {
        let (rgba, width, height) = decode_embedded_tray_icon_rgba()
            .expect("embedded sora_aura_32.png must decode cleanly");
        assert_eq!((width, height), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "decoded Sora Aura tray icon must contain visible non-transparent pixels"
        );
        Icon::from_rgba(rgba, width, height)
            .expect("tray_icon::Icon::from_rgba must accept decoded Sora Aura 32x32 RGBA");
    }

    #[test]
    fn programmatic_obsidian_icon_has_exact_32x32_rgba_dimensions_and_palette() {
        let rgba = generate_obsidian_icon_rgba();
        assert_eq!(rgba.len(), 32 * 32 * 4);

        // Corner pixel (0, 0) should be transparent for rounded tile silhouette.
        assert_eq!(&rgba[0..4], &RGBA_TRANSPARENT);

        // Outer monitor bezel pixel (10, 6) should be Deep Navy #00174B; inner (10, 7) Cobalt #003EA8.
        let outer_bezel_idx = (6 * 32 + 10) * 4;
        assert_eq!(&rgba[outer_bezel_idx..outer_bezel_idx + 4], &RGBA_FRAME_DARK);
        let inner_bezel_idx = (7 * 32 + 10) * 4;
        assert_eq!(&rgba[inner_bezel_idx..inner_bezel_idx + 4], &RGBA_FRAME_COBALT);

        // Ice Cyan (#8CE7FF) highlight dot pixel (21, 9).
        let highlight_idx = (9 * 32 + 21) * 4;
        assert_eq!(&rgba[highlight_idx..highlight_idx + 4], &RGBA_ICE_CYAN);

        // Background interior pixel (3, 10) should be Sora Aura Obsidian #0A0E17.
        let bg_idx = (10 * 32 + 3) * 4;
        assert_eq!(&rgba[bg_idx..bg_idx + 4], &RGBA_OBSIDIAN_BG);
    }

    #[test]
    fn tray_tooltip_uses_sora_aura_branding_and_truncates_utf8_safely() {
        let tel = DaemonTelemetry {
            private_ram_bytes: 12 * 1024 * 1024,
            monitors: vec![MonitorTelemetry {
                monitor_key: "mon-1".into(),
                friendly_name: "Primary".into(),
                wallpaper_title: Some("Very Long Sora Aura Wallpaper Title — With Unicode · Segments Repeated Repeated Repeated".into()),
                state: MonitorRuntimeState::Active,
                ..Default::default()
            }],
            ..Default::default()
        };

        let tip = format_tray_tooltip_i18n(&tel, UiLanguage::English);
        assert!(tip.starts_with("Sora Aura"), "{tip}");
        assert!(tip.len() <= 120, "tooltip length was {}", tip.len());

        let tip_vi = format_tray_tooltip_i18n(&tel, UiLanguage::Vietnamese);
        assert!(tip_vi.starts_with("Sora Aura"), "{tip_vi}");
        assert!(tip_vi.len() <= 120, "VI tooltip length was {}", tip_vi.len());
    }

    #[test]
    fn tray_labels_are_bilingual_and_distinct() {
        let vi = tray_labels(UiLanguage::Vietnamese);
        let en = tray_labels(UiLanguage::English);
        assert_eq!(vi.open_app, "Mở Sora Aura");
        assert_eq!(en.open_app, "Open Sora Aura");
        assert_eq!(vi.lock_widgets, "Khóa bố cục tiện ích");
        assert_eq!(en.lock_widgets, "Lock Widget Layout");
        assert_ne!(vi.quit, en.quit);
    }

    #[test]
    fn status_header_reflects_wallpaper_ram_and_pause_reason() {
        let mut tel = DaemonTelemetry {
            private_ram_bytes: 16 * 1024 * 1024,
            global_paused: false,
            monitors: vec![MonitorTelemetry {
                monitor_key: "mon-1".into(),
                friendly_name: "Primary".into(),
                wallpaper_id: Some("bundled-obsidian-waves".into()),
                wallpaper_title: Some("Obsidian Waves".into()),
                backend_label: "wgpu DX12".into(),
                state: MonitorRuntimeState::Active,
                pause_reason: PauseReason::None,
                ..Default::default()
            }],
            ..Default::default()
        };

        let playing = format_tray_status_header(&tel);
        assert!(playing.contains("Obsidian Waves"), "{playing}");
        assert!(playing.contains("16.0 MB"), "{playing}");
        assert!(playing.contains("Playing"), "{playing}");

        tel.monitors[0].state = MonitorRuntimeState::StoppedFreeMemory;
        tel.monitors[0].pause_reason = PauseReason::OtherAppFullscreen;
        let auto_paused = format_tray_status_header(&tel);
        assert!(auto_paused.contains("Paused (Fullscreen)"), "{auto_paused}");

        tel.global_paused = true;
        let manual = format_tray_status_header(&tel);
        assert!(manual.contains("Paused (Manual)"), "{manual}");
    }
}
