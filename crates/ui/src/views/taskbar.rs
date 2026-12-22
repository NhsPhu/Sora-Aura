//! Taskbar & Widgets view (`Nav: Taskbar`):
//! - Section 1: Live `egui::Painter` Taskbar & Telemetry Pill Preview Card with honest OS
//!   architecture badge (`Win11 XAML` / `Win11 Mixed` / `Win10 Classic`) and out-of-process safety note.
//! - Section 2: Taskbar Transparency & Style controls (master toggle, style pills, Sora Aura tint
//!   presets, throttled tint opacity slider, multi-monitor/border toggles, and dynamic rules).
//! - Section 3: Taskbar Telemetry & Quick Utilities Widget controls (master toggle, live readout
//!   pill, anchor pills, throttled offset & opacity sliders, and metric/utility switches).
//!
//! Strictly adheres to `ThemePalette` tokens (zero hardcoded hex literals, zero backdrop blur,
//! 12px cards, 1px borders, 100% AccessKit semantic labels).

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use rwe_core::{
    DaemonTelemetry, SystemMetricsSnapshot, TaskbarArchitecture, TaskbarRuleAppearance,
    TaskbarSettings, TaskbarStyle, TaskbarWidgetAnchor, TaskbarWidgetSettings, TaskbarWidgetStyle,
    UiLanguage,
};

use crate::i18n::{UiText, tr};
use crate::icons::{Icon, paint_icon};
use crate::logic::format_mb;
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::widgets::{
    filter_chip, hairline_divider, paint_gradient_rounded_rect, secondary_button, section_heading,
    status_pill, studio_card, studio_page_header, toggle_switch,
};

/// Preset tint entry derived strictly from Sora Aura `tokens.json` dark palette colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TintPreset {
    pub name: &'static str,
    pub accessible_label: &'static str,
    pub rgb: [u8; 3],
}

/// Returns the 5 canonical Sora Aura Blue & Black tint presets resolved from `StudioTheme`.
pub fn aura_tint_presets(studio: &StudioTheme) -> [TintPreset; 5] {
    let rgb = |c: Color32| {
        let [r, g, b, _] = c.to_array();
        [r, g, b]
    };
    [
        TintPreset {
            name: "Obsidian",
            accessible_label: "Tint Preset: Obsidian",
            rgb: rgb(studio.dark.bg),
        },
        TintPreset {
            name: "Midnight",
            accessible_label: "Tint Preset: Midnight",
            rgb: rgb(studio.dark.accent_subtle),
        },
        TintPreset {
            name: "Royal",
            accessible_label: "Tint Preset: Royal",
            rgb: rgb(studio.dark.accent_royal),
        },
        TintPreset {
            name: "Pure Void",
            accessible_label: "Tint Preset: Pure Void",
            rgb: rgb(studio.dark.surface_sunken),
        },
        TintPreset {
            name: "Sky",
            accessible_label: "Tint Preset: Sky",
            rgb: rgb(studio.dark.accent_sky),
        },
    ]
}

/// Dropdown options for dynamic taskbar rules (`Off` + concrete styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicRuleChoice {
    Off,
    Normal,
    Clear,
    Acrylic,
    Opaque,
    Blur,
}

impl DynamicRuleChoice {
    pub const DROPDOWN_OPTIONS: [Self; 5] = [
        Self::Off,
        Self::Normal,
        Self::Clear,
        Self::Acrylic,
        Self::Opaque,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Normal => "Normal",
            Self::Clear => "Clear",
            Self::Acrylic => "Acrylic",
            Self::Opaque => "Opaque",
            Self::Blur => "Blur",
        }
    }

    pub const fn label_i18n(self, lang: UiLanguage) -> &'static str {
        match lang {
            UiLanguage::English => self.label(),
            UiLanguage::Vietnamese => match self {
                Self::Off => "Tắt",
                Self::Normal => "Mặc định",
                Self::Clear => "Trong suốt",
                Self::Acrylic => "Kính mờ",
                Self::Opaque => "Màu đặc",
                Self::Blur => "Làm mờ",
            },
        }
    }

    pub fn from_appearance(app: Option<TaskbarRuleAppearance>) -> Self {
        match app.map(|a| a.style) {
            None => Self::Off,
            Some(TaskbarStyle::Normal) => Self::Normal,
            Some(TaskbarStyle::Clear) => Self::Clear,
            Some(TaskbarStyle::Acrylic) => Self::Acrylic,
            Some(TaskbarStyle::Opaque) => Self::Opaque,
            Some(TaskbarStyle::Blur) => Self::Blur,
        }
    }

    pub fn to_appearance(
        self,
        existing: Option<TaskbarRuleAppearance>,
        fallback_rgb: [u8; 3],
        default_acrylic_alpha: u8,
    ) -> Option<TaskbarRuleAppearance> {
        let base_rgb = existing
            .map(|a| [a.color_rgba[0], a.color_rgba[1], a.color_rgba[2]])
            .unwrap_or(fallback_rgb);
        let border = existing.is_some_and(|a| a.show_border_line);
        match self {
            Self::Off => None,
            Self::Normal => Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Normal,
                [base_rgb[0], base_rgb[1], base_rgb[2], 0],
                border,
            )),
            Self::Clear => Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Clear,
                [base_rgb[0], base_rgb[1], base_rgb[2], 0],
                border,
            )),
            Self::Acrylic => Some(
                TaskbarRuleAppearance::new(
                    TaskbarStyle::Acrylic,
                    [base_rgb[0], base_rgb[1], base_rgb[2], default_acrylic_alpha.max(1)],
                    border,
                )
                .clamped(),
            ),
            Self::Opaque => Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Opaque,
                [base_rgb[0], base_rgb[1], base_rgb[2], 235],
                border,
            )),
            Self::Blur => Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Blur,
                [base_rgb[0], base_rgb[1], base_rgb[2], 140],
                border,
            )),
        }
    }
}

/// Applies a user-selected desktop taskbar style with sensible initial opacity defaults when
/// switching between transparent and frosted/opaque modes.
pub fn apply_desktop_style_choice(desktop: &mut TaskbarRuleAppearance, style: TaskbarStyle) {
    desktop.style = style;
    match style {
        TaskbarStyle::Clear => {
            desktop.color_rgba[3] = 0;
        }
        TaskbarStyle::Acrylic => {
            if desktop.color_rgba[3] < 24 {
                desktop.color_rgba[3] = 160;
            }
        }
        TaskbarStyle::Blur => {
            if desktop.color_rgba[3] == 0 {
                desktop.color_rgba[3] = 128;
            }
        }
        TaskbarStyle::Opaque => {
            if desktop.color_rgba[3] < 180 {
                desktop.color_rgba[3] = 235;
            }
        }
        TaskbarStyle::Normal => {}
    }
    *desktop = desktop.clamped();
}

pub const fn taskbar_style_label_i18n(style: TaskbarStyle, lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::English => style.display_label(),
        UiLanguage::Vietnamese => match style {
            TaskbarStyle::Clear => "Trong suốt",
            TaskbarStyle::Acrylic => "Kính mờ",
            TaskbarStyle::Blur => "Làm mờ",
            TaskbarStyle::Opaque => "Màu đặc",
            TaskbarStyle::Normal => "Mặc định",
        },
    }
}

pub const fn widget_style_label_i18n(style: TaskbarWidgetStyle, lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::English => style.display_label(),
        UiLanguage::Vietnamese => match style {
            TaskbarWidgetStyle::GlassPill => "Viên kính",
            TaskbarWidgetStyle::MinimalFloating => "Tối giản nổi",
        },
    }
}

pub const fn widget_anchor_label_i18n(
    anchor: TaskbarWidgetAnchor,
    lang: UiLanguage,
) -> &'static str {
    match lang {
        UiLanguage::English => match anchor {
            TaskbarWidgetAnchor::Auto => "Auto",
            TaskbarWidgetAnchor::Left => "Left",
            TaskbarWidgetAnchor::Right => "Right",
        },
        UiLanguage::Vietnamese => match anchor {
            TaskbarWidgetAnchor::Auto => "Tự động",
            TaskbarWidgetAnchor::Left => "Trái",
            TaskbarWidgetAnchor::Right => "Phải",
        },
    }
}

/// Formats the Live Taskbar Preview active-style status pill label (localized VI/EN).
pub fn active_style_pill_label_i18n(
    enabled: bool,
    daemon_online: bool,
    active_style: TaskbarStyle,
    desktop_style: TaskbarStyle,
    lang: UiLanguage,
) -> (String, bool) {
    match lang {
        UiLanguage::English => {
            active_style_pill_label(enabled, daemon_online, active_style, desktop_style)
        }
        UiLanguage::Vietnamese => {
            if !enabled {
                return ("Đang dùng: Mặc định".to_string(), false);
            }
            if !daemon_online {
                return (
                    format!("Đang dùng: {}", taskbar_style_label_i18n(desktop_style, lang)),
                    false,
                );
            }
            if active_style != desktop_style {
                (
                    format!(
                        "Đang dùng: {} (Quy tắc)",
                        taskbar_style_label_i18n(active_style, lang)
                    ),
                    true,
                )
            } else {
                (
                    format!("Đang dùng: {}", taskbar_style_label_i18n(active_style, lang)),
                    false,
                )
            }
        }
    }
}

/// Formats the Live Taskbar Preview active-style status pill label and indicates whether a
/// dynamic rule (`on_maximized`, `on_start_open`, `on_battery`, or fullscreen restore) is
/// currently overriding the user's configured `Desktop Style`.
pub fn active_style_pill_label(
    enabled: bool,
    daemon_online: bool,
    active_style: TaskbarStyle,
    desktop_style: TaskbarStyle,
) -> (String, bool) {
    if !enabled {
        return ("Active: Native".to_string(), false);
    }
    if !daemon_online {
        return (format!("Active: {}", desktop_style.display_label()), false);
    }
    if active_style != desktop_style {
        (
            format!("Active: {} (Rule)", active_style.display_label()),
            true,
        )
    } else {
        (format!("Active: {}", active_style.display_label()), false)
    }
}

/// Concise badge label for the running Windows taskbar architecture & Win11 XAML TAP state.
pub const fn architecture_badge_label(
    arch: TaskbarArchitecture,
    tap_active: bool,
) -> &'static str {
    match (arch, tap_active) {
        (TaskbarArchitecture::Xaml, true) => "Win11 XAML · Crystal Clear",
        (TaskbarArchitecture::Xaml, false) => "Win11 XAML · SWCA",
        (TaskbarArchitecture::Mixed, true) => "Win11 Mixed · Crystal Clear",
        (TaskbarArchitecture::Mixed, false) => "Win11 Mixed",
        (TaskbarArchitecture::Classic, _) => "Win10 Classic",
        (TaskbarArchitecture::Unknown, true) => "Win11 XAML · Crystal Clear",
        (TaskbarArchitecture::Unknown, false) => "Win10 / Win11",
    }
}

/// Canonical Widget Style selector chip metadata (`style`, visual label, unique AccessKit/UIA name).
pub const WIDGET_STYLE_OPTIONS: [(TaskbarWidgetStyle, &str, &str); 2] = [
    (
        TaskbarWidgetStyle::GlassPill,
        "Glass Pill",
        "Widget Style: Glass Pill",
    ),
    (
        TaskbarWidgetStyle::MinimalFloating,
        "Minimal Floating",
        "Widget Style: Minimal Floating",
    ),
];

/// Toast feedback text emitted when the user switches the taskbar widget style.
pub fn widget_style_toast(style: TaskbarWidgetStyle) -> String {
    format!("Widget style: {}", style.display_label())
}

/// Formats bytes-per-second into a compact tabular network rate string (e.g. `1.4M`, `320K`, `0B`).
pub fn format_net_rate_compact(bps: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bps as f64;
    if b >= GB {
        format!("{:.1}G", b / GB)
    } else if b >= MB {
        format!("{:.1}M", b / MB)
    } else if b >= KB {
        format!("{:.0}K", b / KB)
    } else {
        format!("{bps}B")
    }
}

/// Builds the sleek 2-line Fluent telemetry preview readout (`(line1, optional line2)`)
/// mirroring the Direct2D/DirectWrite taskbar widget layout (`CPU 10%` / `RAM 74%`, `IDLE` when
/// no active wallpaper is rendering).
pub fn build_widget_preview_lines(
    widget: &TaskbarWidgetSettings,
    metrics: &SystemMetricsSnapshot,
    vram_bytes: u64,
    max_fps: f32,
) -> (String, Option<String>) {
    let mut row1: Vec<String> = Vec::new();
    let mut row2: Vec<String> = Vec::new();
    let sep = if widget.compact { " " } else { " · " };

    if widget.show_cpu {
        if widget.compact {
            row1.push(format!("C{:>2.0}%", metrics.cpu_percent.clamp(0.0, 100.0)));
        } else {
            row1.push(format!("CPU {:>2.0}%", metrics.cpu_percent.clamp(0.0, 100.0)));
        }
    }
    if widget.show_ram {
        if widget.compact {
            row2.push(format!("R{}%", metrics.ram_percent));
        } else {
            row2.push(format!("RAM {}%", metrics.ram_percent));
        }
    }
    if widget.show_network {
        let down = format_net_rate_compact(metrics.net_down_bps);
        let up = format_net_rate_compact(metrics.net_up_bps);
        let net_str = if widget.compact {
            format!("↓{down}")
        } else {
            format!("↓{down} ↑{up}")
        };
        row1.push(net_str);
    }
    if widget.show_vram_fps {
        let vram_str = if vram_bytes == 0 && max_fps < 0.5 {
            "IDLE".to_string()
        } else {
            let vram_mb = (vram_bytes as f64 / (1024.0 * 1024.0)).round() as u64;
            if widget.compact {
                format!("{}f", max_fps.round() as u32)
            } else {
                format!("{vram_mb}M/{}fps", max_fps.round() as u32)
            }
        };
        row2.push(vram_str);
    }
    if widget.show_battery {
        let bat_str = if let Some(bat) = metrics.battery_percent {
            let suffix = if metrics.on_ac_power { "+" } else { "" };
            format!("BAT {bat}%{suffix}")
        } else {
            "AC".to_string()
        };
        if row1.len() <= row2.len() {
            row1.push(bat_str);
        } else {
            row2.push(bat_str);
        }
    }

    match (row1.is_empty(), row2.is_empty()) {
        (true, true) => ("Sora Aura".to_string(), None),
        (false, true) => (row1.join(sep), None),
        (true, false) => (row2.join(sep), None),
        (false, false) => (row1.join(sep), Some(row2.join(sep))),
    }
}

/// Builds a single-line summary of the live telemetry pill preview readout according to enabled widget toggles.
#[cfg(test)]
pub fn build_widget_preview_text(
    widget: &TaskbarWidgetSettings,
    metrics: &SystemMetricsSnapshot,
    vram_bytes: u64,
    max_fps: f32,
) -> String {
    let sep = if widget.compact { " " } else { " · " };
    let (line1, line2) = build_widget_preview_lines(widget, metrics, vram_bytes, max_fps);
    match line2 {
        Some(l2) => format!("{line1}{sep}{l2}"),
        None => line1,
    }
}

/// Computes horizontal X placement of the telemetry pill inside the simulated taskbar preview bar.
pub fn compute_preview_pill_x(
    bar_left: f32,
    bar_right: f32,
    pill_w: f32,
    anchor: TaskbarWidgetAnchor,
    offset_x_px: i32,
) -> f32 {
    let min_x = bar_left + 8.0;
    let max_x = (bar_right - pill_w - 68.0).max(min_x);
    let base_x = match anchor {
        TaskbarWidgetAnchor::Left | TaskbarWidgetAnchor::Auto => bar_left + 12.0,
        TaskbarWidgetAnchor::Right => max_x,
    };
    let scaled_offset = (offset_x_px as f32) * 0.25;
    (base_x + scaled_offset).clamp(min_x, max_x)
}

#[allow(clippy::too_many_arguments)]
pub fn show_taskbar_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    taskbar: &mut TaskbarSettings,
    widget: &mut TaskbarWidgetSettings,
    telemetry: &DaemonTelemetry,
    daemon_online: bool,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let max_fps = telemetry
        .monitors
        .iter()
        .map(|m| m.fps)
        .fold(0.0_f32, f32::max);

    egui::ScrollArea::vertical()
        .id_salt("taskbar_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 14.0;

                // ============================================================
                // Header Row + OS Architecture Pill + Restore Stock Taskbar
                // ============================================================
                studio_page_header(ui, p, t.tb_page_title, t.tb_page_subtitle, |ui| {
                    if secondary_button(
                        ui,
                        p,
                        studio,
                        t.tb_restore_stock,
                        Some(Icon::Reset),
                    )
                    .clicked()
                    {
                        taskbar.enabled = false;
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(t.tb_restore_stock.to_string()),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    let arch = telemetry.taskbar_status.architecture;
                    let tap_active = telemetry.taskbar_status.tap_active;
                    let (badge_icon, badge_bg, badge_fg) = if tap_active {
                        (Icon::CheckCircle, p.success_subtle, p.on_success_subtle)
                    } else {
                        (Icon::Taskbar, p.info_subtle, p.on_info_subtle)
                    };
                    status_pill(
                        ui,
                        studio,
                        badge_icon,
                        architecture_badge_label(arch, tap_active),
                        badge_bg,
                        badge_fg,
                    );
                });

                // ============================================================
                // Section 1 — Live Taskbar Preview Card
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;

                    ui.horizontal_wrapped(|ui| {
                        section_heading(ui, p, t.tb_sec_preview);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let widget_badge = if !widget.enabled {
                                (
                                    tr(lang, "Tiện ích: Tắt", "Widget Off"),
                                    p.surface_elevated,
                                    p.text_muted,
                                    Icon::Pause,
                                )
                            } else if !daemon_online {
                                (
                                    tr(lang, "Chỉ xem trước", "Preview Only"),
                                    p.warning_subtle,
                                    p.on_warning_subtle,
                                    Icon::AlertTriangle,
                                )
                            } else if telemetry.taskbar_status.widget_visible {
                                (
                                    tr(lang, "Tiện ích: Đang hiện", "Widget Visible"),
                                    p.success_subtle,
                                    p.on_success_subtle,
                                    Icon::CheckCircle,
                                )
                            } else {
                                (
                                    tr(lang, "Tiện ích: Chờ", "Widget Standby"),
                                    p.info_subtle,
                                    p.on_info_subtle,
                                    Icon::Sliders,
                                )
                            };
                            status_pill(
                                ui,
                                studio,
                                widget_badge.3,
                                widget_badge.0,
                                widget_badge.1,
                                widget_badge.2,
                            );

                            let (active_style_label, is_rule_override) =
                                active_style_pill_label_i18n(
                                    taskbar.enabled,
                                    daemon_online,
                                    telemetry.taskbar_status.active_style,
                                    taskbar.desktop.style,
                                    lang,
                                );
                            let (pill_icon, pill_bg, pill_fg) = if !taskbar.enabled {
                                (Icon::CheckCircle, p.surface_elevated, p.text_secondary)
                            } else if is_rule_override {
                                (Icon::Sliders, p.warning_subtle, p.on_warning_subtle)
                            } else {
                                (Icon::CheckCircle, p.accent_subtle, p.on_accent_subtle)
                            };
                            status_pill(
                                ui,
                                studio,
                                pill_icon,
                                &active_style_label,
                                pill_bg,
                                pill_fg,
                            );

                            if taskbar.enabled {
                                let total_mons = telemetry.monitors.len().max(1);
                                let styled = if daemon_online {
                                    telemetry.taskbar_status.styled_taskbar_count
                                } else if taskbar.apply_all_monitors {
                                    total_mons
                                } else {
                                    1
                                };
                                let mon_badge = match lang {
                                    UiLanguage::Vietnamese => {
                                        format!("{styled}/{total_mons} màn hình")
                                    }
                                    UiLanguage::English => {
                                        format!("{styled}/{total_mons} displays")
                                    }
                                };
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::Monitor,
                                    &mon_badge,
                                    p.info_subtle,
                                    p.on_info_subtle,
                                );
                            }
                        });
                    });

                    paint_live_taskbar_preview(
                        ui,
                        p,
                        studio,
                        lang,
                        taskbar,
                        widget,
                        telemetry,
                        max_fps,
                    );

                    if taskbar.enabled
                        && daemon_online
                        && telemetry.taskbar_status.active_style != taskbar.desktop.style
                    {
                        let style_lbl = taskbar_style_label_i18n(taskbar.desktop.style, lang);
                        ui.label(
                            RichText::new(match lang {
                                UiLanguage::Vietnamese => format!(
                                    "Quy tắc động đang hoạt động (ví dụ: Cửa sổ phóng to hoặc Start Menu) — tạm ghi đè kiểu màn hình chính ({style_lbl})."
                                ),
                                UiLanguage::English => format!(
                                    "Dynamic rule active (e.g. Maximized Window or Start Menu) — overriding Desktop Style ({style_lbl})."
                                ),
                            })
                            .size(12.0)
                            .color(p.on_warning_subtle),
                        );
                    }

                    let status_note = if telemetry.taskbar_status.tap_active {
                        tr(
                            lang,
                            "Win11 XAML TAP (Crystal Clear) đang hoạt động — lớp nền thanh tác vụ trên mọi màn hình đã trong suốt chuẩn và tự khôi phục khi thoát.",
                            "Win11 XAML TAP active — crystal-clear taskbar backdrop override engaged across monitors and restored automatically on daemon exit.",
                        )
                    } else if taskbar.enabled {
                        tr(
                            lang,
                            "Đang dùng Win32 SWCA — không sửa vĩnh viễn Explorer; hoạt động đẹp nhất khi bật Hiệu ứng trong suốt (Transparency Effects) trong Windows.",
                            "Win32 SWCA composition active — zero permanent Explorer changes; works best with Windows Transparency Effects enabled.",
                        )
                    } else {
                        tr(
                            lang,
                            "Thanh tác vụ đang ở chế độ mặc định của Windows. Bật công tắc bên dưới để làm trong suốt mọi màn hình an toàn.",
                            "Taskbar is using stock Windows styling. Enable the toggle below to apply safe transparency across your monitors.",
                        )
                    };
                    ui.label(
                        RichText::new(status_note)
                            .size(12.0)
                            .color(p.text_muted),
                    );
                });

                // ============================================================
                // Section 2 — Taskbar Transparency & Style + Dynamic Rules
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.tb_sec_transparency);

                    // Master Enable Toggle
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.tb_enable_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.tb_enable_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut taskbar.enabled,
                                "Toggle: Enable Taskbar Transparency",
                            )
                            .changed()
                            {
                                let msg = if taskbar.enabled {
                                    let auto_tap = !daemon_online
                                        || (telemetry.taskbar_status.architecture
                                            == TaskbarArchitecture::Xaml
                                            && telemetry.taskbar_status.tap_build_supported);
                                    taskbar.activate(auto_tap);
                                    let style_lbl =
                                        taskbar_style_label_i18n(taskbar.desktop.style, lang);
                                    match lang {
                                        UiLanguage::Vietnamese => format!(
                                            "Đã bật thanh tác vụ trong suốt ({style_lbl})"
                                        ),
                                        UiLanguage::English => format!(
                                            "Taskbar transparency enabled ({style_lbl})"
                                        ),
                                    }
                                } else {
                                    tr(
                                        lang,
                                        "Đã tắt thanh tác vụ trong suốt",
                                        "Taskbar transparency disabled",
                                    )
                                    .to_string()
                                };
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: Some(taskbar.clone().clamped()),
                                    widget: None,
                                    toast: Some(msg),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        });
                    });

                    // Prominent 1-click CTA on Win11 XAML when transparency is ON but TAP is OFF
                    let kill_switch_now = telemetry.taskbar_status.tap_kill_switch_tripped
                        || taskbar.tap_kill_switch_tripped;
                    if telemetry.taskbar_status.architecture == TaskbarArchitecture::Xaml
                        && taskbar.enabled
                        && !taskbar.experimental_tap_enabled
                        && !kill_switch_now
                    {
                        ui.add_space(6.0);
                        Frame::new()
                            .fill(p.info_subtle)
                            .corner_radius(8.0)
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            lang,
                                            "Windows 11 phủ một lớp nền XAML đục phía trên thanh tác vụ nên SWCA đơn thuần sẽ không thấy trong suốt. Bật Win11 XAML TAP để làm trong suốt chuẩn trên mọi màn hình (tự khôi phục 100% khi thoát).",
                                            "Windows 11 draws an opaque XAML backdrop over SWCA. Enable Win11 XAML TAP for true transparency across monitors (auto-restores 100% on exit).",
                                        ))
                                        .size(12.0)
                                        .color(p.on_info_subtle),
                                    );
                                    if secondary_button(
                                        ui,
                                        p,
                                        studio,
                                        tr(
                                            lang,
                                            "Bật trong suốt thật (Win11 TAP)",
                                            "Enable True Transparency (Win11 TAP)",
                                        ),
                                        Some(Icon::Sparkles),
                                    )
                                    .clicked()
                                    {
                                        taskbar.experimental_tap_enabled = true;
                                        actions.push(ViewAction::UpdateTaskbar {
                                            taskbar: Some(taskbar.clone().clamped()),
                                            widget: None,
                                            toast: Some(
                                                tr(
                                                    lang,
                                                    "Đã bật Win11 XAML TAP — thanh tác vụ đang chuyển sang trong suốt thật",
                                                    "Win11 XAML TAP enabled — applying true taskbar transparency",
                                                )
                                                .to_string(),
                                            ),
                                            throttled: false,
                                            release_commit: true,
                                        });
                                    }
                                });
                            });
                    }

                    hairline_divider(ui, p);

                    // Style Selector Pills
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(t.tb_desktop_style)
                                .size(13.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        for (style, a11y) in [
                            (TaskbarStyle::Clear, "Taskbar Style: Clear"),
                            (TaskbarStyle::Acrylic, "Taskbar Style: Acrylic"),
                            (TaskbarStyle::Blur, "Taskbar Style: Blur"),
                            (TaskbarStyle::Opaque, "Taskbar Style: Opaque"),
                            (TaskbarStyle::Normal, "Taskbar Style: Normal"),
                        ] {
                            let label = taskbar_style_label_i18n(style, lang);
                            let selected = if taskbar.enabled {
                                taskbar.desktop.style == style
                            } else {
                                style == TaskbarStyle::Normal
                            };
                            if filter_chip(ui, p, studio, label, None, selected)
                                .accessible_name(a11y)
                                .clicked()
                            {
                                if style == TaskbarStyle::Normal {
                                    taskbar.enabled = false;
                                } else {
                                    let was_enabled = taskbar.enabled;
                                    apply_desktop_style_choice(&mut taskbar.desktop, style);
                                    let auto_tap = !was_enabled
                                        && (!daemon_online
                                            || (telemetry.taskbar_status.architecture
                                                == TaskbarArchitecture::Xaml
                                                && telemetry.taskbar_status.tap_build_supported));
                                    taskbar.activate(auto_tap);
                                }
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: Some(taskbar.clone().clamped()),
                                    widget: None,
                                    toast: Some(match lang {
                                        UiLanguage::Vietnamese => {
                                            format!("Đã đổi kiểu thanh tác vụ: {label}")
                                        }
                                        UiLanguage::English => {
                                            format!("Taskbar style updated: {label}")
                                        }
                                    }),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        }
                    });

                    // Tint Color Presets
                    let presets = aura_tint_presets(studio);
                    let cur_rgb = [
                        taskbar.desktop.color_rgba[0],
                        taskbar.desktop.color_rgba[1],
                        taskbar.desktop.color_rgba[2],
                    ];
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(t.tb_tint_color)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.add_space(6.0);
                        for preset in presets {
                            let is_active = cur_rgb == preset.rgb;
                            if tint_preset_button(ui, p, studio, preset, is_active).clicked() {
                                taskbar.desktop.color_rgba[0] = preset.rgb[0];
                                taskbar.desktop.color_rgba[1] = preset.rgb[1];
                                taskbar.desktop.color_rgba[2] = preset.rgb[2];
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: Some(taskbar.clone().clamped()),
                                    widget: None,
                                    toast: Some(match lang {
                                        UiLanguage::Vietnamese => {
                                            format!("Đã đổi màu phủ thanh tác vụ: {}", preset.name)
                                        }
                                        UiLanguage::English => {
                                            format!("Taskbar tint updated: {}", preset.name)
                                        }
                                    }),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "#{:02X}{:02X}{:02X}",
                                    cur_rgb[0], cur_rgb[1], cur_rgb[2]
                                ))
                                .monospace()
                                .size(12.0)
                                .color(p.accent_text),
                            );
                        });
                    });

                    // Tint Opacity Slider (0..=255, throttled <= 30 Hz + 300 ms persist)
                    let mut tint_alpha = taskbar.desktop.color_rgba[3];
                    let alpha_pct = ((f32::from(tint_alpha) / 255.0) * 100.0).round() as u32;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.tb_tint_opacity)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{tint_alpha} ({alpha_pct}%)"))
                                    .monospace()
                                    .size(12.5)
                                    .color(p.accent_text),
                            );
                        });
                    });
                    let tint_resp = ui
                        .add(egui::Slider::new(&mut tint_alpha, 0..=255).show_value(false))
                        .accessible_name("Taskbar Tint Opacity");
                    if tint_resp.changed() || tint_resp.drag_stopped() {
                        taskbar.desktop.color_rgba[3] = tint_alpha;
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: None,
                            throttled: true,
                            release_commit: tint_resp.drag_stopped(),
                        });
                    }

                    hairline_divider(ui, p);

                    // Multi-monitor & Border Line toggles
                    if toggle_row(
                        ui,
                        p,
                        t.tb_all_monitors_title,
                        t.tb_all_monitors_desc,
                        &mut taskbar.apply_all_monitors,
                        "Toggle: Apply Taskbar Style to All Monitors",
                    ) {
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(
                                if taskbar.apply_all_monitors {
                                    tr(
                                        lang,
                                        "Đã áp dụng thanh tác vụ cho mọi màn hình",
                                        "Taskbar styling enabled on all monitors",
                                    )
                                } else {
                                    tr(
                                        lang,
                                        "Chỉ áp dụng thanh tác vụ trên màn hình chính",
                                        "Taskbar styling limited to primary monitor",
                                    )
                                }
                                .to_string(),
                            ),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    if toggle_row(
                        ui,
                        p,
                        t.tb_border_line_title,
                        t.tb_border_line_desc,
                        &mut taskbar.desktop.show_border_line,
                        "Toggle: Keep Taskbar Border Line",
                    ) {
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(
                                if taskbar.desktop.show_border_line {
                                    tr(
                                        lang,
                                        "Đã giữ viền mảnh trên thanh tác vụ",
                                        "Taskbar top border line kept",
                                    )
                                } else {
                                    tr(
                                        lang,
                                        "Đã ẩn viền mảnh trên thanh tác vụ",
                                        "Taskbar top border line hidden",
                                    )
                                }
                                .to_string(),
                            ),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    hairline_divider(ui, p);

                    // Experimental Win11 XAML TAP opt-in toggle (default OFF) + kill-switch & build warning
                    if toggle_row(
                        ui,
                        p,
                        tr(
                            lang,
                            "Win11 XAML TAP trong suốt sâu [Thử nghiệm]",
                            "Win11 XAML TAP Deep Transparency [Experimental]",
                        ),
                        tr(
                            lang,
                            "Mặc định TẮT. Dùng XAML diagnostics để ẩn lớp nền Win11 trên các bản build đã kiểm thử; tự tắt an toàn nếu Explorer khởi động lại ≥ 2 lần trong 10 phút.",
                            "Default OFF. Uses Win11 XAML diagnostics to hide the native Win11 taskbar backdrop on tested builds; auto-disables safely if Explorer restarts ≥ 2 times in 10 minutes.",
                        ),
                        &mut taskbar.experimental_tap_enabled,
                        "Toggle: Experimental Win11 XAML TAP",
                    ) {
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(
                                if taskbar.experimental_tap_enabled {
                                    tr(
                                        lang,
                                        "Đã bật Win11 XAML TAP (Thử nghiệm)",
                                        "Experimental Win11 XAML TAP enabled",
                                    )
                                } else {
                                    tr(
                                        lang,
                                        "Đã tắt Win11 XAML TAP — chuyển về SWCA chuẩn",
                                        "Experimental Win11 XAML TAP disabled — using standard SWCA",
                                    )
                                }
                                .to_string(),
                            ),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    let kill_switch_tripped = telemetry.taskbar_status.tap_kill_switch_tripped
                        || taskbar.tap_kill_switch_tripped;
                    if kill_switch_tripped {
                        Frame::new()
                            .fill(p.warning_subtle)
                            .corner_radius(8.0)
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            lang,
                                            "⚠ Công tắc an toàn TAP đã kích hoạt do Explorer khởi động lại nhiều lần. Thanh tác vụ đã được khôi phục về chế độ chuẩn.",
                                            "⚠ TAP safety kill-switch tripped after repeated Explorer restarts. Stock taskbar composition has been restored.",
                                        ))
                                        .size(12.0)
                                        .color(p.on_warning_subtle),
                                    );
                                    if secondary_button(
                                        ui,
                                        p,
                                        studio,
                                        tr(lang, "Đặt lại công tắc an toàn", "Reset Kill-Switch"),
                                        Some(Icon::Reset),
                                    )
                                    .clicked()
                                    {
                                        taskbar.tap_kill_switch_tripped = false;
                                        taskbar.tap_explorer_crash_timestamps.clear();
                                        actions.push(ViewAction::UpdateTaskbar {
                                            taskbar: Some(taskbar.clone().clamped()),
                                            widget: None,
                                            toast: Some(
                                                tr(
                                                    lang,
                                                    "Đã đặt lại công tắc an toàn TAP",
                                                    "TAP safety kill-switch reset",
                                                )
                                                .to_string(),
                                            ),
                                            throttled: false,
                                            release_commit: true,
                                        });
                                    }
                                });
                            });
                    } else if taskbar.experimental_tap_enabled
                        && (!telemetry.taskbar_status.tap_build_supported
                            || telemetry.taskbar_status.tap_warning.is_some())
                    {
                        let warn_text = telemetry
                            .taskbar_status
                            .tap_warning
                            .as_deref()
                            .unwrap_or_else(|| {
                                tr(
                                    lang,
                                    "Phiên bản Windows build hiện tại chưa nằm trong danh sách kiểm thử TAP; hệ thống tự dùng SWCA an toàn.",
                                    "Current Windows build is outside the tested TAP allowlist; falling back safely to standard SWCA.",
                                )
                            });
                        ui.label(
                            RichText::new(format!("⚠ {warn_text}"))
                                .size(12.0)
                                .color(p.on_warning_subtle),
                        );
                    }

                    hairline_divider(ui, p);
                    section_heading(ui, p, t.tb_sec_dynamic_rules);

                    // On Maximized Window rule
                    if dynamic_rule_row(
                        ui,
                        p,
                        lang,
                        "taskbar_rule_maximized",
                        t.tb_rule_max_title,
                        t.tb_rule_max_desc,
                        "Taskbar Rule: On Maximized Window",
                        &mut taskbar.rules.on_maximized,
                        cur_rgb,
                        180,
                    ) {
                        let choice = DynamicRuleChoice::from_appearance(taskbar.rules.on_maximized);
                        let choice_lbl = choice.label_i18n(lang);
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(match lang {
                                UiLanguage::Vietnamese => {
                                    format!("Quy tắc khi phóng to cửa sổ: {choice_lbl}")
                                }
                                UiLanguage::English => {
                                    format!("Maximized taskbar rule: {choice_lbl}")
                                }
                            }),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    // On Start Menu / Search Open rule
                    if dynamic_rule_row(
                        ui,
                        p,
                        lang,
                        "taskbar_rule_start",
                        t.tb_rule_start_title,
                        t.tb_rule_start_desc,
                        "Taskbar Rule: On Start Menu Open",
                        &mut taskbar.rules.on_start_open,
                        cur_rgb,
                        210,
                    ) {
                        let choice =
                            DynamicRuleChoice::from_appearance(taskbar.rules.on_start_open);
                        let choice_lbl = choice.label_i18n(lang);
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(match lang {
                                UiLanguage::Vietnamese => {
                                    format!("Quy tắc khi mở Start Menu: {choice_lbl}")
                                }
                                UiLanguage::English => {
                                    format!("Start Menu taskbar rule: {choice_lbl}")
                                }
                            }),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    // On Battery / Battery Saver rule
                    if dynamic_rule_row(
                        ui,
                        p,
                        lang,
                        "taskbar_rule_battery",
                        t.tb_rule_battery_title,
                        t.tb_rule_battery_desc,
                        "Taskbar Rule: On Battery",
                        &mut taskbar.rules.on_battery,
                        cur_rgb,
                        200,
                    ) {
                        let choice = DynamicRuleChoice::from_appearance(taskbar.rules.on_battery);
                        let choice_lbl = choice.label_i18n(lang);
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(match lang {
                                UiLanguage::Vietnamese => {
                                    format!("Quy tắc khi dùng pin: {choice_lbl}")
                                }
                                UiLanguage::English => {
                                    format!("Battery taskbar rule: {choice_lbl}")
                                }
                            }),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    if toggle_row(
                        ui,
                        p,
                        t.tb_rule_fullscreen_title,
                        t.tb_rule_fullscreen_desc,
                        &mut taskbar.rules.restore_on_fullscreen,
                        "Toggle: Restore Taskbar in Fullscreen",
                    ) {
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: Some(taskbar.clone().clamped()),
                            widget: None,
                            toast: Some(
                                if taskbar.rules.restore_on_fullscreen {
                                    tr(
                                        lang,
                                        "Đã bật khôi phục thanh tác vụ khi toàn màn hình",
                                        "Fullscreen taskbar restore enabled",
                                    )
                                } else {
                                    tr(
                                        lang,
                                        "Đã tắt khôi phục thanh tác vụ khi toàn màn hình",
                                        "Fullscreen taskbar restore disabled",
                                    )
                                }
                                .to_string(),
                            ),
                            throttled: false,
                            release_commit: true,
                        });
                    }
                });

                // ============================================================
                // Section 3 — Taskbar Telemetry & Quick Utilities Widget
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.tb_sec_widget);

                    // Master Widget Toggle
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.tb_widget_enable_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.tb_widget_enable_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut widget.enabled,
                                "Toggle: Enable Taskbar Telemetry Widget",
                            )
                            .changed()
                            {
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: None,
                                    widget: Some(widget.clone().clamped()),
                                    toast: Some(
                                        if widget.enabled {
                                            tr(
                                                lang,
                                                "Đã bật tiện ích trên thanh tác vụ",
                                                "Taskbar widget enabled",
                                            )
                                        } else {
                                            tr(
                                                lang,
                                                "Đã tắt tiện ích trên thanh tác vụ",
                                                "Taskbar widget disabled",
                                            )
                                        }
                                        .to_string(),
                                    ),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        });
                    });

                    // Live Readout Pill from telemetry.system_metrics
                    render_live_metrics_readout_pill(ui, p, studio, telemetry, max_fps);

                    hairline_divider(ui, p);

                    // Widget Style Selector (Glass Pill vs Minimal Floating)
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(t.tb_widget_style)
                                .size(13.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        for (style, _en_label, a11y) in WIDGET_STYLE_OPTIONS {
                            let label = widget_style_label_i18n(style, lang);
                            if filter_chip(ui, p, studio, label, None, widget.style == style)
                                .accessible_name(a11y)
                                .clicked()
                            {
                                widget.style = style;
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: None,
                                    widget: Some(widget.clone().clamped()),
                                    toast: Some(match lang {
                                        UiLanguage::Vietnamese => {
                                            format!("Kiểu tiện ích thanh tác vụ: {label}")
                                        }
                                        UiLanguage::English => widget_style_toast(style),
                                    }),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        }
                    });

                    // Anchor Selector
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(t.tb_widget_anchor)
                                .size(13.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(6.0);
                        for (anchor, a11y) in [
                            (TaskbarWidgetAnchor::Auto, "Widget Anchor: Auto"),
                            (TaskbarWidgetAnchor::Left, "Widget Anchor: Left"),
                            (TaskbarWidgetAnchor::Right, "Widget Anchor: Right"),
                        ] {
                            let label = widget_anchor_label_i18n(anchor, lang);
                            if filter_chip(ui, p, studio, label, None, widget.anchor == anchor)
                                .accessible_name(a11y)
                                .clicked()
                            {
                                widget.anchor = anchor;
                                actions.push(ViewAction::UpdateTaskbar {
                                    taskbar: None,
                                    widget: Some(widget.clone().clamped()),
                                    toast: Some(match lang {
                                        UiLanguage::Vietnamese => {
                                            format!("Đã cập nhật vị trí neo tiện ích: {label}")
                                        }
                                        UiLanguage::English => {
                                            format!("Widget anchor updated: {label}")
                                        }
                                    }),
                                    throttled: false,
                                    release_commit: true,
                                });
                            }
                        }
                    });

                    // Horizontal Offset Slider (-600..=600 px)
                    let mut offset_x = widget.offset_x_px.clamp(-600, 600);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.tb_widget_offset)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{offset_x:+} px"))
                                    .monospace()
                                    .size(12.5)
                                    .color(p.accent_text),
                            );
                        });
                    });
                    let offset_resp = ui
                        .add(egui::Slider::new(&mut offset_x, -600..=600).show_value(false))
                        .accessible_name("Widget Horizontal Offset");
                    if offset_resp.changed() || offset_resp.drag_stopped() {
                        widget.offset_x_px = offset_x;
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: None,
                            widget: Some(widget.clone().clamped()),
                            toast: None,
                            throttled: true,
                            release_commit: offset_resp.drag_stopped(),
                        });
                    }

                    // Backdrop Opacity Slider (0..=255)
                    let mut widget_opacity = widget.opacity;
                    let w_pct = ((f32::from(widget_opacity) / 255.0) * 100.0).round() as u32;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.tb_widget_opacity)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{widget_opacity} ({w_pct}%)"))
                                    .monospace()
                                    .size(12.5)
                                    .color(p.accent_text),
                            );
                        });
                    });
                    let opacity_resp = ui
                        .add(egui::Slider::new(&mut widget_opacity, 0..=255).show_value(false))
                        .accessible_name("Widget Opacity");
                    if opacity_resp.changed() || opacity_resp.drag_stopped() {
                        widget.opacity = widget_opacity;
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: None,
                            widget: Some(widget.clone().clamped()),
                            toast: None,
                            throttled: true,
                            release_commit: opacity_resp.drag_stopped(),
                        });
                    }

                    hairline_divider(ui, p);
                    section_heading(ui, p, t.tb_sec_metrics);

                    let mut widget_toggle_toast: Option<&'static str> = None;
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_cpu,
                        tr(
                            lang,
                            "Đo tổng mức sử dụng CPU theo thời gian thực qua Win32 GetSystemTimes (1 Hz).",
                            "Live total CPU utilization sampled via Win32 GetSystemTimes at 1 Hz.",
                        ),
                        &mut widget.show_cpu,
                        "Toggle: Show CPU Usage",
                    ) {
                        widget_toggle_toast = Some(if widget.show_cpu {
                            tr(
                                lang,
                                "Đã hiện chỉ số CPU trên thanh tác vụ",
                                "CPU metric shown in taskbar widget",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn chỉ số CPU trên thanh tác vụ",
                                "CPU metric hidden in taskbar widget",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_ram,
                        tr(
                            lang,
                            "Phần trăm bộ nhớ hệ thống đang sử dụng qua GlobalMemoryStatusEx.",
                            "System memory percentage via GlobalMemoryStatusEx.",
                        ),
                        &mut widget.show_ram,
                        "Toggle: Show RAM Usage",
                    ) {
                        widget_toggle_toast = Some(if widget.show_ram {
                            tr(
                                lang,
                                "Đã hiện chỉ số RAM trên thanh tác vụ",
                                "RAM metric shown in taskbar widget",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn chỉ số RAM trên thanh tác vụ",
                                "RAM metric hidden in taskbar widget",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_net,
                        tr(
                            lang,
                            "Tốc độ tải xuống / tải lên 64-bit qua GetIfTable2 (không tràn bộ đếm 4 GB).",
                            "64-bit download/upload throughput via GetIfTable2 (zero 4 GB wrap).",
                        ),
                        &mut widget.show_network,
                        "Toggle: Show Network Speed",
                    ) {
                        widget_toggle_toast = Some(if widget.show_network {
                            tr(
                                lang,
                                "Đã hiện tốc độ mạng trên thanh tác vụ",
                                "Network speed shown in taskbar widget",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn tốc độ mạng trên thanh tác vụ",
                                "Network speed hidden in taskbar widget",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_vram,
                        tr(
                            lang,
                            "Dung lượng VRAM hình nền Sora Aura và tốc độ khung hình FPS trực tiếp.",
                            "Live Sora Aura wallpaper VRAM footprint and active FPS readout.",
                        ),
                        &mut widget.show_vram_fps,
                        "Toggle: Show VRAM & FPS",
                    ) {
                        widget_toggle_toast = Some(if widget.show_vram_fps {
                            tr(
                                lang,
                                "Đã hiện VRAM & FPS trên thanh tác vụ",
                                "VRAM & FPS shown in taskbar widget",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn VRAM & FPS trên thanh tác vụ",
                                "VRAM & FPS hidden in taskbar widget",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_battery,
                        tr(
                            lang,
                            "Hiển thị phần trăm pin laptop và trạng thái cắm sạc AC.",
                            "Displays laptop battery percentage and AC charging indicator.",
                        ),
                        &mut widget.show_battery,
                        "Toggle: Show Battery",
                    ) {
                        widget_toggle_toast = Some(if widget.show_battery {
                            tr(
                                lang,
                                "Đã hiện chỉ số Pin trên thanh tác vụ",
                                "Battery metric shown in taskbar widget",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn chỉ số Pin trên thanh tác vụ",
                                "Battery metric hidden in taskbar widget",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_show_controls,
                        tr(
                            lang,
                            "Thêm nút bấm nhanh Tạm dừng/Phát, Tắt/Bật tiếng, Đổi hình nền và Mở giao diện.",
                            "Adds one-click Pause/Play, Mute/Unmute, Next Wallpaper, and Open UI icons.",
                        ),
                        &mut widget.show_controls,
                        "Toggle: Show Wallpaper Quick Controls",
                    ) {
                        widget_toggle_toast = Some(if widget.show_controls {
                            tr(
                                lang,
                                "Đã hiện nút điều khiển nhanh hình nền",
                                "Wallpaper quick controls shown",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã ẩn nút điều khiển nhanh hình nền",
                                "Wallpaper quick controls hidden",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_compact_mode,
                        tr(
                            lang,
                            "Thu gọn chữ và khoảng đệm khi thanh tác vụ còn ít khoảng trống.",
                            "Tightens labels and padding for smaller taskbar gaps.",
                        ),
                        &mut widget.compact,
                        "Toggle: Compact Widget Mode",
                    ) {
                        widget_toggle_toast = Some(if widget.compact {
                            tr(
                                lang,
                                "Đã bật chế độ tiện ích gọn",
                                "Compact widget mode enabled",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã tắt chế độ tiện ích gọn",
                                "Compact widget mode disabled",
                            )
                        });
                    }
                    if toggle_row(
                        ui,
                        p,
                        t.tb_hide_fullscreen,
                        tr(
                            lang,
                            "Tự động ẩn ngay và dừng vẽ (0% CPU/GPU) khi chơi game toàn màn hình.",
                            "Hides overlay immediately and pauses repainting (0% CPU/GPU) during fullscreen games.",
                        ),
                        &mut widget.hide_in_fullscreen,
                        "Toggle: Hide Widget in Fullscreen",
                    ) {
                        widget_toggle_toast = Some(if widget.hide_in_fullscreen {
                            tr(
                                lang,
                                "Đã bật tự ẩn tiện ích khi toàn màn hình",
                                "Widget fullscreen auto-hide enabled",
                            )
                        } else {
                            tr(
                                lang,
                                "Đã tắt tự ẩn tiện ích khi toàn màn hình",
                                "Widget fullscreen auto-hide disabled",
                            )
                        });
                    }

                    if let Some(msg) = widget_toggle_toast {
                        actions.push(ViewAction::UpdateTaskbar {
                            taskbar: None,
                            widget: Some(widget.clone().clamped()),
                            toast: Some(msg.to_string()),
                            throttled: false,
                            release_commit: true,
                        });
                    }
                });

                ui.add_space(16.0);
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn paint_live_taskbar_preview(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    taskbar: &TaskbarSettings,
    widget: &TaskbarWidgetSettings,
    telemetry: &DaemonTelemetry,
    max_fps: f32,
) {
    let preview_w = ui.available_width().max(320.0);
    let preview_h = 156.0;
    let (rect, _) = ui.allocate_exact_size(vec2(preview_w, preview_h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let rad_lg = studio.radius_lg();
    let inner = rect.shrink(1.0);
    let stage = painter.with_clip_rect(inner);

    // 1. Luxury Dark OLED Atmospheric Desktop Wallpaper Stage (edge-to-edge aurora depth)
    painter.rect_filled(rect, rad_lg, studio.dark.surface_sunken);
    paint_gradient_rounded_rect(
        painter,
        inner,
        f32::from(studio.tokens.radius.lg.saturating_sub(1)),
        studio.dark.surface_sunken,
        studio.dark.accent_subtle,
    );

    let [royal_r, royal_g, royal_b, _] = studio.dark.accent_royal.to_array();
    let [sky_r, sky_g, sky_b, _] = studio.dark.accent_sky.to_array();
    let [cyan_r, cyan_g, cyan_b, _] = studio.dark.accent_cyan.to_array();

    // Soft layered aurora glow orbs sweeping behind the entire taskbar width so Clear / Acrylic / Blur read unmistakably
    let glow_left = pos2(inner.left() + inner.width() * 0.24, inner.bottom() - 24.0);
    let glow_mid = pos2(inner.left() + inner.width() * 0.56, inner.bottom() - 34.0);
    let glow_right = pos2(inner.left() + inner.width() * 0.84, inner.bottom() - 22.0);
    for (center, radius, col) in [
        (glow_left, 118.0, Color32::from_rgba_unmultiplied(royal_r, royal_g, royal_b, 92)),
        (glow_left, 68.0, Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 52)),
        (glow_mid, 134.0, Color32::from_rgba_unmultiplied(royal_r, royal_g, royal_b, 78)),
        (glow_mid, 72.0, Color32::from_rgba_unmultiplied(cyan_r, cyan_g, cyan_b, 44)),
        (glow_right, 108.0, Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 60)),
    ] {
        stage.circle_filled(center, radius, col);
    }

    // Smooth sweeping aurora horizon wave across the full width (passes right behind the taskbar!)
    let mut wave_pts: Vec<egui::Pos2> = Vec::with_capacity(28);
    let steps = 24usize;
    for i in 0..=steps {
        let u = (i as f32) / (steps as f32);
        let x = inner.left() + u * inner.width();
        let y = inner.bottom()
            - 54.0
            - (u * std::f32::consts::TAU * 1.15).sin() * 14.0
            - (u * std::f32::consts::PI).sin() * 12.0;
        wave_pts.push(pos2(x, y));
    }
    stage.add(egui::Shape::line(
        wave_pts.clone(),
        Stroke::new(
            1.6,
            Color32::from_rgba_unmultiplied(cyan_r, cyan_g, cyan_b, 118),
        ),
    ));
    let mut wave2_pts: Vec<egui::Pos2> = Vec::with_capacity(28);
    for i in 0..=steps {
        let u = (i as f32) / (steps as f32);
        let x = inner.left() + u * inner.width();
        let y = inner.bottom()
            - 38.0
            + (u * std::f32::consts::TAU * 0.9 + 0.8).sin() * 10.0;
        wave2_pts.push(pos2(x, y));
    }
    stage.add(egui::Shape::line(
        wave2_pts,
        Stroke::new(
            1.2,
            Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 84),
        ),
    ));

    // Subtle atmospheric starlight dots across upper sky
    for (fx, fy, r, a) in [
        (0.11, 0.24, 1.3, 130u8),
        (0.22, 0.34, 1.0, 90),
        (0.37, 0.19, 1.5, 145),
        (0.49, 0.31, 1.0, 95),
        (0.64, 0.22, 1.4, 120),
        (0.76, 0.36, 1.1, 85),
        (0.91, 0.27, 1.3, 125),
    ] {
        stage.circle_filled(
            pos2(inner.left() + inner.width() * fx, inner.top() + inner.height() * fy),
            r,
            Color32::from_rgba_unmultiplied(cyan_r, cyan_g, cyan_b, a),
        );
    }

    // Subtle floating mini desktop window card on upper-right for realistic depth
    let mini_win = Rect::from_min_size(
        pos2(inner.right() - 188.0, inner.top() + 34.0),
        vec2(168.0, 56.0),
    );
    if inner.width() >= 420.0 {
        let [sr, sg, sb, _] = studio.dark.surface.to_array();
        stage.rect_filled(
            mini_win,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(sr, sg, sb, 138),
        );
        stage.rect_stroke(
            mini_win,
            CornerRadius::same(8),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 64)),
            StrokeKind::Inside,
        );
        // Tiny window title dots + subtle content bars
        for i in 0..3 {
            stage.circle_filled(
                pos2(mini_win.left() + 10.0 + (i as f32) * 8.0, mini_win.top() + 10.0),
                2.0,
                Color32::from_rgba_unmultiplied(cyan_r, cyan_g, cyan_b, if i == 0 { 160 } else { 70 }),
            );
        }
        stage.rect_filled(
            Rect::from_min_size(pos2(mini_win.left() + 10.0, mini_win.top() + 22.0), vec2(74.0, 5.0)),
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 76),
        );
        stage.rect_filled(
            Rect::from_min_size(pos2(mini_win.left() + 10.0, mini_win.top() + 33.0), vec2(120.0, 4.0)),
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(200, 215, 245, 42),
        );
        stage.rect_filled(
            Rect::from_min_size(pos2(mini_win.left() + 10.0, mini_win.top() + 42.0), vec2(96.0, 4.0)),
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(200, 215, 245, 32),
        );
    }

    // Stage top captions (localized VI/EN)
    stage.text(
        pos2(inner.left() + 14.0, inner.top() + 11.0),
        Align2::LEFT_TOP,
        tr(lang, "MÀN HÌNH NỀN DESKTOP", "DESKTOP WALLPAPER STAGE"),
        FontId::monospace(10.0),
        studio.dark.accent_eyebrow,
    );
    let widget_style_lbl = widget_style_label_i18n(widget.style, lang).to_uppercase();
    let style_caption = match lang {
        UiLanguage::Vietnamese => format!("TIỆN ÍCH: {widget_style_lbl}"),
        UiLanguage::English => format!("WIDGET: {widget_style_lbl}"),
    };
    stage.text(
        pos2(inner.right() - 14.0, inner.top() + 11.0),
        Align2::RIGHT_TOP,
        style_caption,
        FontId::monospace(10.0),
        studio.dark.accent_text,
    );

    // 2. Simulated Windows 11 Taskbar bar along bottom of preview (46px tall)
    let bar_h = 46.0;
    let bar_rect = Rect::from_min_max(
        pos2(inner.left(), inner.bottom() - bar_h),
        pos2(inner.right(), inner.bottom()),
    );
    let [tr_c, tg_c, tb_c, ta_c] = taskbar.desktop.color_rgba;
    let effective_style = if taskbar.enabled {
        taskbar.desktop.style
    } else {
        TaskbarStyle::Normal
    };
    let bar_fill = match effective_style {
        TaskbarStyle::Normal => {
            let [sr, sg, sb, _] = studio.dark.surface.to_array();
            Color32::from_rgba_unmultiplied(sr, sg, sb, 236)
        }
        TaskbarStyle::Clear => Color32::from_rgba_unmultiplied(tr_c, tg_c, tb_c, ta_c.min(64)),
        TaskbarStyle::Blur => Color32::from_rgba_unmultiplied(tr_c, tg_c, tb_c, ta_c.clamp(68, 165)),
        TaskbarStyle::Acrylic => {
            Color32::from_rgba_unmultiplied(tr_c, tg_c, tb_c, ta_c.clamp(92, 220))
        }
        TaskbarStyle::Opaque => Color32::from_rgba_unmultiplied(tr_c, tg_c, tb_c, ta_c.max(215)),
    };
    let bar_rad = CornerRadius {
        nw: 0,
        ne: 0,
        sw: studio.tokens.radius.lg.saturating_sub(1),
        se: studio.tokens.radius.lg.saturating_sub(1),
    };
    stage.rect_filled(bar_rect, bar_rad, bar_fill);

    // Subtle frosted glass sheen on Acrylic / Blur modes
    if matches!(effective_style, TaskbarStyle::Acrylic | TaskbarStyle::Blur) {
        stage.rect_filled(
            Rect::from_min_max(bar_rect.min, pos2(bar_rect.right(), bar_rect.top() + 14.0)),
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(255, 255, 255, 10),
        );
    }

    // Optional 1px top hairline border
    if !taskbar.enabled || taskbar.desktop.show_border_line {
        stage.line_segment(
            [
                pos2(bar_rect.left(), bar_rect.top()),
                pos2(bar_rect.right(), bar_rect.top()),
            ],
            Stroke::new(1.0, studio.dark.border_strong),
        );
    }

    // Center pinned Windows 11 4-pane Start logo + 4 crisp app dock tiles
    let center_x = bar_rect.center().x;
    let cy = bar_rect.center().y;
    let icon_gap = 22.0;
    let start_x = center_x - icon_gap * 2.0;

    // 4-pane Windows 11 Start emblem
    let pane_s = 5.2;
    let pane_gap = 1.6;
    for (dx, dy) in [
        (-pane_s * 0.5 - pane_gap * 0.5, -pane_s * 0.5 - pane_gap * 0.5),
        (pane_s * 0.5 + pane_gap * 0.5, -pane_s * 0.5 - pane_gap * 0.5),
        (-pane_s * 0.5 - pane_gap * 0.5, pane_s * 0.5 + pane_gap * 0.5),
        (pane_s * 0.5 + pane_gap * 0.5, pane_s * 0.5 + pane_gap * 0.5),
    ] {
        stage.rect_filled(
            Rect::from_center_size(pos2(start_x + dx, cy + dy), vec2(pane_s, pane_s)),
            CornerRadius::same(1),
            studio.dark.accent_sky,
        );
    }

    for i in 1..5 {
        let ix = start_x + (i as f32) * icon_gap;
        let is_active = i == 1;
        if is_active {
            stage.rect_filled(
                Rect::from_center_size(pos2(ix, cy), vec2(20.0, 26.0)),
                CornerRadius::same(5),
                Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 32),
            );
        }
        let tile = Rect::from_center_size(pos2(ix, cy), vec2(12.0, 12.0));
        let col = if is_active {
            studio.dark.text
        } else {
            studio.dark.text_secondary
        };
        stage.rect_filled(tile, CornerRadius::same(3), col);
        if is_active {
            stage.line_segment(
                [
                    pos2(ix - 5.0, bar_rect.bottom() - 4.0),
                    pos2(ix + 5.0, bar_rect.bottom() - 4.0),
                ],
                Stroke::new(2.0, studio.dark.accent_cyan),
            );
        }
    }

    // Right system tray mini-icons + clock
    let tray_x = bar_rect.right() - 56.0;
    for (idx, h) in [(0, 4.0), (1, 6.5), (2, 9.0)] {
        let bx = tray_x + (idx as f32) * 3.5;
        stage.line_segment(
            [pos2(bx, cy + 4.5), pos2(bx, cy + 4.5 - h)],
            Stroke::new(1.5, studio.dark.text_secondary),
        );
    }
    stage.text(
        pos2(bar_rect.right() - 12.0, cy),
        Align2::RIGHT_CENTER,
        "12:00",
        FontId::monospace(11.0),
        studio.dark.text,
    );

    // 3. Live Sora Aura 2-line Fluent Telemetry & Utility Widget preview
    let (line1, line2) = build_widget_preview_lines(
        widget,
        &telemetry.system_metrics,
        telemetry.vram_bytes,
        max_fps,
    );
    let font_size = if widget.compact { 9.5 } else { 10.0 };
    let line1_col = if widget.enabled {
        studio.dark.text
    } else {
        studio.dark.text_muted
    };
    let line2_col = if widget.enabled {
        match widget.style {
            TaskbarWidgetStyle::GlassPill => studio.dark.accent_text,
            TaskbarWidgetStyle::MinimalFloating => studio.dark.accent_cyan,
        }
    } else {
        studio.dark.text_muted
    };

    let g1 = painter.layout_no_wrap(line1.clone(), FontId::monospace(font_size), line1_col);
    let g2 = line2
        .as_ref()
        .map(|l2| painter.layout_no_wrap(l2.clone(), FontId::monospace(font_size), line2_col));

    let text_w = g1
        .size()
        .x
        .max(g2.as_ref().map_or(0.0, |g| g.size().x));
    let controls_w = if widget.show_controls { 60.0 } else { 0.0 };
    let horiz_pad = match widget.style {
        TaskbarWidgetStyle::GlassPill => 20.0,
        TaskbarWidgetStyle::MinimalFloating => 12.0,
    };
    let empty_zone_max_w = ((bar_rect.width() * 0.5) - 62.0).max(128.0);
    let pill_w = (text_w + controls_w + horiz_pad).min(empty_zone_max_w);
    let pill_h = 34.0;
    let pill_x = compute_preview_pill_x(
        bar_rect.left(),
        bar_rect.right(),
        pill_w,
        widget.anchor,
        widget.offset_x_px,
    );
    let pill_rect = Rect::from_min_size(pos2(pill_x, cy - pill_h * 0.5), vec2(pill_w, pill_h));

    match widget.style {
        TaskbarWidgetStyle::GlassPill => {
            let [bg_r, bg_g, bg_b, _] = studio.dark.surface_section.to_array();
            let [sky_r, sky_g, sky_b, _] = studio.dark.accent_sky.to_array();
            let pill_alpha = if widget.enabled {
                widget.opacity.max(56)
            } else {
                88
            };
            let pill_fill = Color32::from_rgba_unmultiplied(bg_r, bg_g, bg_b, pill_alpha);
            let pill_rad = CornerRadius::same(11);
            let pill_stroke = if widget.enabled {
                Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 148),
                )
            } else {
                Stroke::new(1.0, studio.dark.border_strong)
            };
            painter.rect_filled(pill_rect, pill_rad, pill_fill);
            painter.rect_stroke(pill_rect, pill_rad, pill_stroke, StrokeKind::Inside);

            // Subtle Fluent top specular glass highlight
            if widget.enabled {
                painter.line_segment(
                    [
                        pos2(pill_rect.left() + 11.0, pill_rect.top() + 1.0),
                        pos2(pill_rect.right() - 11.0, pill_rect.top() + 1.0),
                    ],
                    Stroke::new(
                        1.0,
                        Color32::from_rgba_unmultiplied(sky_r, sky_g, sky_b, 92),
                    ),
                );
            }
        }
        TaskbarWidgetStyle::MinimalFloating => {
            // Borderless crystal-clear floating aesthetic: no capsule fill or outline
        }
    }

    let text_left = match widget.style {
        TaskbarWidgetStyle::GlassPill => pill_rect.left() + 10.0,
        TaskbarWidgetStyle::MinimalFloating => pill_rect.left() + 4.0,
    };
    let text_clip_right = if widget.show_controls && pill_rect.width() > 96.0 {
        pill_rect.right() - 62.0
    } else {
        pill_rect.right() - 6.0
    };
    let text_clip = Rect::from_min_max(
        pos2(pill_rect.left() + 2.0, pill_rect.top() + 1.0),
        pos2(text_clip_right.max(pill_rect.left() + 24.0), pill_rect.bottom() - 1.0),
    );
    let clipped = painter.with_clip_rect(text_clip);

    let [sh_r, sh_g, sh_b, _] = studio.dark.surface_sunken.to_array();
    let shadow_col = Color32::from_rgba_unmultiplied(sh_r, sh_g, sh_b, 215);
    let draw_shadow = widget.style == TaskbarWidgetStyle::MinimalFloating;

    if let Some(g2) = g2 {
        let total_h = g1.size().y + g2.size().y + 1.5;
        let top_y = pill_rect.center().y - total_h * 0.5;
        let p1 = pos2(text_left, top_y);
        let p2 = pos2(text_left, top_y + g1.size().y + 1.5);
        if draw_shadow {
            let s1 = painter.layout_no_wrap(line1, FontId::monospace(font_size), shadow_col);
            let s2 = painter.layout_no_wrap(
                line2.unwrap_or_default(),
                FontId::monospace(font_size),
                shadow_col,
            );
            clipped.galley(p1 + vec2(0.0, 1.0), s1, shadow_col);
            clipped.galley(p2 + vec2(0.0, 1.0), s2, shadow_col);
        }
        clipped.galley(p1, g1, line1_col);
        clipped.galley(p2, g2, line2_col);
    } else {
        let p1 = pos2(text_left, pill_rect.center().y - g1.size().y * 0.5);
        if draw_shadow {
            let s1 = painter.layout_no_wrap(line1, FontId::monospace(font_size), shadow_col);
            clipped.galley(p1 + vec2(0.0, 1.0), s1, shadow_col);
        }
        clipped.galley(p1, g1, line1_col);
    }

    if widget.show_controls && pill_rect.width() > 96.0 {
        if widget.style == TaskbarWidgetStyle::GlassPill {
            let [br, bg, bb, _] = studio.dark.border_strong.to_array();
            let div_x = pill_rect.right() - 58.0;
            painter.line_segment(
                [
                    pos2(div_x, pill_rect.top() + 7.0),
                    pos2(div_x, pill_rect.bottom() - 7.0),
                ],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(br, bg, bb, 150)),
            );
        }
        let icon_col = if widget.enabled {
            studio.dark.accent_cyan
        } else {
            studio.dark.text_muted
        };
        let icons = [
            if telemetry.global_paused {
                Icon::Play
            } else {
                Icon::Pause
            },
            if telemetry.global_muted {
                Icon::VolumeMuted
            } else {
                Icon::VolumeOn
            },
            Icon::SkipForward,
            Icon::ShaderSpark,
        ];
        let mut ix = pill_rect.right() - 12.0;
        for ic in icons.into_iter().rev() {
            let ic_rect = Rect::from_center_size(pos2(ix, pill_rect.center().y), vec2(10.0, 10.0));
            if draw_shadow {
                paint_icon(painter, ic_rect.translate(vec2(0.0, 1.0)), ic, shadow_col);
            }
            paint_icon(painter, ic_rect, ic, icon_col);
            ix -= 13.0;
        }
    }

    // Outer card crisp 1px border
    painter.rect_stroke(
        rect,
        rad_lg,
        Stroke::new(studio.hairline(), p.border_card),
        StrokeKind::Inside,
    );
}

fn render_live_metrics_readout_pill(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    telemetry: &DaemonTelemetry,
    max_fps: f32,
) {
    let m = &telemetry.system_metrics;
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(studio.hairline(), p.border_card))
        .corner_radius(studio.radius_md())
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                metric_inline(ui, p, "CPU", &format!("{:>4.1}%", m.cpu_percent));
                metric_inline(ui, p, "RAM", &format!("{}%", m.ram_percent));
                metric_inline(
                    ui,
                    p,
                    "NET",
                    &format!(
                        "↓{} ↑{}",
                        format_net_rate_compact(m.net_down_bps),
                        format_net_rate_compact(m.net_up_bps)
                    ),
                );
                metric_inline(
                    ui,
                    p,
                    "VRAM/FPS",
                    &format!("{} · {:.0} FPS", format_mb(telemetry.vram_bytes), max_fps.round()),
                );
                if let Some(bat) = m.battery_percent {
                    let ac = if m.on_ac_power { " AC" } else { "" };
                    metric_inline(ui, p, "BAT", &format!("{bat}%{ac}"));
                }
            });
        });
}

fn metric_inline(ui: &mut Ui, p: &ThemePalette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(key).monospace().size(11.5).color(p.text_muted));
        ui.label(
            RichText::new(value)
                .monospace()
                .size(12.0)
                .strong()
                .color(p.accent_text),
        );
    });
}

fn tint_preset_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    preset: TintPreset,
    selected: bool,
) -> egui::Response {
    let fg = if selected {
        p.on_accent_subtle
    } else {
        p.text_secondary
    };
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(preset.name.to_string(), font, fg);
    let desired = vec2(galley.size().x + 32.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), preset.accessible_label)
    });

    if ui.is_rect_visible(rect) {
        let (fill, stroke, text_col) = if selected {
            (
                p.accent_subtle,
                Stroke::new(studio.hairline(), p.accent_royal),
                p.on_accent_subtle,
            )
        } else if resp.hovered() {
            (
                p.surface_hover,
                Stroke::new(studio.hairline(), p.accent_sky),
                p.text,
            )
        } else {
            (
                p.surface_elevated,
                Stroke::new(studio.hairline(), p.border_card),
                p.text_secondary,
            )
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_pill(), fill);
        painter.rect_stroke(rect, studio.radius_pill(), stroke, StrokeKind::Inside);

        let swatch_center = pos2(rect.left() + 13.0, rect.center().y);
        let swatch_col = Color32::from_rgb(preset.rgb[0], preset.rgb[1], preset.rgb[2]);
        painter.circle_filled(swatch_center, 5.5, swatch_col);
        painter.circle_stroke(swatch_center, 5.5, Stroke::new(1.0, p.border_strong));

        painter.galley(
            pos2(rect.left() + 23.0, rect.center().y - galley.size().y * 0.5),
            galley,
            text_col,
        );
    }

    resp
}

fn toggle_row(
    ui: &mut Ui,
    p: &ThemePalette,
    title: &str,
    description: &str,
    value: &mut bool,
    accessible_label: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 56.0).max(160.0));
            ui.label(RichText::new(title).size(13.0).color(p.text));
            ui.label(RichText::new(description).size(11.5).color(p.text_muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, p, value, accessible_label).changed() {
                changed = true;
            }
        });
    });
    changed
}

#[allow(clippy::too_many_arguments)]
fn dynamic_rule_row(
    ui: &mut Ui,
    p: &ThemePalette,
    lang: UiLanguage,
    id_salt: &str,
    title: &str,
    description: &str,
    accessible_label: &str,
    slot: &mut Option<TaskbarRuleAppearance>,
    fallback_rgb: [u8; 3],
    default_acrylic_alpha: u8,
) -> bool {
    let mut current = DynamicRuleChoice::from_appearance(*slot);
    let prev = current;

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 160.0).max(160.0));
            ui.label(RichText::new(title).size(13.0).color(p.text));
            ui.label(RichText::new(description).size(11.5).color(p.text_muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(id_salt)
                .width(132.0)
                .selected_text(current.label_i18n(lang))
                .show_ui(ui, |ui| {
                    for opt in DynamicRuleChoice::DROPDOWN_OPTIONS {
                        ui.selectable_value(&mut current, opt, opt.label_i18n(lang));
                    }
                })
                .response
                .accessible_name(accessible_label);
        });
    });

    if current != prev {
        *slot = current.to_appearance(*slot, fallback_rgb, default_acrylic_alpha);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aura_tint_presets_match_tokens_json_blue_and_black_palette() {
        let studio = StudioTheme::load_embedded().expect("tokens.json");
        let presets = aura_tint_presets(&studio);
        assert_eq!(presets.len(), 5);
        assert_eq!(presets[0].rgb, [0x11, 0x12, 0x15]); // Obsidian Graphite
        assert_eq!(presets[1].rgb, [0x1C, 0x25, 0x38]); // Midnight Slate
        assert_eq!(presets[2].rgb, [0x28, 0x4C, 0xA8]); // Royal Indigo
        assert_eq!(presets[3].rgb, [0x0B, 0x0C, 0x0E]); // Pure Void
        assert_eq!(presets[4].rgb, [0x7C, 0xA8, 0xF5]); // Soft Sky
    }

    #[test]
    fn desktop_style_choice_applies_safe_initial_opacity_and_clamps_acrylic() {
        let mut desktop = TaskbarRuleAppearance::default();
        assert_eq!(desktop.style, TaskbarStyle::Clear);
        assert_eq!(desktop.color_rgba[3], 0);

        apply_desktop_style_choice(&mut desktop, TaskbarStyle::Acrylic);
        assert_eq!(desktop.style, TaskbarStyle::Acrylic);
        assert!(desktop.color_rgba[3] >= 1);
        assert_eq!(desktop.color_rgba[3], 160);

        apply_desktop_style_choice(&mut desktop, TaskbarStyle::Opaque);
        assert_eq!(desktop.style, TaskbarStyle::Opaque);
        assert_eq!(desktop.color_rgba[3], 235);

        apply_desktop_style_choice(&mut desktop, TaskbarStyle::Clear);
        assert_eq!(desktop.style, TaskbarStyle::Clear);
        assert_eq!(desktop.color_rgba[3], 0);
    }

    #[test]
    fn dynamic_rule_choice_round_trips_appearance_options() {
        let fallback = [10, 14, 23];
        assert_eq!(DynamicRuleChoice::from_appearance(None), DynamicRuleChoice::Off);

        let acrylic = DynamicRuleChoice::Acrylic
            .to_appearance(None, fallback, 180)
            .expect("acrylic appearance");
        assert_eq!(acrylic.style, TaskbarStyle::Acrylic);
        assert_eq!(acrylic.color_rgba, [10, 14, 23, 180]);
        assert_eq!(
            DynamicRuleChoice::from_appearance(Some(acrylic)),
            DynamicRuleChoice::Acrylic
        );

        let clear = DynamicRuleChoice::Clear
            .to_appearance(Some(acrylic), fallback, 180)
            .expect("clear appearance");
        assert_eq!(clear.style, TaskbarStyle::Clear);
        assert_eq!(clear.color_rgba[3], 0);

        assert!(
            DynamicRuleChoice::Off
                .to_appearance(Some(clear), fallback, 180)
                .is_none()
        );
    }

    #[test]
    fn architecture_badges_and_compact_rates_format_cleanly() {
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Xaml, true),
            "Win11 XAML · Crystal Clear"
        );
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Xaml, false),
            "Win11 XAML · SWCA"
        );
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Mixed, true),
            "Win11 Mixed · Crystal Clear"
        );
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Mixed, false),
            "Win11 Mixed"
        );
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Classic, false),
            "Win10 Classic"
        );
        assert_eq!(
            architecture_badge_label(TaskbarArchitecture::Unknown, false),
            "Win10 / Win11"
        );
        assert_eq!(format_net_rate_compact(0), "0B");
        assert_eq!(format_net_rate_compact(512_000), "500K");
        assert_eq!(format_net_rate_compact(2_621_440), "2.5M");

        assert_eq!(
            active_style_pill_label(false, true, TaskbarStyle::Normal, TaskbarStyle::Clear),
            ("Active: Native".to_string(), false)
        );
        assert_eq!(
            active_style_pill_label(true, false, TaskbarStyle::Normal, TaskbarStyle::Clear),
            ("Active: Clear".to_string(), false)
        );
        assert_eq!(
            active_style_pill_label(true, true, TaskbarStyle::Clear, TaskbarStyle::Clear),
            ("Active: Clear".to_string(), false)
        );
        assert_eq!(
            active_style_pill_label(true, true, TaskbarStyle::Acrylic, TaskbarStyle::Clear),
            ("Active: Acrylic (Rule)".to_string(), true)
        );
    }

    #[test]
    fn widget_style_options_and_toasts_are_unique_and_canonical() {
        assert_eq!(WIDGET_STYLE_OPTIONS.len(), 2);
        assert_eq!(
            WIDGET_STYLE_OPTIONS[0],
            (
                TaskbarWidgetStyle::GlassPill,
                "Glass Pill",
                "Widget Style: Glass Pill"
            )
        );
        assert_eq!(
            WIDGET_STYLE_OPTIONS[1],
            (
                TaskbarWidgetStyle::MinimalFloating,
                "Minimal Floating",
                "Widget Style: Minimal Floating"
            )
        );
        assert_eq!(
            widget_style_toast(TaskbarWidgetStyle::GlassPill),
            "Widget style: Glass Pill"
        );
        assert_eq!(
            widget_style_toast(TaskbarWidgetStyle::MinimalFloating),
            "Widget style: Minimal Floating"
        );
    }

    #[test]
    fn widget_preview_lines_and_anchor_math_respect_settings() {
        let metrics = SystemMetricsSnapshot {
            cpu_percent: 24.4,
            ram_percent: 58,
            ram_used_bytes: 9 * 1024 * 1024 * 1024,
            ram_total_bytes: 16 * 1024 * 1024 * 1024,
            net_down_bps: 1_572_864,
            net_up_bps: 262_144,
            battery_percent: Some(82),
            on_ac_power: true,
            ..Default::default()
        };
        let mut widget = TaskbarWidgetSettings::default();
        let (l1, l2) = build_widget_preview_lines(&widget, &metrics, 128 * 1024 * 1024, 60.0);
        assert!(l1.contains("CPU 24%"));
        assert!(l1.contains("↓1.5M ↑256K"));
        let l2 = l2.expect("two-line Fluent preview");
        assert!(l2.contains("RAM 58%"));
        assert!(l2.contains("128M/60fps"));

        let (_, idle_l2) = build_widget_preview_lines(&widget, &metrics, 0, 0.0);
        assert!(idle_l2.expect("idle line 2").contains("IDLE"));

        let full = build_widget_preview_text(&widget, &metrics, 128 * 1024 * 1024, 60.0);
        assert!(full.contains("CPU 24%"));
        assert!(full.contains("RAM 58%"));
        assert!(full.contains("↓1.5M ↑256K"));
        assert!(full.contains("128M/60fps"));

        widget.show_network = false;
        widget.show_vram_fps = false;
        let cpu_ram_metrics = SystemMetricsSnapshot {
            cpu_percent: 10.0,
            ram_percent: 74,
            ..metrics
        };
        assert_eq!(
            build_widget_preview_lines(&widget, &cpu_ram_metrics, 0, 0.0),
            ("CPU 10%".to_string(), Some("RAM 74%".to_string()))
        );

        widget.show_network = true;
        widget.show_vram_fps = true;
        widget.compact = true;
        widget.show_battery = true;
        let compact = build_widget_preview_text(&widget, &metrics, 128 * 1024 * 1024, 60.0);
        assert!(compact.contains("C24%"));
        assert!(compact.contains("R58%"));
        assert!(compact.contains("BAT 82%+"));

        let x_left = compute_preview_pill_x(0.0, 500.0, 140.0, TaskbarWidgetAnchor::Left, 0);
        let x_right = compute_preview_pill_x(0.0, 500.0, 140.0, TaskbarWidgetAnchor::Right, 0);
        assert!(x_right > x_left);
        let x_clamped = compute_preview_pill_x(0.0, 500.0, 140.0, TaskbarWidgetAnchor::Left, -600);
        assert!(x_clamped >= 8.0);
    }

    #[test]
    fn taskbar_view_accesskit_hygiene_and_widget_style_buttons() {
        use std::collections::HashSet;

        let studio = StudioTheme::load_embedded().expect("tokens.json");
        let palette = studio.dark;

        for (style, tap_active) in [
            (TaskbarWidgetStyle::GlassPill, true),
            (TaskbarWidgetStyle::MinimalFloating, false),
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut taskbar = TaskbarSettings {
                enabled: true,
                ..TaskbarSettings::default()
            };
            let mut widget = TaskbarWidgetSettings {
                enabled: true,
                style,
                ..TaskbarWidgetSettings::default()
            };
            let mut telemetry = DaemonTelemetry::default();
            telemetry.taskbar_status.architecture = TaskbarArchitecture::Xaml;
            telemetry.taskbar_status.tap_active = tap_active;
            telemetry.taskbar_status.widget_visible = true;
            telemetry.system_metrics.cpu_percent = 10.0;
            telemetry.system_metrics.ram_percent = 74;

            let mut actions = Vec::new();
            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 900.0))),
                ..Default::default()
            };

            let mut full_output = ctx.run_ui(raw_input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    show_taskbar_view(
                        ui,
                        &palette,
                        &studio,
                        UiLanguage::English,
                        &mut taskbar,
                        &mut widget,
                        &telemetry,
                        true,
                        &mut actions,
                    );
                });
            });
            full_output.textures_delta.clear();

            let update = full_output
                .platform_output
                .accesskit_update
                .expect("accesskit update");

            let mut seen_interactive: HashSet<(egui::accesskit::Role, String)> = HashSet::new();
            let mut found_glass = false;
            let mut found_minimal = false;

            for (_id, node) in &update.nodes {
                let role = node.role();
                assert_ne!(
                    role,
                    egui::accesskit::Role::Unknown,
                    "zero Unknown roles allowed in Taskbar view"
                );
                let is_interactive = matches!(
                    role,
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::CheckBox
                        | egui::accesskit::Role::Slider
                        | egui::accesskit::Role::ComboBox
                        | egui::accesskit::Role::TextInput
                );
                if is_interactive {
                    let label = node
                        .label()
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    assert!(
                        !label.is_empty(),
                        "unnamed interactive control found with role {role:?}"
                    );
                    if role == egui::accesskit::Role::Button {
                        if label == "Widget Style: Glass Pill" {
                            found_glass = true;
                        } else if label == "Widget Style: Minimal Floating" {
                            found_minimal = true;
                        }
                    }
                    assert!(
                        seen_interactive.insert((role, label.clone())),
                        "duplicate interactive control ({role:?}, {label:?})"
                    );
                }
            }

            assert!(found_glass, "missing Button `Widget Style: Glass Pill`");
            assert!(
                found_minimal,
                "missing Button `Widget Style: Minimal Floating`"
            );
        }
    }
}
