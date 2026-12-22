//! Desktop Widgets Studio View (`Nav: Widgets`):
//! Wallpaper Engine-inspired 2-pane studio workspace featuring:
//! - Top Studio Header with live active count pill & 7 Curated Designer Desk Presets
//! - Compact 4-chip OLED Telemetry / Status Strip
//! - Left Pane: Responsive 2-column Visual Widget Gallery with bespoke `egui::Painter`
//!   live miniature previews for all 7 `DesktopWidgetKind` items across 5 Card Styles,
//!   6 Accent Palettes, 4 Surface Effects, and 31 Layout Templates
//! - Right Pane: Docked `340px` Widget Inspector (Layout Template, Style/Accent/Effect,
//!   Placement & Behavior, and Widget-Specific Controls), gracefully stacking below `1080px`.
//!
//! Strictly adheres to `ThemePalette` tokens for all studio chrome (zero emojis,
//! 100% unique AccessKit/UIA labels, zero backdrop blur, 0 FPS when idle), while rendering
//! live miniature widget previews and 6 accent swatches with their exact vibrant widget palettes.

use std::path::PathBuf;

use chrono::{Datelike, Local, Timelike};
use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Id, Margin, Modal, Pos2, Rect, RichText, Sense,
    Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use rwe_core::{
    AudioVisualizerMode, ClockTemplate, DaemonTelemetry, DesktopMediaAction, DesktopTimerAction,
    DesktopWidgetInstanceConfig, DesktopWidgetKind, DesktopWidgetStyle, DesktopWidgetsSettings,
    MonitorInfo, MusicTemplate, NetworkBatteryTemplate, SystemMonitorTemplate, TemperatureUnit,
    TimerMode, TimerTemplate, UiLanguage, WeatherCityMatch, WeatherTemplate, WidgetAccentTheme,
    WidgetPackageSummary, WidgetPermission, WidgetSurfaceEffect,
};

use crate::i18n::{UiText, desktop_widget_label_i18n, tr, widget_permission_label_i18n};
use crate::icons::{Icon, icon_for_desktop_widget, paint_icon};
use crate::logic::format_countdown;
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::views::taskbar::format_net_rate_compact;
use crate::widgets::{
    filter_chip, hairline_divider, icon_button, lock_toggle_pill, modal_frame,
    paint_gradient_rounded_rect, primary_button, secondary_button, section_heading, status_pill,
    studio_card, studio_page_header, toggle_switch,
};

/// Persistent UI state for the Desktop Widgets Studio view.
#[derive(Debug, Clone)]
pub struct WidgetsUiState {
    pub selected_kind: DesktopWidgetKind,
    pub weather_search_query: String,
    pub weather_search_results: Vec<WeatherCityMatch>,
    pub weather_searching: bool,
    pub weather_search_error: Option<String>,
    pub clock_quote_draft: String,
    pub clock_quote_synced_from: String,
    pub installed_packages: Vec<WidgetPackageSummary>,
    pub pending_inspect_package: Option<PathBuf>,
    pub pending_reload_packages: bool,
    pub pending_uninstall_package: Option<String>,
}

impl Default for WidgetsUiState {
    fn default() -> Self {
        Self {
            selected_kind: DesktopWidgetKind::ClockCalendar,
            weather_search_query: String::new(),
            weather_search_results: Vec::new(),
            weather_searching: false,
            weather_search_error: None,
            clock_quote_draft: String::new(),
            clock_quote_synced_from: String::new(),
            installed_packages: Vec::new(),
            pending_inspect_package: None,
            pending_reload_packages: false,
            pending_uninstall_package: None,
        }
    }
}

/// Modal state for inspecting and confirming installation of a `.soraw` / `.auraw` widget package.
#[derive(Debug, Clone, Default)]
pub struct WidgetPackageModalState {
    pub open: bool,
    pub source_path: Option<PathBuf>,
    pub validated: Option<WidgetPackageSummary>,
    pub license: String,
    pub validation_error: Option<String>,
    pub force_overwrite: bool,
    pub confirm_install: bool,
}

impl WidgetPackageModalState {
    /// Inspects a `.soraw` / `.auraw` archive or directory offline via `validate_package_path`
    /// and opens the confirmation modal.
    pub fn inspect_path(&mut self, path: PathBuf) {
        self.source_path = Some(path.clone());
        self.force_overwrite = false;
        self.confirm_install = false;
        match rwe_core::widget_pkg::validate_package_path(&path) {
            Ok(pkg) => {
                self.license = pkg.manifest.license.clone();
                self.validated = Some(pkg.summary());
                self.validation_error = None;
            }
            Err(err) => {
                self.license.clear();
                self.validated = None;
                self.validation_error = Some(err.to_string());
            }
        }
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.confirm_install = false;
    }
}

/// Curated Designer Desk Presets exposed in the Studio header and CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskPreset {
    AuraClassic,
    LiquidGlass,
    CyberStudio,
    ZenMinimal,
    AnimeEditorial,
    CrimsonWuxia,
    NeonBlade,
    AllOff,
}

impl DeskPreset {
    /// The 7 curated visual designer desk presets shown in the studio preset bar.
    pub const DESIGNER: [Self; 7] = [
        Self::AuraClassic,
        Self::LiquidGlass,
        Self::CyberStudio,
        Self::ZenMinimal,
        Self::AnimeEditorial,
        Self::CrimsonWuxia,
        Self::NeonBlade,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::AuraClassic => "Aura Classic",
            Self::LiquidGlass => "Liquid Glass",
            Self::CyberStudio => "Cyber Studio",
            Self::ZenMinimal => "Zen Minimal",
            Self::AnimeEditorial => "Anime Editorial",
            Self::CrimsonWuxia => "Crimson Wuxia",
            Self::NeonBlade => "Neon Blade",
            Self::AllOff => "Turn All Off",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::AuraClassic => "aura_classic",
            Self::LiquidGlass => "liquid_glass",
            Self::CyberStudio => "cyber_studio",
            Self::ZenMinimal => "zen_minimal",
            Self::AnimeEditorial => "anime_editorial",
            Self::CrimsonWuxia => "crimson_wuxia",
            Self::NeonBlade => "neon_blade",
            Self::AllOff => "all_off",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::AuraClassic => "Obsidian Glass · Aura Ice · Clock + Music + System",
            Self::LiquidGlass => {
                "Liquid Aurora · Monochrome Frost · Border Shimmer · Hero Clock + Vinyl Music + Weather Badge"
            }
            Self::CyberStudio => {
                "Cyber HUD · Cyber Violet · Audio Glow · Flip Clock + Liquid Orbit + Radial Gauges + Net/Bat"
            }
            Self::ZenMinimal => {
                "Minimal Floating · Emerald Pulse · Breathing Glow · Analog Clock + Focus Timer + Weather Badge"
            }
            Self::AnimeEditorial => {
                "Minimal Floating · Aura Ice · Editorial Poster Clock + Spectrum Deck Music + Horizon Skyline Visualizer"
            }
            Self::CrimsonWuxia => {
                "Minimal Floating · Crimson Rose · Audio Glow · Crimson Editorial Poster + Spectrum Deck Music + Editorial Weather"
            }
            Self::NeonBlade => {
                "Minimal Floating · Aura Ice · Breathing Glow · Script Overlap Clock + Editorial Line Music + Editorial HUD System Monitor"
            }
            Self::AllOff => "Disable all 7 desktop widgets immediately",
        }
    }

    pub const fn accent_theme(self) -> Option<WidgetAccentTheme> {
        match self {
            Self::AuraClassic => Some(WidgetAccentTheme::AuraIce),
            Self::LiquidGlass => Some(WidgetAccentTheme::MonochromeFrost),
            Self::CyberStudio => Some(WidgetAccentTheme::CyberViolet),
            Self::ZenMinimal => Some(WidgetAccentTheme::EmeraldPulse),
            Self::AnimeEditorial => Some(WidgetAccentTheme::AuraIce),
            Self::CrimsonWuxia => Some(WidgetAccentTheme::CrimsonRose),
            Self::NeonBlade => Some(WidgetAccentTheme::AuraIce),
            Self::AllOff => None,
        }
    }

    /// Cue dot palette `(primary, secondary, glow)` for the studio preset button.
    pub const fn cue_palette(self) -> Option<AccentPreviewPalette> {
        match self {
            Self::AnimeEditorial => Some(AccentPreviewPalette {
                primary: Color32::from_rgb(45, 183, 242),
                secondary: Color32::from_rgb(186, 244, 255),
                glow: Color32::from_rgb(140, 231, 255),
            }),
            Self::NeonBlade => Some(AccentPreviewPalette {
                primary: Color32::from_rgb(41, 108, 255),
                secondary: Color32::from_rgb(56, 226, 255),
                glow: Color32::from_rgb(45, 183, 242),
            }),
            other => match other.accent_theme() {
                Some(theme) => Some(accent_preview_palette(theme)),
                None => None,
            },
        }
    }
}

/// Applies a named quick desk preset to `settings` and returns a concise toast message.
pub fn apply_desk_preset(settings: &mut DesktopWidgetsSettings, preset: DeskPreset) -> String {
    settings.ensure_all_kinds();
    match preset {
        DeskPreset::AllOff => {
            for inst in &mut settings.instances {
                inst.enabled = false;
            }
            "Disabled all desktop widgets".to_string()
        }
        other => {
            let _ = settings.apply_preset(other.key());
            format!("Applied widget preset: {}", other.label())
        }
    }
}

/// Exact vibrant preview colors matching the daemon's 6 curated `WidgetAccentTheme` palettes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentPreviewPalette {
    pub primary: Color32,
    pub secondary: Color32,
    pub glow: Color32,
}

/// Resolves calm, pearl-satin luxury preview colors matching the daemon's 6 `WidgetAccentTheme` palettes.
pub const fn accent_preview_palette(theme: WidgetAccentTheme) -> AccentPreviewPalette {
    match theme {
        WidgetAccentTheme::AuraIce => AccentPreviewPalette {
            primary: Color32::from_rgb(91, 135, 245),
            secondary: Color32::from_rgb(207, 224, 255),
            glow: Color32::from_rgb(139, 180, 255),
        },
        WidgetAccentTheme::CyberViolet => AccentPreviewPalette {
            primary: Color32::from_rgb(139, 124, 246),
            secondary: Color32::from_rgb(223, 200, 255),
            glow: Color32::from_rgb(183, 166, 250),
        },
        WidgetAccentTheme::EmeraldPulse => AccentPreviewPalette {
            primary: Color32::from_rgb(52, 168, 127),
            secondary: Color32::from_rgb(167, 240, 211),
            glow: Color32::from_rgb(108, 214, 174),
        },
        WidgetAccentTheme::SolarAmber => AccentPreviewPalette {
            primary: Color32::from_rgb(224, 142, 69),
            secondary: Color32::from_rgb(250, 217, 150),
            glow: Color32::from_rgb(240, 183, 106),
        },
        WidgetAccentTheme::CrimsonRose => AccentPreviewPalette {
            primary: Color32::from_rgb(217, 92, 122),
            secondary: Color32::from_rgb(251, 196, 208),
            glow: Color32::from_rgb(238, 143, 164),
        },
        WidgetAccentTheme::MonochromeFrost => AccentPreviewPalette {
            primary: Color32::from_rgb(158, 166, 184),
            secondary: Color32::from_rgb(244, 246, 250),
            glow: Color32::from_rgb(216, 222, 233),
        },
    }
}

/// Concise style badge label for gallery card footers.
pub const fn style_short_label(style: DesktopWidgetStyle) -> &'static str {
    match style {
        DesktopWidgetStyle::ObsidianGlass => "Obsidian",
        DesktopWidgetStyle::MinimalFloating => "Minimal",
        DesktopWidgetStyle::LiquidAurora => "Aurora",
        DesktopWidgetStyle::CyberHud => "Cyber HUD",
        DesktopWidgetStyle::NeonOutline => "Neon",
    }
}

/// Short subtitle describing each of the 5 card styles in the Inspector.
pub const fn style_description(style: DesktopWidgetStyle) -> &'static str {
    match style {
        DesktopWidgetStyle::ObsidianGlass => "Smoked frosted glass",
        DesktopWidgetStyle::MinimalFloating => "Frameless clean overlay",
        DesktopWidgetStyle::LiquidAurora => "Soft dual-tone silk glass",
        DesktopWidgetStyle::CyberHud => "Chamfered precision frame",
        DesktopWidgetStyle::NeonOutline => "Satin luminous rim",
    }
}

pub const fn style_description_i18n(style: DesktopWidgetStyle, lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::English => style_description(style),
        UiLanguage::Vietnamese => match style {
            DesktopWidgetStyle::ObsidianGlass => "Kính mờ khói tinh tế",
            DesktopWidgetStyle::MinimalFloating => "Nổi tối giản không khung",
            DesktopWidgetStyle::LiquidAurora => "Kính lụa cực quang dịu",
            DesktopWidgetStyle::CyberHud => "Khung vát cạnh kỹ thuật",
            DesktopWidgetStyle::NeonOutline => "Viền sáng lụa mảnh",
        },
    }
}

/// Returns the human-readable display label of the active template for `kind`.
pub const fn active_template_label(
    kind: DesktopWidgetKind,
    settings: &DesktopWidgetsSettings,
) -> &'static str {
    match kind {
        DesktopWidgetKind::Music => settings.music.template.display_label(),
        DesktopWidgetKind::ClockCalendar => settings.clock.template.display_label(),
        DesktopWidgetKind::Weather => settings.weather.template.display_label(),
        DesktopWidgetKind::SystemMonitor => settings.system_monitor.template.display_label(),
        DesktopWidgetKind::AudioVisualizer => settings.audio_visualizer.mode.display_label(),
        DesktopWidgetKind::NetworkBattery => settings.network_battery.template.display_label(),
        DesktopWidgetKind::CountdownTimer => settings.timer.template.display_label(),
    }
}

/// Corner snap anchor options for quick placement inside the target monitor's work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl SnapCorner {
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::TopLeft => "TL",
            Self::TopRight => "TR",
            Self::BottomLeft => "BL",
            Self::BottomRight => "BR",
        }
    }

    pub const fn accessible_label(self) -> &'static str {
        match self {
            Self::TopLeft => "Snap Top-Left",
            Self::TopRight => "Snap Top-Right",
            Self::BottomLeft => "Snap Bottom-Left",
            Self::BottomRight => "Snap Bottom-Right",
        }
    }
}

/// Template-aware nominal widget footprint `(width_px, height_px)` at `scale = 1.0`,
/// matching the daemon's Direct2D `base_size_dip` dimensions for accurate corner snapping.
pub const fn nominal_widget_size(
    kind: DesktopWidgetKind,
    settings: &DesktopWidgetsSettings,
) -> (i32, i32) {
    match kind {
        DesktopWidgetKind::Music => match settings.music.template {
            MusicTemplate::GlassCard => (304, 96),
            MusicTemplate::VinylSpin => (320, 104),
            MusicTemplate::CompactPill => (284, 54),
            MusicTemplate::SpectrumDeck => (316, 146),
            MusicTemplate::EditorialLine => (312, 106),
        },
        DesktopWidgetKind::ClockCalendar => match settings.clock.template {
            ClockTemplate::ModernCard => {
                if settings.clock.show_calendar_grid {
                    (252, 242)
                } else {
                    (252, 94)
                }
            }
            ClockTemplate::AnalogMinimal => (212, 236),
            ClockTemplate::FlipRetro => {
                if settings.clock.show_calendar_grid {
                    (264, 254)
                } else {
                    (264, 132)
                }
            }
            ClockTemplate::TypographicHero => (220, 168),
            ClockTemplate::EditorialPoster => (244, 138),
            ClockTemplate::ScriptOverlap => (256, 124),
            ClockTemplate::WideDayQuote => (336, 98),
            ClockTemplate::VerticalEditorial => (132, 252),
        },
        DesktopWidgetKind::Weather => match settings.weather.template {
            WeatherTemplate::ForecastCard => (264, 148),
            WeatherTemplate::MinimalBadge => (224, 82),
            WeatherTemplate::EditorialWeather => (248, 116),
        },
        DesktopWidgetKind::SystemMonitor => match settings.system_monitor.template {
            SystemMonitorTemplate::SparklineDeck => (276, 164),
            SystemMonitorTemplate::RadialGauges => (288, 132),
            SystemMonitorTemplate::CompactTelemetry => (284, 62),
            SystemMonitorTemplate::EditorialHud => (228, 148),
        },
        DesktopWidgetKind::AudioVisualizer => match settings.audio_visualizer.mode {
            AudioVisualizerMode::LiquidOrbit => (212, 212),
            AudioVisualizerMode::RibbonEqualizer | AudioVisualizerMode::HorizonSkyline => {
                (348, 104)
            }
            AudioVisualizerMode::SpectrumBars
            | AudioVisualizerMode::MirroredWave
            | AudioVisualizerMode::NeonArc => (348, 100),
        },
        DesktopWidgetKind::NetworkBattery => match settings.network_battery.template {
            NetworkBatteryTemplate::DualDeck => (264, 138),
            NetworkBatteryTemplate::SlimCapsule => (284, 58),
        },
        DesktopWidgetKind::CountdownTimer => match settings.timer.template {
            TimerTemplate::RadialRing => (264, 152),
            TimerTemplate::FocusBanner => (300, 84),
            TimerTemplate::EditorialClock => (268, 122),
        },
    }
}

/// Computes a clean, work-area-relative `(x_px, y_px)` coordinate when snapping `kind` to `corner`.
pub fn compute_corner_snap_position(
    kind: DesktopWidgetKind,
    settings: &DesktopWidgetsSettings,
    scale: f32,
    corner: SnapCorner,
    target_monitor: Option<&MonitorInfo>,
) -> (i32, i32) {
    let mon_w = target_monitor
        .map(|m| if m.work_width > 0 { m.work_width } else { m.width } as i32)
        .unwrap_or(1920)
        .max(640);
    let mon_h = target_monitor
        .map(|m| {
            if m.work_height > 0 {
                m.work_height as i32
            } else {
                (m.height as i32).saturating_sub(48)
            }
        })
        .unwrap_or(1032)
        .max(480);
    let (base_w, base_h) = nominal_widget_size(kind, settings);
    let s = scale.clamp(0.75, 1.50);
    let w = ((base_w as f32) * s).round() as i32;
    let h = ((base_h as f32) * s).round() as i32;
    const MARGIN: i32 = 28;

    let right_x = (mon_w - w - MARGIN).max(MARGIN);
    let bottom_y = (mon_h - h - MARGIN).max(MARGIN);

    match corner {
        SnapCorner::TopLeft => (MARGIN, MARGIN),
        SnapCorner::TopRight => (right_x, MARGIN),
        SnapCorner::BottomLeft => (MARGIN, bottom_y),
        SnapCorner::BottomRight => (right_x, bottom_y),
    }
}

/// Formats a Celsius temperature reading in the user's preferred [`TemperatureUnit`].
pub fn format_temperature(temp_c: f32, unit: TemperatureUnit) -> String {
    match unit {
        TemperatureUnit::Celsius => format!("{:.0}°C", temp_c.round()),
        TemperatureUnit::Fahrenheit => format!("{:.0}°F", (temp_c * 9.0 / 5.0 + 32.0).round()),
    }
}

/// Returns a color with alpha replaced, strictly derived from a `ThemePalette` token.
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let [r, g, b, _] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

#[allow(clippy::too_many_arguments)]
pub fn show_widgets_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    ui_state: &mut WidgetsUiState,
    settings: &mut DesktopWidgetsSettings,
    monitors: &[MonitorInfo],
    telemetry: &DaemonTelemetry,
    daemon_online: bool,
    actions: &mut Vec<ViewAction>,
) {
    settings.ensure_all_kinds();
    let t = UiText::for_lang(lang);
    let active_count = settings.instances.iter().filter(|i| i.enabled).count();

    egui::ScrollArea::vertical()
        .id_salt("desktop_widgets_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;

                // ============================================================
                // 1. Top Studio Header with Lock Layout Pill, Reset Positions & Active Count
                // ============================================================
                studio_page_header(ui, p, t.dw_page_title, t.dw_page_subtitle, |ui| {
                    if secondary_button(ui, p, studio, t.dw_reset_positions, Some(Icon::Reset))
                        .accessible_name("Reset Desktop Widget Positions")
                        .clicked()
                    {
                        let _ = settings.apply_preset("reset_positions");
                        actions.push(ViewAction::ResetDesktopWidgetLayout);
                    }

                    // Prominent Global Lock Layout Toggle Pill (Icon::Lock / Icon::Unlock)
                    let lock_lbl = if settings.layout_locked {
                        t.dw_layout_locked
                    } else {
                        t.dw_lock_layout
                    };
                    let lock_tip = if settings.layout_locked {
                        t.dw_unlock_layout_tip
                    } else {
                        t.dw_lock_layout_tip
                    };
                    if lock_toggle_pill(
                        ui,
                        p,
                        studio,
                        settings.layout_locked,
                        lock_lbl,
                        lock_lbl,
                        lock_tip,
                    )
                    .clicked()
                    {
                        settings.layout_locked = !settings.layout_locked;
                        let toast = if settings.layout_locked {
                            t.dw_toast_layout_locked
                        } else {
                            t.dw_toast_layout_unlocked
                        };
                        actions.push(ViewAction::UpdateDesktopWidgets {
                            config: settings.clone().clamped(),
                            toast: Some(toast.to_string()),
                            throttled: false,
                            release_commit: true,
                        });
                    }

                    if !daemon_online {
                        status_pill(
                            ui,
                            studio,
                            Icon::AlertTriangle,
                            t.dw_offline_preview,
                            p.warning_subtle,
                            p.on_warning_subtle,
                        );
                    }

                    let (pill_bg, pill_fg) = if active_count > 0 {
                        (p.accent_subtle, p.on_accent_subtle)
                    } else {
                        (p.surface_elevated, p.text_muted)
                    };
                    status_pill(
                        ui,
                        studio,
                        Icon::Widgets,
                        &format!("{active_count} / 7 {}", t.dw_active_suffix),
                        pill_bg,
                        pill_fg,
                    );
                });

                // Curated Designer Desk Presets row
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(
                        RichText::new(t.dw_presets_eyebrow)
                            .size(11.0)
                            .strong()
                            .color(p.accent_eyebrow),
                    );
                    for preset in DeskPreset::DESIGNER {
                        let resp = designer_preset_button(ui, p, studio, preset)
                            .on_hover_text(preset.description());
                        if resp.clicked() {
                            let msg = apply_desk_preset(settings, preset);
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: Some(msg),
                                throttled: false,
                                release_commit: true,
                            });
                        }
                    }
                    if secondary_button(ui, p, studio, t.dw_turn_all_off, None)
                        .accessible_name(format!("Widget Preset: {}", DeskPreset::AllOff.label()))
                        .on_hover_text(DeskPreset::AllOff.description())
                        .clicked()
                    {
                        let msg = apply_desk_preset(settings, DeskPreset::AllOff);
                        actions.push(ViewAction::UpdateDesktopWidgets {
                            config: settings.clone().clamped(),
                            toast: Some(msg),
                            throttled: false,
                            release_commit: true,
                        });
                    }
                });

                // ============================================================
                // 2. Live Telemetry / Status Strip (Compact 4-chip OLED bar)
                // ============================================================
                render_live_telemetry_strip(ui, p, studio, lang, settings, telemetry);

                // ============================================================
                // 3. 2-Pane Wallpaper Engine Studio Workspace
                //    Side-by-side when stage >= 760px (~1080px+ window),
                //    stacked cleanly on narrow viewports (960px–1079px).
                // ============================================================
                let avail_w = ui.available_width();
                let inspector_w = 340.0;
                let pane_gap = 14.0;
                let side_by_side = avail_w >= 760.0;

                if side_by_side {
                    let gallery_w = (avail_w - inspector_w - pane_gap).max(380.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = pane_gap;
                        ui.allocate_ui_with_layout(
                            vec2(gallery_w, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                render_widget_gallery_grid(
                                    ui, p, studio, lang, ui_state, settings, monitors, telemetry,
                                    gallery_w, actions,
                                );
                            },
                        );
                        ui.allocate_ui_with_layout(
                            vec2(inspector_w, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                render_widget_inspector(
                                    ui, p, studio, lang, ui_state, settings, monitors, telemetry,
                                    actions,
                                );
                            },
                        );
                    });
                } else {
                    render_widget_gallery_grid(
                        ui, p, studio, lang, ui_state, settings, monitors, telemetry, avail_w,
                        actions,
                    );
                    ui.add_space(4.0);
                    render_widget_inspector(
                        ui, p, studio, lang, ui_state, settings, monitors, telemetry, actions,
                    );
                }

                // ============================================================
                // 4. Declarative Widget Packages (.soraw) Management Card
                // ============================================================
                ui.add_space(4.0);
                render_widget_packages_card(ui, p, studio, lang, ui_state);
            });
        });
}

fn permission_icon(perm: WidgetPermission) -> Icon {
    match perm {
        WidgetPermission::Network => Icon::Network,
        WidgetPermission::Audio => Icon::AudioWave,
        WidgetPermission::Media => Icon::Music,
        WidgetPermission::SystemStats => Icon::Cpu,
        WidgetPermission::Location => Icon::Globe,
    }
}

fn render_widget_packages_card(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    ui_state: &mut WidgetsUiState,
) {
    let t = UiText::for_lang(lang);
    let builtin_count = ui_state
        .installed_packages
        .iter()
        .filter(|pkg| pkg.is_builtin)
        .count();
    let custom_count = ui_state
        .installed_packages
        .iter()
        .filter(|pkg| !pkg.is_builtin)
        .count();

    studio_card(ui, p, studio, 14, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.spacing_mut().item_spacing.y = 6.0;
            section_heading(ui, p, t.dw_pkg_sec_title);

            status_pill(
                ui,
                studio,
                Icon::Widgets,
                &format!("{}: {builtin_count}", t.dw_pkg_builtin_label),
                p.surface_elevated,
                p.text_secondary,
            );
            let (custom_bg, custom_fg) = if custom_count > 0 {
                (p.accent_subtle, p.on_accent_subtle)
            } else {
                (p.surface_elevated, p.text_muted)
            };
            status_pill(
                ui,
                studio,
                Icon::Sparkles,
                &format!("{}: {custom_count}", t.dw_pkg_custom_label),
                custom_bg,
                custom_fg,
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if secondary_button(ui, p, studio, t.dw_pkg_reload_btn, Some(Icon::Refresh))
                    .accessible_name(t.dw_pkg_reload_btn)
                    .clicked()
                {
                    ui_state.pending_reload_packages = true;
                }
                if primary_button(ui, p, studio, t.dw_pkg_import_btn, Some(Icon::Plus))
                    .accessible_name(t.dw_pkg_import_btn)
                    .clicked()
                {
                    #[cfg(not(test))]
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Sora Aura Widget Package", &["soraw", "auraw"])
                            .pick_file()
                        {
                            ui_state.pending_inspect_package = Some(path);
                        }
                    }
                }
            });
        });

        ui.label(
            RichText::new(t.dw_pkg_sec_subtitle)
                .size(12.0)
                .color(p.text_secondary),
        );

        hairline_divider(ui, p);

        if ui_state.installed_packages.is_empty() {
            ui.label(
                RichText::new(t.dw_pkg_empty)
                    .size(12.0)
                    .color(p.text_muted),
            );
        } else {
            let mut uninstall_requested: Option<String> = None;
            for pkg in &ui_state.installed_packages {
                let display_name = match lang {
                    UiLanguage::Vietnamese => &pkg.name_vi,
                    UiLanguage::English => &pkg.name_en,
                };
                Frame::new()
                    .fill(p.surface_section)
                    .stroke(Stroke::new(studio.hairline(), p.border))
                    .corner_radius(studio.radius_sm())
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.spacing_mut().item_spacing.y = 4.0;

                            ui.label(
                                RichText::new(display_name)
                                    .size(13.0)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(format!("{} · v{}", pkg.id, pkg.version))
                                    .font(FontId::monospace(11.0))
                                    .color(p.text_muted),
                            );

                            if pkg.is_builtin {
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::CheckCircle,
                                    t.dw_pkg_builtin_label,
                                    p.info_subtle,
                                    p.on_info_subtle,
                                );
                            } else {
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::Sparkles,
                                    t.dw_pkg_custom_label,
                                    p.accent_subtle,
                                    p.on_accent_subtle,
                                );
                            }

                            if pkg.signed {
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::CheckCircle,
                                    t.dw_pkg_signed_badge,
                                    p.success_subtle,
                                    p.on_success_subtle,
                                );
                            } else {
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::AlertTriangle,
                                    t.dw_pkg_unsigned_badge,
                                    p.warning_subtle,
                                    p.on_warning_subtle,
                                );
                            }

                            for &perm in &pkg.permissions {
                                status_pill(
                                    ui,
                                    studio,
                                    permission_icon(perm),
                                    widget_permission_label_i18n(perm, lang),
                                    p.surface_elevated,
                                    p.text_secondary,
                                );
                            }

                            if !pkg.is_builtin {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let a11y_label =
                                            format!("{}: {}", t.dw_pkg_uninstall_btn, pkg.id);
                                        if secondary_button(
                                            ui,
                                            p,
                                            studio,
                                            t.dw_pkg_uninstall_btn,
                                            Some(Icon::Trash),
                                        )
                                        .accessible_name(a11y_label)
                                        .clicked()
                                        {
                                            uninstall_requested = Some(pkg.id.clone());
                                        }
                                    },
                                );
                            }
                        });
                    });
            }
            if let Some(id) = uninstall_requested {
                ui_state.pending_uninstall_package = Some(id);
            }
        }
    });
}

/// Renders the drag-and-drop / file-picker `.soraw` widget package confirmation modal.
pub fn show_widget_package_install_modal(
    ctx: &egui::Context,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut WidgetPackageModalState,
) {
    if !state.open {
        return;
    }
    let t = UiText::for_lang(lang);

    let modal_resp = Modal::new(Id::unique("widget_package_install_modal"))
        .backdrop_color(p.modal_scrim())
        .frame(modal_frame(p, studio))
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.spacing_mut().item_spacing.y = 10.0;

            // Header
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t.dw_pkg_modal_title)
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        p,
                        studio,
                        Icon::Close,
                        false,
                        28.0,
                        t.dw_pkg_modal_close_tip,
                    )
                    .clicked()
                    {
                        state.close();
                    }
                });
            });

            if let Some(ref src) = state.source_path {
                ui.label(
                    RichText::new(src.display().to_string())
                        .font(FontId::monospace(11.0))
                        .color(p.text_muted),
                );
            }

            if let Some(ref err_msg) = state.validation_error {
                // Invalid package error card — blocks installation
                Frame::new()
                    .fill(p.danger_subtle)
                    .stroke(Stroke::new(studio.hairline(), p.danger))
                    .corner_radius(studio.radius_md())
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.horizontal(|ui| {
                            crate::icons::paint_icon_widget(
                                ui,
                                Icon::ErrorCircle,
                                16.0,
                                p.on_danger_subtle,
                            );
                            ui.label(
                                RichText::new(t.dw_pkg_invalid_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.on_danger_subtle),
                            );
                        });
                        ui.label(
                            RichText::new(t.dw_pkg_invalid_desc)
                                .size(12.0)
                                .color(p.on_danger_subtle),
                        );
                        ui.label(
                            RichText::new(err_msg)
                                .font(FontId::monospace(11.5))
                                .color(p.text),
                        );
                    });
            } else if let Some(ref pkg) = state.validated {
                let pkg_name = match lang {
                    UiLanguage::Vietnamese => &pkg.name_vi,
                    UiLanguage::English => &pkg.name_en,
                };
                let pkg_desc = match lang {
                    UiLanguage::Vietnamese => &pkg.description_vi,
                    UiLanguage::English => &pkg.description_en,
                };

                // Metadata card
                Frame::new()
                    .fill(p.surface_section)
                    .stroke(Stroke::new(studio.hairline(), p.border))
                    .corner_radius(studio.radius_md())
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.label(
                            RichText::new(pkg_name)
                                .size(15.0)
                                .strong()
                                .color(p.text),
                        );
                        if !pkg_desc.trim().is_empty() {
                            ui.label(
                                RichText::new(pkg_desc)
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        }

                        egui::Grid::new("widget_pkg_meta_grid")
                            .num_columns(2)
                            .spacing([12.0, 4.0])
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(t.dw_pkg_label_id)
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new(&pkg.id)
                                        .font(FontId::monospace(12.0))
                                        .color(p.text),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new(t.dw_pkg_label_version)
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new(format!("v{}", pkg.version))
                                        .font(FontId::monospace(12.0))
                                        .color(p.text),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new(t.dw_pkg_label_author)
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                ui.label(RichText::new(&pkg.author).size(12.0).color(p.text));
                                ui.end_row();

                                ui.label(
                                    RichText::new(t.dw_pkg_label_license)
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new(if state.license.is_empty() {
                                        "MIT"
                                    } else {
                                        state.license.as_str()
                                    })
                                    .size(12.0)
                                    .color(p.text),
                                );
                                ui.end_row();

                                ui.label(
                                    RichText::new(t.dw_pkg_label_category)
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new(pkg.category.as_str())
                                        .font(FontId::monospace(11.5))
                                        .color(p.text_secondary),
                                );
                                ui.end_row();
                            });

                        hairline_divider(ui, p);

                        // Permissions chips
                        ui.label(
                            RichText::new(t.dw_pkg_label_permissions)
                                .size(11.5)
                                .strong()
                                .color(p.accent_eyebrow),
                        );
                        if pkg.permissions.is_empty() {
                            ui.label(
                                RichText::new(t.dw_pkg_no_permissions)
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for &perm in &pkg.permissions {
                                    status_pill(
                                        ui,
                                        studio,
                                        permission_icon(perm),
                                        widget_permission_label_i18n(perm, lang),
                                        p.accent_subtle,
                                        p.on_accent_subtle,
                                    );
                                }
                            });
                        }

                        hairline_divider(ui, p);

                        // BLAKE3 Checksum
                        ui.label(
                            RichText::new(t.dw_pkg_label_checksum)
                                .size(11.5)
                                .strong()
                                .color(p.text_muted),
                        );
                        ui.label(
                            RichText::new(&pkg.blake3_hex)
                                .font(FontId::monospace(11.0))
                                .color(p.text_secondary),
                        );
                    });

                // Explicit Unsigned Package Warning Banner
                if !pkg.signed {
                    Frame::new()
                        .fill(p.warning_subtle)
                        .stroke(Stroke::new(studio.hairline(), p.warning))
                        .corner_radius(studio.radius_md())
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.horizontal(|ui| {
                                crate::icons::paint_icon_widget(
                                    ui,
                                    Icon::AlertTriangle,
                                    16.0,
                                    p.on_warning_subtle,
                                );
                                ui.label(
                                    RichText::new(t.dw_pkg_unsigned_title)
                                        .size(13.0)
                                        .strong()
                                        .color(p.on_warning_subtle),
                                );
                            });
                            ui.label(
                                RichText::new(t.dw_pkg_unsigned_desc)
                                    .size(12.0)
                                    .color(p.on_warning_subtle),
                            );
                        });
                }

                ui.checkbox(&mut state.force_overwrite, t.dw_pkg_overwrite_checkbox);
            }

            // Footer actions
            let can_install = state.validated.is_some() && state.validation_error.is_none();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(can_install, |ui| {
                        if primary_button(
                            ui,
                            p,
                            studio,
                            t.dw_pkg_btn_install,
                            Some(Icon::Download),
                        )
                        .accessible_name(t.dw_pkg_btn_install)
                        .clicked()
                        {
                            state.confirm_install = true;
                        }
                    });
                    if secondary_button(ui, p, studio, t.dw_pkg_btn_cancel, None)
                        .accessible_name(t.dw_pkg_btn_cancel)
                        .clicked()
                    {
                        state.close();
                    }
                });
            });
        });

    if modal_resp.should_close() {
        state.close();
    }
}

fn render_live_telemetry_strip(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    settings: &DesktopWidgetsSettings,
    telemetry: &DaemonTelemetry,
) {
    let dw = &telemetry.desktop_widgets_status;

    let music_text = match &dw.music_title {
        Some(title) if !title.trim().is_empty() => {
            let truncated = truncate_label(title, 22);
            match lang {
                UiLanguage::Vietnamese => format!("Nhạc: {truncated}"),
                UiLanguage::English => format!("Music: {truncated}"),
            }
        }
        _ => tr(lang, "Nhạc: Đang nghỉ", "Music: Idle").to_string(),
    };
    let (music_bg, music_fg) = if dw.music_playing {
        (p.accent_subtle, p.on_accent_subtle)
    } else {
        (p.surface_elevated, p.text_secondary)
    };

    let weather_text = match (&settings.weather.city_name.trim(), dw.weather_temp_c) {
        (city, Some(temp_c)) if !city.is_empty() => {
            let short_city = truncate_label(city, 16);
            format!(
                "{short_city} · {}",
                format_temperature(temp_c, settings.weather.unit)
            )
        }
        (city, None) if !city.is_empty() => match lang {
            UiLanguage::Vietnamese => format!("Thời tiết: {}", truncate_label(city, 16)),
            UiLanguage::English => format!("Weather: {}", truncate_label(city, 16)),
        },
        _ => tr(lang, "Thời tiết: Chưa chọn", "Weather: Not set").to_string(),
    };
    let (weather_bg, weather_fg) = if dw.weather_temp_c.is_some() {
        (p.info_subtle, p.on_info_subtle)
    } else {
        (p.surface_elevated, p.text_secondary)
    };

    let (audio_text, audio_bg, audio_fg) = if dw.audio_active {
        (
            tr(lang, "Âm thanh: 16 băng trực tiếp", "Audio: Live 16-band"),
            p.success_subtle,
            p.on_success_subtle,
        )
    } else {
        (
            tr(lang, "Âm thanh: Im lặng (0 FPS)", "Audio: Silent (0 FPS)"),
            p.surface_elevated,
            p.text_secondary,
        )
    };

    let timer_secs = if dw.timer_running || dw.timer_remaining_secs > 0 {
        u64::from(dw.timer_remaining_secs)
    } else {
        u64::from(settings.timer.countdown_secs)
    };
    let timer_state = if dw.timer_finished {
        tr(lang, "Xong", "Done")
    } else if dw.timer_running {
        tr(lang, "Đang chạy", "Live")
    } else {
        tr(lang, "Chờ", "Idle")
    };
    let timer_text = match lang {
        UiLanguage::Vietnamese => format!("Hẹn giờ: {} ({timer_state})", format_countdown(timer_secs)),
        UiLanguage::English => format!("Timer: {} ({timer_state})", format_countdown(timer_secs)),
    };
    let (timer_bg, timer_fg) = if dw.timer_finished {
        (p.warning_subtle, p.on_warning_subtle)
    } else if dw.timer_running {
        (p.accent_subtle, p.on_accent_subtle)
    } else {
        (p.surface_elevated, p.text_secondary)
    };

    Frame::new()
        .fill(p.surface_section)
        .stroke(Stroke::new(studio.hairline(), p.border))
        .corner_radius(studio.radius_md())
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.spacing_mut().item_spacing.y = 6.0;
                status_pill(ui, studio, Icon::Music, &music_text, music_bg, music_fg);
                status_pill(
                    ui,
                    studio,
                    Icon::Weather,
                    &weather_text,
                    weather_bg,
                    weather_fg,
                );
                status_pill(
                    ui,
                    studio,
                    Icon::AudioWave,
                    audio_text,
                    audio_bg,
                    audio_fg,
                );
                status_pill(ui, studio, Icon::Timer, &timer_text, timer_bg, timer_fg);
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_widget_gallery_grid(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    ui_state: &mut WidgetsUiState,
    settings: &mut DesktopWidgetsSettings,
    monitors: &[MonitorInfo],
    telemetry: &DaemonTelemetry,
    avail_w: f32,
    actions: &mut Vec<ViewAction>,
) {
    let gutter = 12.0;
    let cols = if avail_w >= 460.0 { 2 } else { 1 };
    let card_w = ((avail_w - gutter * ((cols - 1) as f32)) / (cols as f32)).max(210.0);

    let kinds = DesktopWidgetKind::ALL;
    for chunk in kinds.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gutter;
            for &kind in chunk {
                let selected = ui_state.selected_kind == kind;
                let inst = settings.instance(kind).cloned().unwrap_or_else(|| {
                    DesktopWidgetInstanceConfig::default_for(kind)
                });
                let (clicked_card, toggled_enabled) = render_widget_gallery_card(
                    ui, p, studio, lang, kind, &inst, settings, monitors, telemetry, card_w,
                    selected,
                );
                if clicked_card {
                    ui_state.selected_kind = kind;
                }
                if let Some(new_enabled) = toggled_enabled {
                    ui_state.selected_kind = kind;
                    settings.instance_mut(kind).enabled = new_enabled;
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(format!(
                            "{} {}",
                            desktop_widget_label_i18n(kind, lang),
                            if new_enabled { "ON" } else { "OFF" }
                        )),
                        throttled: false,
                        release_commit: true,
                    });
                }
            }
        });
        ui.add_space(4.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_widget_gallery_card(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    kind: DesktopWidgetKind,
    inst: &DesktopWidgetInstanceConfig,
    settings: &DesktopWidgetsSettings,
    monitors: &[MonitorInfo],
    telemetry: &DaemonTelemetry,
    card_w: f32,
    selected: bool,
) -> (bool, Option<bool>) {
    let kind_label = desktop_widget_label_i18n(kind, lang);
    let card_h = 176.0;
    let (card_rect, card_resp) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
    card_resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Select widget: {kind_label}"),
        )
    });

    let radius = studio.radius_lg();
    let painter = ui.painter();
    let accent = accent_preview_palette(inst.accent_theme);

    // Card shell background + Wallpaper Engine glowing active border (strictly ThemePalette chrome)
    let card_fill = if selected {
        p.surface
    } else if card_resp.hovered() {
        p.surface_hover
    } else {
        p.surface_section
    };
    painter.rect_filled(card_rect, radius, card_fill);

    if selected {
        painter.rect_stroke(
            card_rect,
            radius,
            Stroke::new(2.0, p.accent),
            StrokeKind::Inside,
        );
        // Inner cyan hairline sheen for Sora Aura signature precision
        painter.rect_stroke(
            card_rect.shrink(1.5),
            CornerRadius::same(studio.tokens.radius.lg.saturating_sub(1)),
            Stroke::new(0.75, with_alpha(p.accent_cyan, 140)),
            StrokeKind::Inside,
        );
    } else if card_resp.hovered() {
        painter.rect_stroke(
            card_rect,
            radius,
            Stroke::new(studio.hairline(), p.accent_sky),
            StrokeKind::Inside,
        );
    } else {
        painter.rect_stroke(
            card_rect,
            radius,
            Stroke::new(studio.hairline(), p.border),
            StrokeKind::Inside,
        );
    }

    // Top Mini-Stage (~100px height)
    let stage_rect = Rect::from_min_max(
        pos2(card_rect.left() + 8.0, card_rect.top() + 8.0),
        pos2(card_rect.right() - 8.0, card_rect.top() + 108.0),
    );
    paint_widget_mini_stage(painter, stage_rect, p, studio, kind, inst, settings, telemetry);

    // Subtle surface effect cue micro-pill on top-left of mini-stage when active
    if let Some(effect_tag) = match inst.surface_effect {
        WidgetSurfaceEffect::None => None,
        WidgetSurfaceEffect::BreathingGlow => Some("GLOW"),
        WidgetSurfaceEffect::BorderShimmer => Some("SHIMMER"),
        WidgetSurfaceEffect::AudioReactiveGlow => Some("AUDIO"),
    } {
        let fx_w = if effect_tag.len() > 5 { 46.0 } else { 36.0 };
        let fx_rect = Rect::from_min_size(
            pos2(stage_rect.left() + 6.0, stage_rect.top() + 6.0),
            vec2(fx_w, 14.0),
        );
        painter.rect_filled(fx_rect, studio.radius_pill(), with_alpha(p.surface_sunken, 210));
        painter.rect_stroke(
            fx_rect,
            studio.radius_pill(),
            Stroke::new(0.75, with_alpha(accent.glow, 175)),
            StrokeKind::Inside,
        );
        painter.text(
            fx_rect.center(),
            Align2::CENTER_CENTER,
            effect_tag,
            FontId::monospace(8.0),
            accent.secondary,
        );
    }

    // Active status dot badge on top-right of mini-stage
    if inst.enabled {
        let pill_rect = Rect::from_min_size(
            pos2(stage_rect.right() - 48.0, stage_rect.top() + 6.0),
            vec2(42.0, 16.0),
        );
        painter.rect_filled(pill_rect, studio.radius_pill(), p.accent_subtle);
        painter.rect_stroke(
            pill_rect,
            studio.radius_pill(),
            Stroke::new(0.75, p.accent_royal),
            StrokeKind::Inside,
        );
        painter.circle_filled(
            pos2(pill_rect.left() + 8.0, pill_rect.center().y),
            2.8,
            p.accent_cyan,
        );
        painter.text(
            pos2(pill_rect.left() + 15.0, pill_rect.center().y),
            Align2::LEFT_CENTER,
            "LIVE",
            FontId::monospace(9.0),
            p.on_accent_subtle,
        );
    }

    // Footer region
    let footer_top = stage_rect.bottom() + 9.0;
    let icon_center = pos2(card_rect.left() + 22.0, footer_top + 14.0);
    let icon_bg_rect = Rect::from_center_size(icon_center, vec2(26.0, 26.0));
    painter.rect_filled(
        icon_bg_rect,
        studio.radius_sm(),
        if selected || inst.enabled {
            p.accent_subtle
        } else {
            p.surface_elevated
        },
    );
    paint_icon(
        painter,
        Rect::from_center_size(icon_center, vec2(15.0, 15.0)),
        icon_for_desktop_widget(kind),
        if selected || inst.enabled {
            p.accent_cyan
        } else {
            p.text_secondary
        },
    );

    painter.text(
        pos2(card_rect.left() + 42.0, footer_top + 7.0),
        Align2::LEFT_CENTER,
        kind_label,
        FontId::proportional(13.0),
        p.text,
    );

    // Compact metadata pills row: [Template pill] + Accent color dot + [Style short tag] (+ monitor if custom)
    let meta_y = footer_top + 27.0;
    let mut cursor_x = card_rect.left() + 42.0;
    let max_meta_x = card_rect.right() - 10.0;

    let tpl_label = truncate_label(active_template_label(kind, settings), 16);
    let tpl_galley = painter.layout_no_wrap(tpl_label, FontId::proportional(10.0), p.text_secondary);
    let tpl_pill_w = (tpl_galley.size().x + 10.0).min((max_meta_x - cursor_x - 42.0).max(40.0));
    let tpl_rect = Rect::from_min_size(pos2(cursor_x, meta_y - 8.0), vec2(tpl_pill_w, 16.0));
    painter.rect_filled(tpl_rect, studio.radius_pill(), p.surface_elevated);
    painter.rect_stroke(
        tpl_rect,
        studio.radius_pill(),
        Stroke::new(0.65, p.border),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(tpl_rect.left() + 5.0, meta_y - tpl_galley.size().y * 0.5),
        tpl_galley,
        p.text_secondary,
    );
    cursor_x = tpl_rect.right() + 6.0;

    // Tiny colored Accent dot (dual-tone ring)
    if cursor_x + 12.0 < max_meta_x {
        let dot_c = pos2(cursor_x + 4.5, meta_y);
        painter.circle_filled(dot_c, 4.2, accent.primary);
        painter.circle_filled(pos2(dot_c.x + 1.0, dot_c.y - 1.0), 2.1, accent.secondary);
        painter.circle_stroke(dot_c, 4.5, Stroke::new(0.75, with_alpha(accent.glow, 180)));
        cursor_x += 13.0;
    }

    // Style short tag (+ monitor tag if non-primary)
    let mon_suffix = match &inst.monitor_key {
        None => String::new(),
        Some(key) => monitors
            .iter()
            .enumerate()
            .find(|(_, m)| &m.monitor_key == key)
            .map(|(i, _)| format!(" · M{}", i + 1))
            .unwrap_or_else(|| " · M*".to_string()),
    };
    let style_meta = format!("{}{mon_suffix}", style_short_label(inst.style));
    if cursor_x + 18.0 < max_meta_x {
        let style_galley =
            painter.layout_no_wrap(style_meta, FontId::proportional(10.0), p.text_muted);
        if cursor_x + style_galley.size().x <= max_meta_x + 2.0 {
            painter.galley(
                pos2(cursor_x, meta_y - style_galley.size().y * 0.5),
                style_galley,
                p.text_muted,
            );
        }
    }

    // Interactive Enable Toggle Switch positioned at footer top-right
    let toggle_rect = Rect::from_min_size(
        pos2(card_rect.right() - 46.0, footer_top - 1.0),
        vec2(36.0, 20.0),
    );
    let mut enabled_val = inst.enabled;
    let mut toggled = None;
    let toggle_resp = ui.scope_builder(egui::UiBuilder::new().max_rect(toggle_rect), |ui| {
        toggle_switch(
            ui,
            p,
            &mut enabled_val,
            &format!("Enable {kind_label}"),
        )
    });
    if toggle_resp.inner.changed() {
        toggled = Some(enabled_val);
    }

    let clicked_card = card_resp.clicked() && !toggle_resp.inner.clicked();
    (clicked_card, toggled)
}

/// Paints the miniature widget card chrome for all 5 `DesktopWidgetStyle` variants
/// plus subtle static cues for the 4 `WidgetSurfaceEffect` variants.
fn paint_mini_card_chrome(
    painter: &egui::Painter,
    widget_rect: Rect,
    p: &ThemePalette,
    studio: &StudioTheme,
    inst: &DesktopWidgetInstanceConfig,
    accent: AccentPreviewPalette,
) {
    let alpha = inst.opacity.max(96);
    let radius = studio.radius_sm();
    let r_f = f32::from(studio.tokens.radius.sm);

    // Optional outer effect aura behind card (zero animation — pure static preview)
    match inst.surface_effect {
        WidgetSurfaceEffect::None => {}
        WidgetSurfaceEffect::BreathingGlow => {
            painter.rect_stroke(
                widget_rect.expand(2.0),
                CornerRadius::same(studio.tokens.radius.sm.saturating_add(2)),
                Stroke::new(2.2, with_alpha(accent.glow, 72)),
                StrokeKind::Outside,
            );
        }
        WidgetSurfaceEffect::AudioReactiveGlow => {
            // Dual-side audio reactive pulse accents flanking the card
            let flank_h = (widget_rect.height() * 0.56).max(16.0);
            let y0 = widget_rect.center().y - flank_h * 0.5;
            let y1 = widget_rect.center().y + flank_h * 0.5;
            painter.line_segment(
                [pos2(widget_rect.left() - 3.5, y0), pos2(widget_rect.left() - 3.5, y1)],
                Stroke::new(2.0, with_alpha(accent.secondary, 185)),
            );
            painter.line_segment(
                [pos2(widget_rect.right() + 3.5, y0), pos2(widget_rect.right() + 3.5, y1)],
                Stroke::new(2.0, with_alpha(accent.glow, 185)),
            );
        }
        WidgetSurfaceEffect::BorderShimmer => {}
    }

    match inst.style {
        DesktopWidgetStyle::ObsidianGlass => {
            painter.rect_filled(widget_rect, radius, with_alpha(p.surface_section, alpha));
            // Subtle top glass specular sheen
            painter.line_segment(
                [
                    pos2(widget_rect.left() + r_f, widget_rect.top() + 1.0),
                    pos2(widget_rect.right() - r_f, widget_rect.top() + 1.0),
                ],
                Stroke::new(1.0, with_alpha(accent.secondary, 115)),
            );
            painter.rect_stroke(
                widget_rect,
                radius,
                Stroke::new(1.0, with_alpha(accent.primary, 165)),
                StrokeKind::Inside,
            );
        }
        DesktopWidgetStyle::MinimalFloating => {
            // Borderless floating shadow over mini-desktop for effortless contrast
            painter.rect_filled(
                widget_rect.translate(vec2(0.0, 2.0)),
                radius,
                with_alpha(p.surface_sunken, 105),
            );
            if inst.surface_effect != WidgetSurfaceEffect::None {
                let pad = (widget_rect.width() * 0.16).clamp(10.0, 24.0);
                painter.line_segment(
                    [
                        pos2(widget_rect.left() + pad, widget_rect.bottom() - 1.5),
                        pos2(widget_rect.right() - pad, widget_rect.bottom() - 1.5),
                    ],
                    Stroke::new(1.5, with_alpha(accent.secondary, 185)),
                );
            }
        }
        DesktopWidgetStyle::LiquidAurora => {
            // Dark frosted core + soft dual-tone aurora gradient wash + luminous rim
            painter.rect_filled(widget_rect, radius, with_alpha(p.surface_sunken, alpha.max(130)));
            paint_gradient_rounded_rect(
                painter,
                widget_rect,
                r_f,
                with_alpha(accent.primary, 78),
                with_alpha(accent.secondary, 58),
            );
            painter.rect_stroke(
                widget_rect,
                radius,
                Stroke::new(1.1, with_alpha(accent.secondary, 175)),
                StrokeKind::Inside,
            );
        }
        DesktopWidgetStyle::CyberHud => {
            // Tactical chamfered HUD panel with crisp L-shaped corner brackets & micro-dot
            let hud_rad = CornerRadius::same(2);
            painter.rect_filled(widget_rect, hud_rad, with_alpha(p.surface_sunken, alpha.max(150)));
            painter.rect_stroke(
                widget_rect,
                hud_rad,
                Stroke::new(0.75, with_alpha(accent.primary, 130)),
                StrokeKind::Inside,
            );
            let tick = 8.0;
            let bracket_stroke = Stroke::new(1.75, accent.secondary);
            let l = widget_rect.left();
            let r = widget_rect.right();
            let t = widget_rect.top();
            let b = widget_rect.bottom();
            // Top-left
            painter.line_segment([pos2(l, t + tick), pos2(l, t)], bracket_stroke);
            painter.line_segment([pos2(l, t), pos2(l + tick, t)], bracket_stroke);
            // Top-right
            painter.line_segment([pos2(r - tick, t), pos2(r, t)], bracket_stroke);
            painter.line_segment([pos2(r, t), pos2(r, t + tick)], bracket_stroke);
            // Bottom-left
            painter.line_segment([pos2(l, b - tick), pos2(l, b)], bracket_stroke);
            painter.line_segment([pos2(l, b), pos2(l + tick, b)], bracket_stroke);
            // Bottom-right
            painter.line_segment([pos2(r - tick, b), pos2(r, b)], bracket_stroke);
            painter.line_segment([pos2(r, b - tick), pos2(r, b)], bracket_stroke);
            // Micro-dot telemetry accent
            painter.circle_filled(pos2(r - 6.0, t + 6.0), 1.8, accent.secondary);
        }
        DesktopWidgetStyle::NeonOutline => {
            // Translucent dark core + glowing double neon border
            painter.rect_filled(
                widget_rect,
                radius,
                with_alpha(p.surface_sunken, (alpha / 2).max(88)),
            );
            painter.rect_stroke(
                widget_rect.expand(1.0),
                CornerRadius::same(studio.tokens.radius.sm.saturating_add(1)),
                Stroke::new(2.8, with_alpha(accent.glow, 95)),
                StrokeKind::Outside,
            );
            painter.rect_stroke(
                widget_rect,
                radius,
                Stroke::new(1.35, accent.secondary),
                StrokeKind::Inside,
            );
        }
    }

    // Crisp specular border shimmer highlight streak on top border when BorderShimmer is active
    if inst.surface_effect == WidgetSurfaceEffect::BorderShimmer
        && inst.style != DesktopWidgetStyle::MinimalFloating
    {
        let seg_x0 = widget_rect.left() + widget_rect.width() * 0.14;
        let seg_x1 = widget_rect.left() + widget_rect.width() * 0.56;
        let y = widget_rect.top() + 0.75;
        painter.line_segment([pos2(seg_x0, y), pos2(seg_x1, y)], Stroke::new(1.75, accent.secondary));
        painter.circle_filled(pos2(seg_x1, y), 1.8, Color32::WHITE);
    }
}

/// Paints a smooth circular arc stroke from `start_angle` sweeping `sweep_angle` radians.
fn paint_mini_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    sweep_angle: f32,
    stroke: Stroke,
    segments: usize,
) {
    let segs = segments.max(6);
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let frac = i as f32 / segs as f32;
        let a = start_angle + frac * sweep_angle;
        pts.push(center + vec2(a.cos(), a.sin()) * radius);
    }
    painter.add(Shape::line(pts, stroke));
}

/// Paints a crisp 4-point diamond marker centered at `center`.
fn paint_mini_diamond(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    let pts = vec![
        pos2(center.x, center.y - radius),
        pos2(center.x + radius, center.y),
        pos2(center.x, center.y + radius),
        pos2(center.x - radius, center.y),
    ];
    painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Joins characters of `text` with `sep` for wide-tracked editorial display headings.
fn space_letters_preview(text: &str, sep: &str) -> String {
    let mut out = String::with_capacity(text.len() * (1 + sep.len()));
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push(ch);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_widget_mini_stage(
    painter: &egui::Painter,
    rect: Rect,
    p: &ThemePalette,
    studio: &StudioTheme,
    kind: DesktopWidgetKind,
    inst: &DesktopWidgetInstanceConfig,
    settings: &DesktopWidgetsSettings,
    telemetry: &DaemonTelemetry,
) {
    let accent = accent_preview_palette(inst.accent_theme);

    // Deep obsidian miniature desktop backdrop subtly kissed by the widget's accent tone
    paint_gradient_rounded_rect(
        painter,
        rect,
        f32::from(studio.tokens.radius.md),
        p.surface_sunken,
        with_alpha(accent.primary, 42),
    );
    painter.rect_stroke(
        rect,
        studio.radius_md(),
        Stroke::new(0.75, p.border),
        StrokeKind::Inside,
    );

    // Subtle miniature horizon line
    painter.line_segment(
        [
            pos2(rect.left() + 8.0, rect.bottom() - 10.0),
            pos2(rect.right() - 8.0, rect.bottom() - 10.0),
        ],
        Stroke::new(0.75, with_alpha(accent.primary, 55)),
    );

    let is_spectrum_deck =
        kind == DesktopWidgetKind::Music && settings.music.template == MusicTemplate::SpectrumDeck;

    // Compute template-appropriate floating widget frame inside the stage
    let widget_rect = match kind {
        DesktopWidgetKind::Music if settings.music.template == MusicTemplate::CompactPill => {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 22.0).max(110.0), 40.0),
            )
        }
        DesktopWidgetKind::Music if settings.music.template == MusicTemplate::SpectrumDeck => {
            rect.shrink2(vec2(12.0, 8.0))
        }
        DesktopWidgetKind::Music if settings.music.template == MusicTemplate::EditorialLine => {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 18.0).max(120.0), 64.0),
            )
        }
        DesktopWidgetKind::ClockCalendar
            if settings.clock.template == ClockTemplate::WideDayQuote =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 16.0).max(124.0), 64.0),
            )
        }
        DesktopWidgetKind::ClockCalendar
            if settings.clock.template == ClockTemplate::VerticalEditorial =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() * 0.64).clamp(112.0, 146.0), (rect.height() - 16.0).max(74.0)),
            )
        }
        DesktopWidgetKind::SystemMonitor
            if settings.system_monitor.template == SystemMonitorTemplate::CompactTelemetry =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 20.0).max(110.0), 38.0),
            )
        }
        DesktopWidgetKind::AudioVisualizer
            if settings.audio_visualizer.mode == AudioVisualizerMode::HorizonSkyline =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 18.0).max(120.0), 70.0),
            )
        }
        DesktopWidgetKind::Weather if settings.weather.template == WeatherTemplate::MinimalBadge => {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 42.0).max(100.0), 42.0),
            )
        }
        DesktopWidgetKind::NetworkBattery
            if settings.network_battery.template == NetworkBatteryTemplate::SlimCapsule =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 20.0).max(110.0), 38.0),
            )
        }
        DesktopWidgetKind::CountdownTimer
            if settings.timer.template == TimerTemplate::FocusBanner =>
        {
            Rect::from_center_size(
                rect.center(),
                vec2((rect.width() - 20.0).max(110.0), 44.0),
            )
        }
        _ => rect.shrink2(vec2(14.0, 12.0)),
    };

    // `SpectrumDeck` paints its own lower-62% glass card chrome so 12 bars rise off its top rim.
    if !is_spectrum_deck {
        paint_mini_card_chrome(painter, widget_rect, p, studio, inst, accent);
    }

    let inner = widget_rect.shrink2(vec2(10.0, 7.0));
    let dw = &telemetry.desktop_widgets_status;

    match kind {
        DesktopWidgetKind::Music => {
            let title = dw
                .music_title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| truncate_label(s, 15))
                .unwrap_or_else(|| "Midnight Pulse".to_string());
            match settings.music.template {
                MusicTemplate::GlassCard => {
                    let art_sz = inner.height().min(44.0);
                    let art_rect = Rect::from_min_size(
                        pos2(inner.left(), inner.center().y - art_sz * 0.5),
                        vec2(art_sz, art_sz),
                    );
                    paint_gradient_rounded_rect(painter, art_rect, 5.0, accent.primary, accent.glow);
                    paint_icon(
                        painter,
                        Rect::from_center_size(art_rect.center(), vec2(16.0, 16.0)),
                        Icon::Music,
                        p.on_accent,
                    );

                    let tx = art_rect.right() + 9.0;
                    painter.text(
                        pos2(tx, inner.top() + 8.0),
                        Align2::LEFT_CENTER,
                        title,
                        FontId::proportional(11.0),
                        p.text,
                    );

                    let bar_y = inner.center().y + 1.0;
                    let bar_w = (inner.right() - tx).max(30.0);
                    let track = Rect::from_min_size(pos2(tx, bar_y), vec2(bar_w, 3.5));
                    painter.rect_filled(track, CornerRadius::same(2), p.surface_elevated);
                    let fill = Rect::from_min_size(pos2(tx, bar_y), vec2(bar_w * 0.58, 3.5));
                    painter.rect_filled(fill, CornerRadius::same(2), accent.secondary);

                    let ctrl_y = inner.bottom() - 7.0;
                    let cx = tx + bar_w * 0.5;
                    painter.circle_filled(pos2(cx - 16.0, ctrl_y), 2.8, p.text_secondary);
                    painter.circle_filled(pos2(cx, ctrl_y), 5.0, accent.primary);
                    painter.circle_filled(pos2(cx + 16.0, ctrl_y), 2.8, p.text_secondary);
                }
                MusicTemplate::VinylSpin => {
                    // Album sleeve on left + peeking dark vinyl disc with concentric grooves!
                    let sleeve_sz = inner.height().min(42.0);
                    let disc_r = sleeve_sz * 0.48;
                    let disc_center = pos2(inner.left() + sleeve_sz * 0.92, inner.center().y);
                    // Peeking vinyl disc
                    painter.circle_filled(disc_center, disc_r, Color32::from_rgb(14, 17, 24));
                    painter.circle_stroke(
                        disc_center,
                        disc_r,
                        Stroke::new(1.0, with_alpha(accent.glow, 160)),
                    );
                    painter.circle_stroke(
                        disc_center,
                        disc_r * 0.72,
                        Stroke::new(0.75, with_alpha(p.border_strong, 170)),
                    );
                    painter.circle_stroke(
                        disc_center,
                        disc_r * 0.50,
                        Stroke::new(0.75, with_alpha(p.border_strong, 140)),
                    );
                    painter.circle_filled(disc_center, disc_r * 0.28, accent.primary);
                    painter.circle_filled(disc_center, 1.8, p.surface_sunken);

                    // Foreground square album sleeve overlapping left half of vinyl
                    let sleeve_rect = Rect::from_min_size(
                        pos2(inner.left(), inner.center().y - sleeve_sz * 0.5),
                        vec2(sleeve_sz, sleeve_sz),
                    );
                    paint_gradient_rounded_rect(
                        painter,
                        sleeve_rect,
                        4.0,
                        accent.primary,
                        accent.secondary,
                    );
                    paint_icon(
                        painter,
                        Rect::from_center_size(sleeve_rect.center(), vec2(14.0, 14.0)),
                        Icon::Music,
                        p.on_accent,
                    );

                    let tx = disc_center.x + disc_r + 8.0;
                    let bar_w = (inner.right() - tx).max(24.0);
                    painter.text(
                        pos2(tx, inner.top() + 10.0),
                        Align2::LEFT_CENTER,
                        truncate_label(&title, 12),
                        FontId::proportional(10.5),
                        p.text,
                    );
                    let track = Rect::from_min_size(pos2(tx, inner.center().y + 2.0), vec2(bar_w, 3.0));
                    painter.rect_filled(track, CornerRadius::same(2), p.surface_elevated);
                    painter.rect_filled(
                        Rect::from_min_size(track.min, vec2(bar_w * 0.64, 3.0)),
                        CornerRadius::same(2),
                        accent.secondary,
                    );
                    let ctrl_y = inner.bottom() - 6.0;
                    painter.circle_filled(pos2(tx + 8.0, ctrl_y), 2.5, p.text_secondary);
                    painter.circle_filled(pos2(tx + 22.0, ctrl_y), 4.2, accent.primary);
                    painter.circle_filled(pos2(tx + 36.0, ctrl_y), 2.5, p.text_secondary);
                }
                MusicTemplate::CompactPill => {
                    // Slim horizontal pill with circular album art + title + play button
                    let art_r = (inner.height() * 0.46).min(11.5);
                    let art_c = pos2(inner.left() + art_r + 1.0, inner.center().y);
                    painter.circle_filled(art_c, art_r, accent.primary);
                    painter.circle_stroke(art_c, art_r, Stroke::new(1.0, accent.secondary));
                    paint_icon(
                        painter,
                        Rect::from_center_size(art_c, vec2(10.0, 10.0)),
                        Icon::Music,
                        p.on_accent,
                    );

                    let tx = art_c.x + art_r + 8.0;
                    let play_c = pos2(inner.right() - 10.0, inner.center().y);
                    let bar_w = (play_c.x - 14.0 - tx).max(24.0);
                    painter.text(
                        pos2(tx, inner.center().y - 4.0),
                        Align2::LEFT_CENTER,
                        truncate_label(&title, 14),
                        FontId::proportional(10.5),
                        p.text,
                    );
                    let track =
                        Rect::from_min_size(pos2(tx, inner.center().y + 6.0), vec2(bar_w, 2.5));
                    painter.rect_filled(track, CornerRadius::same(2), p.surface_elevated);
                    painter.rect_filled(
                        Rect::from_min_size(track.min, vec2(bar_w * 0.55, 2.5)),
                        CornerRadius::same(2),
                        accent.secondary,
                    );
                    painter.circle_filled(play_c, 7.5, accent.primary);
                    paint_icon(
                        painter,
                        Rect::from_center_size(play_c, vec2(8.0, 8.0)),
                        Icon::Play,
                        p.on_accent,
                    );
                }
                MusicTemplate::SpectrumDeck => {
                    // Mini glass music card occupies bottom 62%; 12 gradient spectrum bars rise
                    // directly off its top edge into the open upper 38% headroom!
                    let deck_h = (widget_rect.height() * 0.62).clamp(44.0, 56.0);
                    let deck_rect = Rect::from_min_max(
                        pos2(widget_rect.left(), widget_rect.bottom() - deck_h),
                        widget_rect.max,
                    );
                    paint_mini_card_chrome(painter, deck_rect, p, studio, inst, accent);

                    let bars = [
                        0.32_f32, 0.62, 0.92, 0.74, 0.46, 0.88, 1.00, 0.70, 0.52, 0.84, 0.58, 0.34,
                    ];
                    let rim_y = deck_rect.top();
                    let max_bar_h = (rim_y - widget_rect.top() - 2.0).max(14.0);
                    let pad_x = 8.0;
                    let span_w = (deck_rect.width() - pad_x * 2.0).max(48.0);
                    let gap = 2.5;
                    let bw = ((span_w - gap * (bars.len() as f32 - 1.0)) / bars.len() as f32)
                        .max(2.5);
                    for (i, &h_frac) in bars.iter().enumerate() {
                        let x = deck_rect.left() + pad_x + (i as f32) * (bw + gap);
                        let bh = (max_bar_h * h_frac).max(4.0);
                        let bar_top = rim_y - bh;
                        // Two-tone vertical gradient body (primary base -> secondary upper)
                        let mid_y = bar_top + bh * 0.48;
                        painter.rect_filled(
                            Rect::from_min_max(pos2(x, mid_y), pos2(x + bw, rim_y)),
                            CornerRadius::ZERO,
                            with_alpha(accent.primary, 225),
                        );
                        painter.rect_filled(
                            Rect::from_min_max(pos2(x, bar_top), pos2(x + bw, mid_y + 1.0)),
                            CornerRadius::same(1),
                            accent.secondary,
                        );
                        // Crisp luminous peak tip highlight
                        painter.rect_filled(
                            Rect::from_min_max(
                                pos2(x, bar_top),
                                pos2(x + bw, (bar_top + 1.8).min(rim_y)),
                            ),
                            CornerRadius::same(1),
                            with_alpha(Color32::WHITE, 215),
                        );
                    }
                    // Luminous top-rim sheen connecting bars to glass deck
                    painter.line_segment(
                        [
                            pos2(deck_rect.left() + 6.0, rim_y),
                            pos2(deck_rect.right() - 6.0, rim_y),
                        ],
                        Stroke::new(1.1, with_alpha(accent.secondary, 195)),
                    );

                    // Lower deck interior: mini album cover + track title + progress + controls
                    let deck_in = deck_rect.shrink2(vec2(8.0, 6.0));
                    let art_sz = (deck_in.height() - 2.0).clamp(22.0, 32.0);
                    let art_rect = Rect::from_min_size(
                        pos2(deck_in.left(), deck_in.center().y - art_sz * 0.5),
                        vec2(art_sz, art_sz),
                    );
                    paint_gradient_rounded_rect(painter, art_rect, 4.0, accent.primary, accent.glow);
                    paint_icon(
                        painter,
                        Rect::from_center_size(art_rect.center(), vec2(12.0, 12.0)),
                        Icon::Music,
                        p.on_accent,
                    );

                    let tx = art_rect.right() + 7.0;
                    let right_w = (deck_in.right() - tx).max(28.0);
                    painter.text(
                        pos2(tx, deck_in.top() + 6.5),
                        Align2::LEFT_CENTER,
                        truncate_label(&title, 13),
                        FontId::proportional(10.0),
                        p.text,
                    );
                    let bar_y = deck_in.center().y + 1.5;
                    painter.rect_filled(
                        Rect::from_min_size(pos2(tx, bar_y), vec2(right_w, 2.5)),
                        CornerRadius::same(1),
                        p.surface_elevated,
                    );
                    painter.rect_filled(
                        Rect::from_min_size(pos2(tx, bar_y), vec2(right_w * 0.62, 2.5)),
                        CornerRadius::same(1),
                        accent.secondary,
                    );
                    let ctrl_y = deck_in.bottom() - 4.5;
                    let cx = tx + right_w * 0.5;
                    painter.circle_filled(pos2(cx - 14.0, ctrl_y), 2.2, p.text_secondary);
                    painter.circle_filled(pos2(cx, ctrl_y), 4.0, accent.primary);
                    painter.circle_filled(pos2(cx + 14.0, ctrl_y), 2.2, p.text_secondary);
                }
                MusicTemplate::EditorialLine => {
                    // Razor-thin glowing progress bar + playhead dot across the top
                    let line_y = inner.top() + 7.0;
                    let x0 = inner.left() + 8.0;
                    let x1 = inner.right() - 8.0;
                    let head_x = x0 + (x1 - x0) * 0.58;
                    painter.line_segment(
                        [pos2(x0, line_y), pos2(x1, line_y)],
                        Stroke::new(1.0, with_alpha(p.border_strong, 170)),
                    );
                    painter.line_segment(
                        [pos2(x0, line_y), pos2(head_x, line_y)],
                        Stroke::new(3.6, with_alpha(accent.glow, 85)),
                    );
                    painter.line_segment(
                        [pos2(x0, line_y), pos2(head_x, line_y)],
                        Stroke::new(1.4, accent.secondary),
                    );
                    painter.circle_filled(pos2(head_x, line_y), 4.4, with_alpha(accent.glow, 95));
                    painter.circle_filled(pos2(head_x, line_y), 2.2, Color32::WHITE);

                    // Centered track & subtle artist typography
                    painter.text(
                        pos2(inner.center().x, inner.center().y - 3.5),
                        Align2::CENTER_CENTER,
                        truncate_label(&title, 18).to_uppercase(),
                        FontId::proportional(9.8),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.center().x, inner.center().y + 7.5),
                        Align2::CENTER_CENTER,
                        "SORA AURA",
                        FontId::monospace(7.8),
                        p.text_muted,
                    );

                    // Tiny transport icon trio underneath
                    let ctrl_y = inner.bottom() - 5.5;
                    let cx = inner.center().x;
                    paint_icon(
                        painter,
                        Rect::from_center_size(pos2(cx - 18.0, ctrl_y), vec2(8.0, 8.0)),
                        Icon::SkipBack,
                        p.text_secondary,
                    );
                    painter.circle_filled(pos2(cx, ctrl_y), 6.2, with_alpha(accent.primary, 95));
                    painter.circle_stroke(pos2(cx, ctrl_y), 6.2, Stroke::new(1.0, accent.secondary));
                    paint_icon(
                        painter,
                        Rect::from_center_size(pos2(cx + 0.5, ctrl_y), vec2(7.0, 7.0)),
                        Icon::Play,
                        Color32::WHITE,
                    );
                    paint_icon(
                        painter,
                        Rect::from_center_size(pos2(cx + 18.0, ctrl_y), vec2(8.0, 8.0)),
                        Icon::SkipForward,
                        p.text_secondary,
                    );
                }
            }
        }
        DesktopWidgetKind::ClockCalendar => {
            let now = Local::now();
            let (hh, mm) = if settings.clock.use_24h {
                (now.hour(), now.minute())
            } else {
                let (_, hr12) = now.hour12();
                (hr12, now.minute())
            };
            let date_str = now.format("%a, %b %d").to_string();

            match settings.clock.template {
                ClockTemplate::ModernCard => {
                    painter.text(
                        pos2(inner.left() + 2.0, inner.center().y - 6.0),
                        Align2::LEFT_CENTER,
                        format!("{hh:02}:{mm:02}"),
                        FontId::monospace(19.5),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.left() + 2.0, inner.center().y + 14.0),
                        Align2::LEFT_CENTER,
                        date_str,
                        FontId::proportional(10.0),
                        accent.secondary,
                    );

                    // Mini 7x4 calendar dot matrix on right half
                    let grid_x0 = (inner.right() - 54.0).max(inner.center().x + 8.0);
                    let grid_y0 = inner.top() + 8.0;
                    let today_slot = (now.day().saturating_sub(1) % 28) as usize;
                    for idx in 0..28 {
                        let col = (idx % 7) as f32;
                        let row = (idx / 7) as f32;
                        let pt = pos2(grid_x0 + col * 8.0, grid_y0 + row * 9.0);
                        if idx == today_slot {
                            painter.circle_filled(pt, 3.2, accent.secondary);
                        } else {
                            painter.circle_filled(pt, 1.8, p.border_strong);
                        }
                    }
                }
                ClockTemplate::AnalogMinimal => {
                    // Vector analog clock face with 12 ticks & hour/minute/second hands
                    let r = (inner.height() * 0.48).min(24.0);
                    let c = pos2(inner.left() + r + 8.0, inner.center().y);
                    painter.circle_filled(c, r, with_alpha(p.surface_sunken, 180));
                    painter.circle_stroke(c, r, Stroke::new(1.5, with_alpha(accent.secondary, 200)));
                    for h in 0..12 {
                        let a = (h as f32 / 12.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                        let dir = vec2(a.cos(), a.sin());
                        let tick_len = if h % 3 == 0 { 4.2 } else { 2.2 };
                        let col = if h % 3 == 0 { accent.secondary } else { p.border_strong };
                        painter.line_segment(
                            [c + dir * (r - tick_len - 1.5), c + dir * (r - 1.5)],
                            Stroke::new(1.1, col),
                        );
                    }
                    let hr_angle = (((now.hour() % 12) as f32 + now.minute() as f32 / 60.0) / 12.0)
                        * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let min_angle = (now.minute() as f32 / 60.0) * std::f32::consts::TAU
                        - std::f32::consts::FRAC_PI_2;
                    let sec_angle = std::f32::consts::FRAC_PI_6;
                    painter.line_segment(
                        [c, c + vec2(hr_angle.cos(), hr_angle.sin()) * (r * 0.50)],
                        Stroke::new(2.0, p.text),
                    );
                    painter.line_segment(
                        [c, c + vec2(min_angle.cos(), min_angle.sin()) * (r * 0.72)],
                        Stroke::new(1.5, p.text_secondary),
                    );
                    painter.line_segment(
                        [c, c + vec2(sec_angle.cos(), sec_angle.sin()) * (r * 0.78)],
                        Stroke::new(1.0, accent.secondary),
                    );
                    painter.circle_filled(c, 2.2, accent.primary);

                    // Clean date readout to the right
                    let tx = c.x + r + 12.0;
                    painter.text(
                        pos2(tx, inner.center().y - 7.0),
                        Align2::LEFT_CENTER,
                        now.format("%A").to_string(),
                        FontId::proportional(11.0),
                        p.text,
                    );
                    painter.text(
                        pos2(tx, inner.center().y + 8.0),
                        Align2::LEFT_CENTER,
                        now.format("%b %d").to_string(),
                        FontId::monospace(10.5),
                        accent.secondary,
                    );
                }
                ClockTemplate::FlipRetro => {
                    // 2 split-flap retro digit tiles (HH + MM) with center split hinge
                    let tile_w = 42.0;
                    let tile_h = (inner.height() - 10.0).min(42.0);
                    let gap = 10.0;
                    let start_x = inner.center().x - tile_w - gap * 0.5;
                    let top_y = inner.top() + 1.0;

                    for (idx, digits) in [format!("{hh:02}"), format!("{mm:02}")].into_iter().enumerate() {
                        let x = start_x + (idx as f32) * (tile_w + gap);
                        let tile = Rect::from_min_size(pos2(x, top_y), vec2(tile_w, tile_h));
                        painter.rect_filled(tile, CornerRadius::same(5), p.surface_sunken);
                        painter.rect_stroke(
                            tile,
                            CornerRadius::same(5),
                            Stroke::new(1.0, with_alpha(accent.primary, 185)),
                            StrokeKind::Inside,
                        );
                        painter.text(
                            tile.center(),
                            Align2::CENTER_CENTER,
                            digits,
                            FontId::monospace(19.0),
                            if idx == 0 { p.text } else { accent.secondary },
                        );
                        // Split-flap horizontal hinge bar
                        painter.line_segment(
                            [pos2(tile.left() + 1.0, tile.center().y), pos2(tile.right() - 1.0, tile.center().y)],
                            Stroke::new(1.2, p.surface_section),
                        );
                    }
                    // Center colon dots
                    let cx = inner.center().x;
                    let cy = top_y + tile_h * 0.5;
                    painter.circle_filled(pos2(cx, cy - 5.0), 1.8, accent.secondary);
                    painter.circle_filled(pos2(cx, cy + 5.0), 1.8, accent.secondary);

                    painter.text(
                        pos2(inner.center().x, inner.bottom() - 2.0),
                        Align2::CENTER_CENTER,
                        date_str,
                        FontId::proportional(9.5),
                        p.text_muted,
                    );
                }
                ClockTemplate::TypographicHero => {
                    // Giant stacked HH / MM editorial display
                    let stack_x = inner.left() + 14.0;
                    painter.text(
                        pos2(stack_x, inner.center().y - 12.0),
                        Align2::LEFT_CENTER,
                        format!("{hh:02}"),
                        FontId::monospace(23.0),
                        p.text,
                    );
                    painter.text(
                        pos2(stack_x, inner.center().y + 12.0),
                        Align2::LEFT_CENTER,
                        format!("{mm:02}"),
                        FontId::monospace(23.0),
                        accent.secondary,
                    );
                    // Vertical accent bar & editorial date column
                    let div_x = stack_x + 42.0;
                    painter.line_segment(
                        [pos2(div_x, inner.top() + 5.0), pos2(div_x, inner.bottom() - 5.0)],
                        Stroke::new(2.0, accent.primary),
                    );
                    painter.text(
                        pos2(div_x + 10.0, inner.center().y - 7.0),
                        Align2::LEFT_CENTER,
                        now.format("%a").to_string().to_uppercase(),
                        FontId::monospace(10.5),
                        accent.secondary,
                    );
                    painter.text(
                        pos2(div_x + 10.0, inner.center().y + 8.0),
                        Align2::LEFT_CENTER,
                        now.format("%b %d").to_string(),
                        FontId::proportional(10.5),
                        p.text_secondary,
                    );
                }
                ClockTemplate::EditorialPoster => {
                    // Clean Swiss Editorial layout: delicate left accent rail + crisp day numeral above +
                    // horizontal hairline + separated MONTH & tabular time below (zero overlap!)
                    let rail_x = inner.left() + 14.0;
                    for i in 0..5 {
                        let y = inner.top() + 9.0 + (i as f32) * 9.5;
                        painter.line_segment(
                            [pos2(inner.left() + 4.0, y), pos2(inner.left() + 8.0, y)],
                            Stroke::new(1.0, with_alpha(p.text_muted, 130)),
                        );
                    }
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 4.0), pos2(rail_x, inner.bottom() - 4.0)],
                        Stroke::new(1.4, with_alpha(accent.primary, 175)),
                    );
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 4.0), pos2(rail_x, inner.center().y)],
                        Stroke::new(1.4, accent.secondary),
                    );

                    let body_cx = (rail_x + inner.right()) * 0.5;
                    let day_y = inner.top() + inner.height() * 0.30;
                    let day_num = now.format("%d").to_string();
                    painter.text(
                        pos2(body_cx, day_y),
                        Align2::CENTER_CENTER,
                        day_num,
                        FontId::monospace(24.0),
                        p.text,
                    );
                    // Whisper-thin editorial separator rule
                    let rule_y = inner.top() + inner.height() * 0.56;
                    painter.line_segment(
                        [pos2(body_cx - 24.0, rule_y), pos2(body_cx + 24.0, rule_y)],
                        Stroke::new(0.85, with_alpha(accent.secondary, 110)),
                    );
                    let month_abbr = now.format("%b").to_string().to_uppercase();
                    painter.text(
                        pos2(body_cx, inner.top() + inner.height() * 0.72),
                        Align2::CENTER_CENTER,
                        month_abbr,
                        FontId::proportional(10.0),
                        accent.secondary,
                    );
                    painter.text(
                        pos2(body_cx, inner.bottom() - 4.0),
                        Align2::CENTER_CENTER,
                        format!("{hh:02}:{mm:02}"),
                        FontId::monospace(9.5),
                        p.text_muted,
                    );
                }
                ClockTemplate::ScriptOverlap => {
                    // Large translucent HH:MM digits behind centered bright italic-feel weekday
                    let cx = inner.center().x;
                    let hero_y = inner.center().y - 5.5;
                    let time_str = format!("{hh:02}:{mm:02}");
                    painter.text(
                        pos2(cx + 1.0, hero_y + 1.0),
                        Align2::CENTER_CENTER,
                        &time_str,
                        FontId::monospace(25.0),
                        with_alpha(p.surface_sunken, 150),
                    );
                    painter.text(
                        pos2(cx, hero_y),
                        Align2::CENTER_CENTER,
                        time_str,
                        FontId::monospace(25.0),
                        with_alpha(accent.secondary, 95),
                    );

                    let weekday_short = now.format("%a").to_string();
                    // Soft accent halo + luminous white overlapping weekday with slanted flourish ticks
                    painter.text(
                        pos2(cx, hero_y + 1.0),
                        Align2::CENTER_CENTER,
                        &weekday_short,
                        FontId::proportional(14.5),
                        with_alpha(accent.glow, 160),
                    );
                    painter.text(
                        pos2(cx, hero_y),
                        Align2::CENTER_CENTER,
                        weekday_short,
                        FontId::proportional(14.0),
                        Color32::WHITE,
                    );
                    // Delicate editorial italic underline + subtle date line below
                    painter.line_segment(
                        [pos2(cx - 20.0, hero_y + 11.0), pos2(cx + 20.0, hero_y + 11.0)],
                        Stroke::new(0.9, with_alpha(accent.secondary, 155)),
                    );
                    painter.text(
                        pos2(cx, inner.bottom() - 4.0),
                        Align2::CENTER_CENTER,
                        now.format("%d %b %Y").to_string(),
                        FontId::proportional(8.8),
                        p.text_secondary,
                    );
                }
                ClockTemplate::WideDayQuote => {
                    // Wide-spaced uppercase weekday across the top (`S  U  N  D  A  Y`)
                    let cx = inner.center().x;
                    let sep = if inner.width() >= 150.0 { "  " } else { " " };
                    let wide_day = space_letters_preview(
                        &now.format("%A").to_string().to_uppercase(),
                        sep,
                    );
                    painter.text(
                        pos2(cx, inner.top() + 11.5),
                        Align2::CENTER_CENTER,
                        truncate_label(&wide_day, 21),
                        FontId::proportional(10.5),
                        Color32::WHITE,
                    );
                    // Thin horizontal accent bar with glowing center diamond
                    let bar_y = inner.center().y + 1.0;
                    let half_w = (inner.width() * 0.36).clamp(24.0, 56.0);
                    painter.line_segment(
                        [pos2(cx - half_w, bar_y), pos2(cx + half_w, bar_y)],
                        Stroke::new(1.1, with_alpha(accent.primary, 190)),
                    );
                    painter.line_segment(
                        [pos2(cx - half_w * 0.55, bar_y), pos2(cx + half_w * 0.55, bar_y)],
                        Stroke::new(1.3, accent.secondary),
                    );
                    paint_mini_diamond(painter, pos2(cx, bar_y), 2.5, accent.secondary);

                    // Tiny quote hint line underneath (live preview of user's custom_quote if set)
                    let quote_src = if settings.clock.custom_quote.trim().is_empty() {
                        "Stillness is where clarity begins."
                    } else {
                        settings.clock.custom_quote.trim()
                    };
                    painter.text(
                        pos2(cx, inner.bottom() - 6.5),
                        Align2::CENTER_CENTER,
                        format!("\u{201C}{}\u{201D}", truncate_label(quote_src, 24)),
                        FontId::proportional(8.5),
                        p.text_muted,
                    );
                }
                ClockTemplate::VerticalEditorial => {
                    // Crisp vertical accent rail on left with top diamond dot
                    let rail_x = inner.left() + 8.0;
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 9.0), pos2(rail_x, inner.bottom() - 4.0)],
                        Stroke::new(1.6, with_alpha(accent.primary, 195)),
                    );
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 9.0), pos2(rail_x, inner.center().y)],
                        Stroke::new(1.6, accent.secondary),
                    );
                    paint_mini_diamond(painter, pos2(rail_x, inner.top() + 8.0), 3.0, accent.secondary);

                    // Stacked editorial `2026 / 12 / 13` & `HH:MM` column
                    let col_x = rail_x + 11.0;
                    painter.text(
                        pos2(col_x, inner.top() + 8.0),
                        Align2::LEFT_CENTER,
                        now.format("%Y").to_string(),
                        FontId::monospace(8.5),
                        accent.secondary,
                    );
                    painter.text(
                        pos2(col_x, inner.top() + 21.0),
                        Align2::LEFT_CENTER,
                        now.format("%m / %d").to_string(),
                        FontId::monospace(10.0),
                        p.text_secondary,
                    );
                    painter.line_segment(
                        [
                            pos2(col_x, inner.top() + 31.0),
                            pos2((col_x + 42.0).min(inner.right() - 4.0), inner.top() + 31.0),
                        ],
                        Stroke::new(0.8, with_alpha(accent.primary, 140)),
                    );
                    painter.text(
                        pos2(col_x, inner.bottom() - 10.5),
                        Align2::LEFT_CENTER,
                        format!("{hh:02}:{mm:02}"),
                        FontId::monospace(14.5),
                        Color32::WHITE,
                    );
                }
            }
        }
        DesktopWidgetKind::Weather => {
            let temp_str = dw
                .weather_temp_c
                .map(|c| format_temperature(c, settings.weather.unit))
                .unwrap_or_else(|| format_temperature(24.0, settings.weather.unit));
            let city_lbl = if settings.weather.city_name.trim().is_empty() {
                "Set City".to_string()
            } else {
                truncate_label(settings.weather.city_name.trim(), 15)
            };

            match settings.weather.template {
                WeatherTemplate::ForecastCard => {
                    let ic_rect = Rect::from_center_size(
                        pos2(inner.left() + 18.0, inner.top() + 17.0),
                        vec2(24.0, 24.0),
                    );
                    paint_icon(painter, ic_rect, Icon::Weather, accent.secondary);
                    painter.text(
                        pos2(inner.left() + 38.0, inner.top() + 12.0),
                        Align2::LEFT_CENTER,
                        temp_str,
                        FontId::monospace(17.5),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.left() + 38.0, inner.top() + 27.0),
                        Align2::LEFT_CENTER,
                        city_lbl,
                        FontId::proportional(9.5),
                        accent.secondary,
                    );
                    // Mini 3-slot forecast pills along bottom
                    let slot_y = inner.bottom() - 8.0;
                    let slot_w = ((inner.width() - 8.0) / 3.0).max(26.0);
                    for (i, (hr, t)) in [("12h", "25°"), ("15h", "27°"), ("18h", "23°")].into_iter().enumerate() {
                        let sx = inner.left() + (i as f32) * (slot_w + 4.0);
                        let sr = Rect::from_min_size(pos2(sx, slot_y - 6.0), vec2(slot_w, 13.0));
                        painter.rect_filled(sr, CornerRadius::same(3), with_alpha(p.surface_elevated, 180));
                        painter.text(
                            sr.center(),
                            Align2::CENTER_CENTER,
                            format!("{hr} {t}"),
                            FontId::monospace(8.5),
                            if i == 1 { accent.secondary } else { p.text_secondary },
                        );
                    }
                }
                WeatherTemplate::MinimalBadge => {
                    // Sleek compact horizontal badge
                    let ic_rect = Rect::from_center_size(
                        pos2(inner.left() + 14.0, inner.center().y),
                        vec2(20.0, 20.0),
                    );
                    paint_icon(painter, ic_rect, Icon::Weather, accent.secondary);
                    painter.text(
                        pos2(inner.left() + 32.0, inner.center().y),
                        Align2::LEFT_CENTER,
                        temp_str,
                        FontId::monospace(16.0),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.right() - 2.0, inner.center().y),
                        Align2::RIGHT_CENTER,
                        truncate_label(&city_lbl, 9),
                        FontId::proportional(10.0),
                        accent.secondary,
                    );
                }
                WeatherTemplate::EditorialWeather => {
                    // Clean refined editorial split: crisp hero temperature on left, vertical hairline,
                    // condition & city cleanly stacked to the right (zero text overlap!)
                    let temp_val = dw.weather_temp_c.unwrap_or(28.0);
                    let temp_hero = match settings.weather.unit {
                        TemperatureUnit::Celsius => format!("{:.0}°", temp_val.round()),
                        TemperatureUnit::Fahrenheit => {
                            format!("{:.0}°", (temp_val * 9.0 / 5.0 + 32.0).round())
                        }
                    };
                    painter.text(
                        pos2(inner.left() + 6.0, inner.center().y - 2.0),
                        Align2::LEFT_CENTER,
                        temp_hero,
                        FontId::monospace(24.0),
                        p.text,
                    );
                    let div_x = inner.left() + 56.0;
                    painter.line_segment(
                        [pos2(div_x, inner.top() + 8.0), pos2(div_x, inner.bottom() - 8.0)],
                        Stroke::new(1.0, with_alpha(accent.secondary, 95)),
                    );
                    painter.text(
                        pos2(div_x + 8.0, inner.center().y - 9.0),
                        Align2::LEFT_CENTER,
                        "CLEAR SKY",
                        FontId::proportional(10.0),
                        p.text,
                    );
                    painter.text(
                        pos2(div_x + 8.0, inner.center().y + 7.0),
                        Align2::LEFT_CENTER,
                        truncate_label(&city_lbl, 12),
                        FontId::proportional(9.0),
                        accent.secondary,
                    );
                    // Soft-framed weather icon badge on top-right
                    let ic_c = pos2(inner.right() - 14.0, inner.top() + 14.0);
                    painter.circle_filled(ic_c, 11.0, with_alpha(accent.primary, 38));
                    painter.circle_stroke(
                        ic_c,
                        11.0,
                        Stroke::new(0.85, with_alpha(accent.secondary, 120)),
                    );
                    paint_icon(
                        painter,
                        Rect::from_center_size(ic_c, vec2(13.0, 13.0)),
                        Icon::Weather,
                        accent.secondary,
                    );
                }
            }
        }
        DesktopWidgetKind::SystemMonitor => {
            let cpu = telemetry.system_metrics.cpu_percent.clamp(0.0, 100.0);
            let ram = f32::from(telemetry.system_metrics.ram_percent.min(100));
            let gpu = telemetry.gpu_percent.clamp(0.0, 100.0);

            match settings.system_monitor.template {
                SystemMonitorTemplate::SparklineDeck => {
                    let left_w = inner.width() * 0.52;
                    painter.text(
                        pos2(inner.left(), inner.top() + 7.0),
                        Align2::LEFT_CENTER,
                        format!("CPU {:>2.0}%", cpu),
                        FontId::monospace(10.0),
                        accent.secondary,
                    );
                    let cpu_track =
                        Rect::from_min_size(pos2(inner.left(), inner.top() + 16.0), vec2(left_w, 5.0));
                    painter.rect_filled(cpu_track, CornerRadius::same(2), p.surface_elevated);
                    painter.rect_filled(
                        Rect::from_min_size(cpu_track.min, vec2(left_w * (cpu / 100.0).max(0.14), 5.0)),
                        CornerRadius::same(2),
                        accent.primary,
                    );

                    painter.text(
                        pos2(inner.left(), inner.top() + 31.0),
                        Align2::LEFT_CENTER,
                        format!("RAM {:>2.0}%", ram),
                        FontId::monospace(10.0),
                        p.text_secondary,
                    );
                    let ram_track =
                        Rect::from_min_size(pos2(inner.left(), inner.top() + 40.0), vec2(left_w, 5.0));
                    painter.rect_filled(ram_track, CornerRadius::same(2), p.surface_elevated);
                    painter.rect_filled(
                        Rect::from_min_size(ram_track.min, vec2(left_w * (ram / 100.0).max(0.20), 5.0)),
                        CornerRadius::same(2),
                        accent.secondary,
                    );

                    let sp_x0 = inner.left() + left_w + 10.0;
                    let sp_w = (inner.right() - sp_x0).max(20.0);
                    let samples = [0.25_f32, 0.42, 0.36, 0.68, 0.54, 0.80, 0.62, 0.74];
                    let pts: Vec<Pos2> = samples
                        .iter()
                        .enumerate()
                        .map(|(i, &v)| {
                            let t = i as f32 / (samples.len() - 1) as f32;
                            pos2(
                                sp_x0 + t * sp_w,
                                inner.bottom() - 5.0 - v * (inner.height() - 12.0),
                            )
                        })
                        .collect();
                    painter.add(Shape::line(pts, Stroke::new(1.75, accent.secondary)));
                }
                SystemMonitorTemplate::RadialGauges => {
                    // 3 circular cockpit arc gauges (CPU / RAM / GPU)
                    let gauges = [
                        ("CPU", if cpu > 0.5 { cpu / 100.0 } else { 0.36 }, accent.primary),
                        ("RAM", if ram > 0.5 { ram / 100.0 } else { 0.58 }, accent.secondary),
                        ("GPU", if gpu > 0.5 { gpu / 100.0 } else { 0.24 }, accent.glow),
                    ];
                    let step = inner.width() / 3.0;
                    let r = (inner.height() * 0.36).min(step * 0.36).clamp(12.0, 18.0);
                    let start = std::f32::consts::PI * 0.75;
                    let full_sweep = std::f32::consts::PI * 1.5;

                    for (i, (lbl, frac, col)) in gauges.into_iter().enumerate() {
                        let c = pos2(inner.left() + step * (i as f32 + 0.5), inner.center().y - 3.0);
                        paint_mini_arc(
                            painter,
                            c,
                            r,
                            start,
                            full_sweep,
                            Stroke::new(2.5, p.surface_elevated),
                            14,
                        );
                        paint_mini_arc(
                            painter,
                            c,
                            r,
                            start,
                            full_sweep * frac.clamp(0.12, 1.0),
                            Stroke::new(2.5, col),
                            14,
                        );
                        painter.text(
                            c,
                            Align2::CENTER_CENTER,
                            format!("{:.0}", frac * 100.0),
                            FontId::monospace(9.5),
                            p.text,
                        );
                        painter.text(
                            pos2(c.x, inner.bottom() - 3.0),
                            Align2::CENTER_CENTER,
                            lbl,
                            FontId::monospace(8.5),
                            p.text_muted,
                        );
                    }
                }
                SystemMonitorTemplate::CompactTelemetry => {
                    // Slim 3-column horizontal telemetry strip
                    let cols = [
                        ("CPU", format!("{:.0}%", if cpu > 0.5 { cpu } else { 24.0 }), accent.primary),
                        ("RAM", format!("{:.0}%", if ram > 0.5 { ram } else { 52.0 }), accent.secondary),
                        ("GPU", format!("{:.0}%", if gpu > 0.5 { gpu } else { 14.0 }), accent.glow),
                    ];
                    let col_w = inner.width() / 3.0;
                    for (i, (lbl, val, col)) in cols.into_iter().enumerate() {
                        let cx = inner.left() + col_w * (i as f32 + 0.5);
                        if i > 0 {
                            let dx = inner.left() + col_w * (i as f32);
                            painter.line_segment(
                                [pos2(dx, inner.top() + 3.0), pos2(dx, inner.bottom() - 3.0)],
                                Stroke::new(0.75, p.border),
                            );
                        }
                        painter.text(
                            pos2(cx, inner.center().y - 5.0),
                            Align2::CENTER_CENTER,
                            lbl,
                            FontId::monospace(8.5),
                            p.text_muted,
                        );
                        painter.text(
                            pos2(cx, inner.center().y + 6.0),
                            Align2::CENTER_CENTER,
                            val,
                            FontId::monospace(11.0),
                            col,
                        );
                    }
                }
                SystemMonitorTemplate::EditorialHud => {
                    // Vertical left accent rail with crisp top diamond node
                    let rail_x = inner.left() + 3.0;
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 5.0), pos2(rail_x, inner.bottom() - 3.0)],
                        Stroke::new(1.8, with_alpha(accent.primary, 195)),
                    );
                    painter.line_segment(
                        [pos2(rail_x, inner.top() + 5.0), pos2(rail_x, inner.center().y)],
                        Stroke::new(1.8, accent.secondary),
                    );
                    paint_mini_diamond(painter, pos2(rail_x, inner.top() + 5.0), 2.5, accent.secondary);

                    let cpu_v = if cpu > 0.5 { cpu } else { 32.0 };
                    let ram_v = if ram > 0.5 { ram } else { 58.0 };
                    let gpu_v = if gpu > 0.5 { gpu } else { 18.0 };
                    let rows = [
                        ("CPU", cpu_v, accent.primary),
                        ("RAM", ram_v, accent.secondary),
                        ("GPU", gpu_v, accent.glow),
                    ];
                    let row_x0 = rail_x + 9.0;
                    let row_w = (inner.right() - row_x0 - 2.0).max(36.0);
                    let step = inner.height() / 3.0;
                    for (i, (lbl, pct, col)) in rows.into_iter().enumerate() {
                        let y = inner.top() + step * (i as f32 + 0.42);
                        painter.text(
                            pos2(row_x0, y),
                            Align2::LEFT_CENTER,
                            lbl,
                            FontId::monospace(8.5),
                            p.text_muted,
                        );
                        painter.text(
                            pos2(row_x0 + row_w, y),
                            Align2::RIGHT_CENTER,
                            format!("{pct:.0}%"),
                            FontId::monospace(10.0),
                            p.text,
                        );
                        let bar_y = y + 7.0;
                        painter.rect_filled(
                            Rect::from_min_size(pos2(row_x0, bar_y), vec2(row_w, 2.0)),
                            CornerRadius::same(1),
                            with_alpha(p.surface_elevated, 200),
                        );
                        painter.rect_filled(
                            Rect::from_min_size(
                                pos2(row_x0, bar_y),
                                vec2(row_w * (pct / 100.0).clamp(0.14, 1.0), 2.0),
                            ),
                            CornerRadius::same(1),
                            col,
                        );
                    }
                }
            }
        }
        DesktopWidgetKind::AudioVisualizer => {
            let heights = [
                0.28_f32, 0.52, 0.78, 0.94, 0.65, 0.86, 0.48, 0.72, 0.90, 0.56, 0.38, 0.64,
            ];
            match settings.audio_visualizer.mode {
                AudioVisualizerMode::SpectrumBars => {
                    let count = heights.len();
                    let gap = 3.0;
                    let bar_w = ((inner.width() - gap * (count as f32 - 1.0)) / count as f32).max(3.0);
                    for (i, &h_frac) in heights.iter().enumerate() {
                        let bh = (inner.height() - 4.0) * h_frac;
                        let x = inner.left() + (i as f32) * (bar_w + gap);
                        let b_rect = Rect::from_min_max(
                            pos2(x, inner.bottom() - 2.0 - bh),
                            pos2(x + bar_w, inner.bottom() - 2.0),
                        );
                        let col = if h_frac > 0.72 { accent.secondary } else { accent.primary };
                        painter.rect_filled(b_rect, CornerRadius::same(2), col);
                    }
                }
                AudioVisualizerMode::MirroredWave => {
                    let mid_y = inner.center().y;
                    let max_amp = (inner.height() * 0.44).max(6.0);
                    let mut top_pts = Vec::with_capacity(heights.len());
                    let mut bot_pts = Vec::with_capacity(heights.len());
                    for (i, &h_frac) in heights.iter().enumerate() {
                        let t = i as f32 / (heights.len() - 1) as f32;
                        let x = inner.left() + t * inner.width();
                        let dy = h_frac * max_amp;
                        top_pts.push(pos2(x, mid_y - dy));
                        bot_pts.push(pos2(x, mid_y + dy));
                    }
                    painter.add(Shape::line(top_pts, Stroke::new(1.75, accent.secondary)));
                    painter.add(Shape::line(bot_pts, Stroke::new(1.75, accent.primary)));
                    painter.line_segment(
                        [pos2(inner.left(), mid_y), pos2(inner.right(), mid_y)],
                        Stroke::new(0.75, p.border_strong),
                    );
                }
                AudioVisualizerMode::NeonArc => {
                    let center = pos2(inner.center().x, inner.bottom() - 3.0);
                    let radius = (inner.height() - 8.0).min(inner.width() * 0.36).max(16.0);
                    for (i, &h_frac) in heights.iter().enumerate() {
                        let frac = i as f32 / (heights.len() - 1) as f32;
                        let angle = std::f32::consts::PI + frac * std::f32::consts::PI;
                        let dir = vec2(angle.cos(), angle.sin());
                        let p0 = center + dir * (radius * 0.58);
                        let p1 = center + dir * (radius * (0.58 + 0.54 * h_frac));
                        let col = if h_frac > 0.7 { accent.secondary } else { accent.primary };
                        painter.line_segment([p0, p1], Stroke::new(2.2, col));
                    }
                }
                AudioVisualizerMode::LiquidOrbit => {
                    // 360° circular orb with radiating spectrum rays
                    let c = inner.center();
                    let core_r = (inner.height() * 0.24).clamp(9.0, 14.0);
                    painter.circle_filled(c, core_r, with_alpha(accent.primary, 65));
                    painter.circle_stroke(c, core_r, Stroke::new(1.5, accent.secondary));
                    let rays = 16;
                    for i in 0..rays {
                        let angle = (i as f32 / rays as f32) * std::f32::consts::TAU;
                        let h_frac = heights[i % heights.len()];
                        let dir = vec2(angle.cos(), angle.sin());
                        let p0 = c + dir * (core_r + 2.0);
                        let p1 = c + dir * (core_r + 4.0 + h_frac * 12.0);
                        let col = if h_frac > 0.7 { accent.secondary } else { accent.primary };
                        painter.line_segment([p0, p1], Stroke::new(2.0, col));
                    }
                }
                AudioVisualizerMode::RibbonEqualizer => {
                    // Flowing dual-curve harmonic wave ribbon
                    let segs = 24;
                    let mut upper = Vec::with_capacity(segs + 1);
                    let mut lower = Vec::with_capacity(segs + 1);
                    let mid_y = inner.center().y;
                    let amp = (inner.height() * 0.36).max(6.0);
                    for i in 0..=segs {
                        let t = i as f32 / segs as f32;
                        let x = inner.left() + t * inner.width();
                        let wave = (t * std::f32::consts::TAU * 1.5).sin() * amp * 0.72
                            + (t * std::f32::consts::TAU * 3.0).cos() * amp * 0.28;
                        let spread = 4.0 + (t * std::f32::consts::PI).sin() * 5.0;
                        let u_pt = pos2(x, mid_y + wave - spread * 0.5);
                        let l_pt = pos2(x, mid_y + wave + spread * 0.5);
                        if i % 3 == 0 {
                            painter.line_segment(
                                [u_pt, l_pt],
                                Stroke::new(1.0, with_alpha(accent.glow, 110)),
                            );
                        }
                        upper.push(u_pt);
                        lower.push(l_pt);
                    }
                    painter.add(Shape::line(upper, Stroke::new(2.0, accent.secondary)));
                    painter.add(Shape::line(lower, Stroke::new(1.5, accent.primary)));
                }
                AudioVisualizerMode::HorizonSkyline => {
                    // Sharp editorial mountain silhouette rising off a glowing horizon line
                    // with a soft mirror reflection below.
                    let horizon_y = inner.top() + inner.height() * 0.66;
                    let max_up = (horizon_y - inner.top() - 2.0).max(12.0);
                    let max_down = (inner.bottom() - horizon_y - 2.0).max(7.0);
                    let peaks = [
                        0.18_f32, 0.44, 0.82, 0.52, 0.96, 0.66, 0.34, 0.78, 0.90, 0.48, 0.28, 0.56,
                    ];

                    let mut crest = Vec::with_capacity(peaks.len() + 2);
                    let mut mirror = Vec::with_capacity(peaks.len() + 2);
                    crest.push(pos2(inner.left(), horizon_y));
                    mirror.push(pos2(inner.left(), horizon_y));

                    for (i, &h_frac) in peaks.iter().enumerate() {
                        let t = (i as f32 + 1.0) / (peaks.len() as f32 + 1.0);
                        let x = inner.left() + t * inner.width();
                        let top_pt = pos2(x, horizon_y - h_frac * max_up);
                        let bot_pt = pos2(x, horizon_y + h_frac * max_down * 0.85);
                        crest.push(top_pt);
                        mirror.push(bot_pt);

                        // Translucent vertical mountain fill ribs + subtle mirror reflection ribs
                        painter.line_segment(
                            [top_pt, pos2(x, horizon_y)],
                            Stroke::new(3.0, with_alpha(accent.primary, 78)),
                        );
                        painter.line_segment(
                            [pos2(x, horizon_y), bot_pt],
                            Stroke::new(2.2, with_alpha(accent.primary, 42)),
                        );
                    }
                    crest.push(pos2(inner.right(), horizon_y));
                    mirror.push(pos2(inner.right(), horizon_y));

                    // Fill upper triangle slices cleanly for solid mountain silhouette feel
                    for seg in crest.windows(2) {
                        let poly = vec![
                            pos2(seg[0].x, horizon_y),
                            seg[0],
                            seg[1],
                            pos2(seg[1].x, horizon_y),
                        ];
                        painter.add(Shape::convex_polygon(
                            poly,
                            with_alpha(accent.primary, 62),
                            Stroke::NONE,
                        ));
                    }

                    // Soft mirror reflection polyline below horizon
                    painter.add(Shape::line(
                        mirror,
                        Stroke::new(1.15, with_alpha(accent.secondary, 95)),
                    ));
                    // Sharp luminous mountain crest polyline above horizon
                    painter.add(Shape::line(crest, Stroke::new(1.8, accent.secondary)));

                    // Glowing horizon baseline
                    painter.line_segment(
                        [pos2(inner.left(), horizon_y), pos2(inner.right(), horizon_y)],
                        Stroke::new(3.6, with_alpha(accent.glow, 72)),
                    );
                    painter.line_segment(
                        [pos2(inner.left(), horizon_y), pos2(inner.right(), horizon_y)],
                        Stroke::new(1.2, Color32::WHITE),
                    );
                }
            }
        }
        DesktopWidgetKind::NetworkBattery => {
            let down = format_net_rate_compact(telemetry.system_metrics.net_down_bps);
            let up = format_net_rate_compact(telemetry.system_metrics.net_up_bps);
            let bat_pct = telemetry.system_metrics.battery_percent.unwrap_or(100).min(100);
            let fill_col = if bat_pct <= 20 { p.warning } else { accent.secondary };

            match settings.network_battery.template {
                NetworkBatteryTemplate::DualDeck => {
                    painter.text(
                        pos2(inner.left(), inner.top() + 12.0),
                        Align2::LEFT_CENTER,
                        format!("↓ {down}/s"),
                        FontId::monospace(11.5),
                        accent.secondary,
                    );
                    painter.text(
                        pos2(inner.left(), inner.top() + 32.0),
                        Align2::LEFT_CENTER,
                        format!("↑ {up}/s"),
                        FontId::monospace(11.5),
                        accent.primary,
                    );

                    let bat_rect = Rect::from_min_size(
                        pos2(inner.right() - 54.0, inner.center().y - 11.0),
                        vec2(50.0, 22.0),
                    );
                    painter.rect_stroke(
                        bat_rect,
                        studio.radius_xs(),
                        Stroke::new(1.25, p.border_strong),
                        StrokeKind::Inside,
                    );
                    let fill_w = ((bat_rect.width() - 6.0) * (f32::from(bat_pct) / 100.0)).max(6.0);
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(bat_rect.left() + 3.0, bat_rect.top() + 3.0),
                            vec2(fill_w, 16.0),
                        ),
                        CornerRadius::same(2),
                        with_alpha(fill_col, 155),
                    );
                    painter.text(
                        bat_rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{bat_pct}%"),
                        FontId::monospace(10.0),
                        p.text,
                    );
                }
                NetworkBatteryTemplate::SlimCapsule => {
                    // Compact single-row horizontal capsule
                    painter.text(
                        pos2(inner.left(), inner.center().y),
                        Align2::LEFT_CENTER,
                        format!("↓{down}  ↑{up}"),
                        FontId::monospace(10.0),
                        accent.secondary,
                    );
                    let div_x = inner.right() - 50.0;
                    painter.line_segment(
                        [pos2(div_x, inner.top() + 3.0), pos2(div_x, inner.bottom() - 3.0)],
                        Stroke::new(0.75, p.border),
                    );
                    let bat_rect = Rect::from_min_size(
                        pos2(div_x + 8.0, inner.center().y - 7.0),
                        vec2(38.0, 14.0),
                    );
                    painter.rect_stroke(
                        bat_rect,
                        CornerRadius::same(3),
                        Stroke::new(1.0, p.border_strong),
                        StrokeKind::Inside,
                    );
                    let fill_w = ((bat_rect.width() - 4.0) * (f32::from(bat_pct) / 100.0)).max(5.0);
                    painter.rect_filled(
                        Rect::from_min_size(
                            pos2(bat_rect.left() + 2.0, bat_rect.top() + 2.0),
                            vec2(fill_w, 10.0),
                        ),
                        CornerRadius::same(2),
                        with_alpha(fill_col, 155),
                    );
                    painter.text(
                        bat_rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{bat_pct}%"),
                        FontId::monospace(8.5),
                        p.text,
                    );
                }
            }
        }
        DesktopWidgetKind::CountdownTimer => {
            let secs = if dw.timer_running || dw.timer_remaining_secs > 0 {
                u64::from(dw.timer_remaining_secs)
            } else {
                u64::from(settings.timer.countdown_secs)
            };

            match settings.timer.template {
                TimerTemplate::RadialRing => {
                    let ring_c = pos2(inner.left() + 24.0, inner.center().y);
                    let ring_r = 18.0;
                    painter.circle_stroke(ring_c, ring_r, Stroke::new(2.5, p.surface_elevated));
                    paint_mini_arc(
                        painter,
                        ring_c,
                        ring_r,
                        -std::f32::consts::FRAC_PI_2,
                        std::f32::consts::TAU * 0.72,
                        Stroke::new(2.5, accent.secondary),
                        20,
                    );
                    painter.text(
                        pos2(inner.left() + 52.0, inner.center().y - 6.0),
                        Align2::LEFT_CENTER,
                        format_countdown(secs),
                        FontId::monospace(17.5),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.left() + 52.0, inner.center().y + 13.0),
                        Align2::LEFT_CENTER,
                        settings.timer.mode.display_label(),
                        FontId::proportional(10.0),
                        accent.secondary,
                    );
                }
                TimerTemplate::FocusBanner => {
                    // Horizontal focus banner with big digits, mode tag, linear bar, play dot
                    painter.text(
                        pos2(inner.left() + 2.0, inner.center().y - 4.0),
                        Align2::LEFT_CENTER,
                        format_countdown(secs),
                        FontId::monospace(16.0),
                        p.text,
                    );
                    painter.text(
                        pos2(inner.left() + 62.0, inner.center().y - 4.0),
                        Align2::LEFT_CENTER,
                        settings.timer.mode.display_label(),
                        FontId::proportional(9.5),
                        accent.secondary,
                    );
                    let play_c = pos2(inner.right() - 9.0, inner.center().y - 3.0);
                    painter.circle_filled(play_c, 7.0, accent.primary);
                    paint_icon(
                        painter,
                        Rect::from_center_size(play_c, vec2(8.0, 8.0)),
                        Icon::Play,
                        p.on_accent,
                    );
                    let track = Rect::from_min_size(
                        pos2(inner.left() + 2.0, inner.bottom() - 4.0),
                        vec2(inner.width() - 4.0, 3.0),
                    );
                    painter.rect_filled(track, CornerRadius::same(2), p.surface_elevated);
                    painter.rect_filled(
                        Rect::from_min_size(track.min, vec2(track.width() * 0.68, 3.0)),
                        CornerRadius::same(2),
                        accent.secondary,
                    );
                }
                TimerTemplate::EditorialClock => {
                    // Giant translucent `25:00` behind bright overlapping `Focus` label + thin bottom hairline
                    let cx = inner.center().x;
                    let hero_y = inner.center().y - 5.0;
                    let digits = format_countdown(secs);
                    painter.text(
                        pos2(cx + 1.0, hero_y + 1.0),
                        Align2::CENTER_CENTER,
                        &digits,
                        FontId::monospace(25.0),
                        with_alpha(p.surface_sunken, 155),
                    );
                    painter.text(
                        pos2(cx, hero_y),
                        Align2::CENTER_CENTER,
                        digits,
                        FontId::monospace(25.0),
                        with_alpha(accent.secondary, 95),
                    );
                    let overlay_lbl = match settings.timer.mode {
                        TimerMode::Stopwatch => "Stopwatch",
                        TimerMode::Countdown | TimerMode::Pomodoro => "Focus",
                    };
                    painter.text(
                        pos2(cx, hero_y + 1.0),
                        Align2::CENTER_CENTER,
                        overlay_lbl,
                        FontId::proportional(13.5),
                        with_alpha(accent.glow, 165),
                    );
                    painter.text(
                        pos2(cx, hero_y),
                        Align2::CENTER_CENTER,
                        overlay_lbl,
                        FontId::proportional(13.0),
                        Color32::WHITE,
                    );

                    // Thin bottom progress hairline with luminous playhead dot
                    let track_y = inner.bottom() - 4.5;
                    let x0 = inner.left() + 6.0;
                    let x1 = inner.right() - 6.0;
                    let head_x = x0 + (x1 - x0) * 0.68;
                    painter.line_segment(
                        [pos2(x0, track_y), pos2(x1, track_y)],
                        Stroke::new(1.5, p.surface_elevated),
                    );
                    painter.line_segment(
                        [pos2(x0, track_y), pos2(head_x, track_y)],
                        Stroke::new(1.8, accent.secondary),
                    );
                    painter.circle_filled(pos2(head_x, track_y), 2.2, Color32::WHITE);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_widget_inspector(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    ui_state: &mut WidgetsUiState,
    settings: &mut DesktopWidgetsSettings,
    monitors: &[MonitorInfo],
    telemetry: &DaemonTelemetry,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let kind = ui_state.selected_kind;
    let kind_label = desktop_widget_label_i18n(kind, lang);
    let mut inst = settings
        .instance(kind)
        .cloned()
        .unwrap_or_else(|| DesktopWidgetInstanceConfig::default_for(kind));

    studio_card(ui, p, studio, 16, |ui| {
        ui.spacing_mut().item_spacing.y = 10.0;

        // ============================================================
        // Inspector Header
        // ============================================================
        ui.horizontal(|ui| {
            let (ic_rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            paint_icon(ui.painter(), ic_rect, icon_for_desktop_widget(kind), p.accent_cyan);
            ui.label(
                RichText::new(kind_label)
                    .size(15.5)
                    .strong()
                    .color(p.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(
                    ui,
                    p,
                    &mut inst.enabled,
                    &format!("Inspector Enable {kind_label}"),
                )
                .changed()
                {
                    *settings.instance_mut(kind) = inst.clone().clamped();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(format!(
                            "{kind_label}: {}",
                            if inst.enabled {
                                tr(lang, "Bật", "ON")
                            } else {
                                tr(lang, "Tắt", "OFF")
                            }
                        )),
                        throttled: false,
                        release_commit: true,
                    });
                }
            });
        });

        ui.horizontal_wrapped(|ui| {
            let (pin_lbl, pin_bg, pin_fg) = if inst.always_on_top {
                (t.dw_always_on_top, p.warning_subtle, p.on_warning_subtle)
            } else {
                (t.dw_pinned_desktop, p.info_subtle, p.on_info_subtle)
            };
            status_pill(ui, studio, Icon::Widgets, pin_lbl, pin_bg, pin_fg);
            if inst.locked || settings.layout_locked {
                status_pill(
                    ui,
                    studio,
                    Icon::Lock,
                    if settings.layout_locked {
                        t.dw_layout_locked
                    } else {
                        t.dw_position_locked
                    },
                    p.warning_subtle,
                    p.on_warning_subtle,
                );
            }
            if inst.surface_effect != WidgetSurfaceEffect::None {
                status_pill(
                    ui,
                    studio,
                    Icon::Sparkles,
                    inst.surface_effect.display_label(),
                    p.accent_subtle,
                    p.on_accent_subtle,
                );
            }
        });

        hairline_divider(ui, p);

        // ============================================================
        // Section 1 — Layout Template (TOP of Inspector)
        // ============================================================
        section_heading(ui, p, t.dw_sec_template);
        render_layout_template_picker(ui, p, studio, lang, kind, settings, actions);

        hairline_divider(ui, p);

        // ============================================================
        // Section 2 — Card Style, Accent Palette & Surface Effect
        // ============================================================
        section_heading(ui, p, t.dw_sec_style_effects);

        // 5 Visual Card Styles in a clean 2-column grid (2 + 2 + 1)
        let all_styles = DesktopWidgetStyle::ALL;
        for chunk in all_styles.chunks(2) {
            if chunk.len() == 2 {
                ui.columns(2, |cols| {
                    for (idx, &style) in chunk.iter().enumerate() {
                        let selected = inst.style == style;
                        if selectable_style_card(
                            &mut cols[idx],
                            p,
                            studio,
                            lang,
                            style,
                            inst.accent_theme,
                            selected,
                        )
                        .accessible_name(format!("Card Style: {}", style.display_label()))
                        .clicked()
                            && !selected
                        {
                            inst.style = style;
                            *settings.instance_mut(kind) = inst.clone().clamped();
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: Some(match lang {
                                    UiLanguage::Vietnamese => format!(
                                        "Phong cách {kind_label}: {}",
                                        style.display_label()
                                    ),
                                    UiLanguage::English => format!(
                                        "{kind_label} style: {}",
                                        style.display_label()
                                    ),
                                }),
                                throttled: false,
                                release_commit: true,
                            });
                        }
                    }
                });
            } else if let Some(&style) = chunk.first() {
                let selected = inst.style == style;
                if selectable_style_card(ui, p, studio, lang, style, inst.accent_theme, selected)
                    .accessible_name(format!("Card Style: {}", style.display_label()))
                    .clicked()
                    && !selected
                {
                    inst.style = style;
                    *settings.instance_mut(kind) = inst.clone().clamped();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(match lang {
                            UiLanguage::Vietnamese => format!(
                                "Phong cách {kind_label}: {}",
                                style.display_label()
                            ),
                            UiLanguage::English => format!(
                                "{kind_label} style: {}",
                                style.display_label()
                            ),
                        }),
                        throttled: false,
                        release_commit: true,
                    });
                }
            }
        }

        // 6 Circular Dual-Tone Accent Palette Swatches
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t.dw_accent_palette)
                    .size(12.5)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(inst.accent_theme.display_label())
                        .size(11.5)
                        .strong()
                        .color(p.accent_text),
                );
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for accent_theme in WidgetAccentTheme::ALL {
                let selected = inst.accent_theme == accent_theme;
                if accent_swatch_button(ui, p, accent_theme, selected)
                    .on_hover_text(accent_theme.display_label())
                    .clicked()
                    && !selected
                {
                    inst.accent_theme = accent_theme;
                    *settings.instance_mut(kind) = inst.clone().clamped();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(match lang {
                            UiLanguage::Vietnamese => format!(
                                "Màu nhấn {kind_label}: {}",
                                accent_theme.display_label()
                            ),
                            UiLanguage::English => format!(
                                "{kind_label} accent: {}",
                                accent_theme.display_label()
                            ),
                        }),
                        throttled: false,
                        release_commit: true,
                    });
                }
            }
        });

        // 4 Surface Effects (None, Breathing Glow, Border Shimmer, Audio Glow)
        ui.add_space(2.0);
        ui.label(
            RichText::new(t.dw_surface_effect)
                .size(12.5)
                .color(p.text_secondary),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().item_spacing.y = 6.0;
            for effect in WidgetSurfaceEffect::ALL {
                let selected = inst.surface_effect == effect;
                if filter_chip(ui, p, studio, effect.display_label(), None, selected)
                    .accessible_name(format!("Surface Effect: {}", effect.display_label()))
                    .clicked()
                    && !selected
                {
                    inst.surface_effect = effect;
                    *settings.instance_mut(kind) = inst.clone().clamped();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(format!(
                            "{kind_label}: {}",
                            effect.display_label()
                        )),
                        throttled: false,
                        release_commit: true,
                    });
                }
            }
        });
        ui.label(
            RichText::new(t.dw_zero_fps_hint)
                .size(11.0)
                .color(p.text_muted),
        );

        // One-click Apply Theme to All 7 Widgets
        if secondary_button(
            ui,
            p,
            studio,
            t.dw_apply_theme_all,
            Some(Icon::Sparkles),
        )
        .accessible_name(t.dw_apply_theme_all)
        .on_hover_text(t.dw_apply_theme_all_tip)
        .clicked()
        {
            settings.apply_theme_to_all(
                Some(inst.style),
                Some(inst.accent_theme),
                Some(inst.surface_effect),
            );
            actions.push(ViewAction::UpdateDesktopWidgets {
                config: settings.clone().clamped(),
                toast: Some(format!(
                    "{} · {}",
                    inst.style.display_label(),
                    inst.accent_theme.display_label()
                )),
                throttled: false,
                release_commit: true,
            });
        }

        // Scale slider (75% - 150%, throttled)
        let mut scale_pct = (inst.scale * 100.0).round() as u32;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.dw_scale).size(12.5).color(p.text_secondary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{scale_pct}%"))
                        .monospace()
                        .size(12.5)
                        .color(p.accent_text),
                );
            });
        });
        let scale_resp = ui
            .add(egui::Slider::new(&mut scale_pct, 75..=150).show_value(false))
            .accessible_name("Widget Scale");
        if scale_resp.changed() || scale_resp.drag_stopped() {
            inst.scale = (scale_pct as f32) / 100.0;
            *settings.instance_mut(kind) = inst.clone().clamped();
            actions.push(ViewAction::UpdateDesktopWidgets {
                config: settings.clone().clamped(),
                toast: None,
                throttled: true,
                release_commit: scale_resp.drag_stopped(),
            });
        }

        // Glass Opacity slider (0% - 100%, enabled for non-Minimal card styles)
        let glass_enabled = inst.style != DesktopWidgetStyle::MinimalFloating;
        let mut opacity_pct = ((f32::from(inst.opacity) / 255.0) * 100.0).round() as u32;
        ui.add_enabled_ui(glass_enabled, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t.dw_glass_opacity)
                        .size(12.5)
                        .color(if glass_enabled {
                            p.text_secondary
                        } else {
                            p.text_muted
                        }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{opacity_pct}%"))
                            .monospace()
                            .size(12.5)
                            .color(p.accent_text),
                    );
                });
            });
            let op_resp = ui
                .add(egui::Slider::new(&mut opacity_pct, 0..=100).show_value(false))
                .accessible_name("Widget Glass Opacity");
            if op_resp.changed() || op_resp.drag_stopped() {
                inst.opacity = ((opacity_pct as f32 / 100.0) * 255.0).round() as u8;
                *settings.instance_mut(kind) = inst.clone().clamped();
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: true,
                    release_commit: op_resp.drag_stopped(),
                });
            }
        });

        hairline_divider(ui, p);

        // ============================================================
        // Section 3 — Placement & Behavior
        // ============================================================
        section_heading(ui, p, t.dw_sec_placement);

        // Target Monitor selector
        let current_mon_label = match &inst.monitor_key {
            None => t.dw_primary_monitor.to_string(),
            Some(key) => monitors
                .iter()
                .enumerate()
                .find(|(_, m)| &m.monitor_key == key)
                .map(|(i, m)| format!("Monitor #{} ({})", i + 1, m.friendly_name))
                .unwrap_or_else(|| key.clone()),
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t.dw_target_monitor)
                    .size(12.5)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut chosen = inst.monitor_key.clone();
                let mut changed = false;
                egui::ComboBox::from_id_salt("widget_target_monitor_combo")
                    .width(172.0)
                    .selected_text(truncate_label(&current_mon_label, 22))
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(chosen.is_none(), t.dw_primary_monitor)
                            .clicked()
                        {
                            chosen = None;
                            changed = true;
                        }
                        for (idx, m) in monitors.iter().enumerate() {
                            let is_sel = chosen.as_deref() == Some(m.monitor_key.as_str());
                            let lbl = format!("Monitor #{} ({})", idx + 1, m.friendly_name);
                            if ui.selectable_label(is_sel, lbl).clicked() {
                                chosen = Some(m.monitor_key.clone());
                                changed = true;
                            }
                        }
                    })
                    .response
                    .accessible_name("Widget Target Monitor");
                if changed {
                    inst.monitor_key = chosen;
                    *settings.instance_mut(kind) = inst.clone().clamped();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(format!("{kind_label} -> {}", t.dw_target_monitor)),
                        throttled: false,
                        release_commit: true,
                    });
                }
            });
        });

        // Quick Corner Snap buttons (TL / TR / BL / BR)
        let target_mon_info = inst
            .monitor_key
            .as_deref()
            .and_then(|k| monitors.iter().find(|m| m.monitor_key == k))
            .or_else(|| monitors.iter().find(|m| m.is_primary))
            .or_else(|| monitors.first());

        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t.dw_quick_snap)
                    .size(12.5)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for corner in [
                    SnapCorner::BottomRight,
                    SnapCorner::BottomLeft,
                    SnapCorner::TopRight,
                    SnapCorner::TopLeft,
                ] {
                    if filter_chip(ui, p, studio, corner.short_label(), None, false)
                        .accessible_name(corner.accessible_label())
                        .clicked()
                    {
                        let (x, y) = compute_corner_snap_position(
                            kind,
                            settings,
                            inst.scale,
                            corner,
                            target_mon_info,
                        );
                        inst.x_px = x;
                        inst.y_px = y;
                        *settings.instance_mut(kind) = inst.clone().clamped();
                        actions.push(ViewAction::UpdateDesktopWidgets {
                            config: settings.clone().clamped(),
                            toast: Some(format!("{kind_label} ({x}, {y})")),
                            throttled: false,
                            release_commit: true,
                        });
                    }
                }
            });
        });

        // Behavior toggles: Always on Top, Lock Position, Click-Through
        if inspector_toggle_row(
            ui,
            p,
            t.dw_always_on_top,
            &mut inst.always_on_top,
            "Toggle: Always on Top",
        ) {
            *settings.instance_mut(kind) = inst.clone().clamped();
            actions.push(ViewAction::UpdateDesktopWidgets {
                config: settings.clone().clamped(),
                toast: None,
                throttled: false,
                release_commit: true,
            });
        }
        if inspector_toggle_row(
            ui,
            p,
            t.dw_lock_position,
            &mut inst.locked,
            "Toggle: Lock Widget Position",
        ) {
            if !inst.locked {
                inst.click_through = false;
            }
            *settings.instance_mut(kind) = inst.clone().clamped();
            actions.push(ViewAction::UpdateDesktopWidgets {
                config: settings.clone().clamped(),
                toast: None,
                throttled: false,
                release_commit: true,
            });
        }
        if inspector_toggle_row(
            ui,
            p,
            t.dw_click_through,
            &mut inst.click_through,
            "Toggle: Click-Through",
        ) {
            if inst.click_through {
                inst.locked = true;
            }
            *settings.instance_mut(kind) = inst.clone().clamped();
            actions.push(ViewAction::UpdateDesktopWidgets {
                config: settings.clone().clamped(),
                toast: None,
                throttled: false,
                release_commit: true,
            });
        }

        hairline_divider(ui, p);

        // ============================================================
        // Section 4 — Widget-Specific Controls
        // ============================================================
        section_heading(ui, p, t.dw_sec_controls);
        render_widget_specific_controls(
            ui, p, studio, lang, ui_state, kind, settings, telemetry, actions,
        );
    });
}

/// Compact, full-column selectable chip used in the Inspector's 2-column Layout Template grid
/// so all 8 Clock templates and all other widget templates align cleanly without clipping.
fn template_grid_chip(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    a11y_label: &str,
    selected: bool,
) -> egui::Response {
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 29.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), a11y_label));

    if ui.is_rect_visible(rect) {
        let (fill, stroke, text_col) = if selected {
            (
                p.accent_subtle,
                Stroke::new(1.25, p.accent),
                p.on_accent_subtle,
            )
        } else if resp.hovered() {
            (p.surface_hover, Stroke::new(studio.hairline(), p.accent_sky), p.text)
        } else {
            (
                p.surface_elevated,
                Stroke::new(studio.hairline(), p.border_card),
                p.text_secondary,
            )
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_sm(), fill);
        painter.rect_stroke(rect, studio.radius_sm(), stroke, StrokeKind::Inside);

        let mut text_x = rect.left() + 9.0;
        if selected {
            painter.circle_filled(pos2(rect.left() + 10.0, rect.center().y), 2.6, p.accent_cyan);
            text_x += 8.0;
        }
        let max_text_w = (rect.right() - text_x - 6.0).max(40.0);
        let font = FontId::proportional(11.8);
        let galley = painter.layout_no_wrap(label.to_string(), font.clone(), text_col);
        if galley.size().x <= max_text_w {
            painter.galley(
                pos2(text_x, rect.center().y - galley.size().y * 0.5),
                galley,
                text_col,
            );
        } else {
            let trimmed = truncate_label(label, 16);
            let fallback = painter.layout_no_wrap(trimmed, font, text_col);
            painter.galley(
                pos2(text_x, rect.center().y - fallback.size().y * 0.5),
                fallback,
                text_col,
            );
        }
    }
    resp
}

fn render_template_grid<T: Copy + Eq>(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    items: &[T],
    current: &mut T,
    kind_prefix: &str,
    label_of: fn(T) -> &'static str,
) -> Option<&'static str> {
    let mut changed_label = None;
    ui.spacing_mut().item_spacing.y = 6.0;
    for chunk in items.chunks(2) {
        if chunk.len() == 2 {
            ui.columns(2, |cols| {
                for (idx, &item) in chunk.iter().enumerate() {
                    let lbl = label_of(item);
                    let sel = *current == item;
                    let a11y = format!("Template: {kind_prefix} — {lbl}");
                    if template_grid_chip(&mut cols[idx], p, studio, lbl, &a11y, sel).clicked()
                        && !sel
                    {
                        *current = item;
                        changed_label = Some(lbl);
                    }
                }
            });
        } else if let Some(&item) = chunk.first() {
            let lbl = label_of(item);
            let sel = *current == item;
            let a11y = format!("Template: {kind_prefix} — {lbl}");
            if template_grid_chip(ui, p, studio, lbl, &a11y, sel).clicked() && !sel {
                *current = item;
                changed_label = Some(lbl);
            }
        }
    }
    changed_label
}

fn render_layout_template_picker(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    kind: DesktopWidgetKind,
    settings: &mut DesktopWidgetsSettings,
    actions: &mut Vec<ViewAction>,
) {
    let changed_label = match kind {
        DesktopWidgetKind::ClockCalendar => render_template_grid(
            ui,
            p,
            studio,
            &ClockTemplate::ALL,
            &mut settings.clock.template,
            "Clock",
            ClockTemplate::display_label,
        ),
        DesktopWidgetKind::Music => render_template_grid(
            ui,
            p,
            studio,
            &MusicTemplate::ALL,
            &mut settings.music.template,
            "Music",
            MusicTemplate::display_label,
        ),
        DesktopWidgetKind::SystemMonitor => render_template_grid(
            ui,
            p,
            studio,
            &SystemMonitorTemplate::ALL,
            &mut settings.system_monitor.template,
            "System Monitor",
            SystemMonitorTemplate::display_label,
        ),
        DesktopWidgetKind::AudioVisualizer => render_template_grid(
            ui,
            p,
            studio,
            &AudioVisualizerMode::ALL,
            &mut settings.audio_visualizer.mode,
            "Audio Visualizer",
            AudioVisualizerMode::display_label,
        ),
        DesktopWidgetKind::Weather => render_template_grid(
            ui,
            p,
            studio,
            &WeatherTemplate::ALL,
            &mut settings.weather.template,
            "Weather",
            WeatherTemplate::display_label,
        ),
        DesktopWidgetKind::NetworkBattery => render_template_grid(
            ui,
            p,
            studio,
            &NetworkBatteryTemplate::ALL,
            &mut settings.network_battery.template,
            "Network & Battery",
            NetworkBatteryTemplate::display_label,
        ),
        DesktopWidgetKind::CountdownTimer => render_template_grid(
            ui,
            p,
            studio,
            &TimerTemplate::ALL,
            &mut settings.timer.template,
            "Timer",
            TimerTemplate::display_label,
        ),
    };

    if let Some(tpl_name) = changed_label {
        let kind_label = desktop_widget_label_i18n(kind, lang);
        actions.push(ViewAction::UpdateDesktopWidgets {
            config: settings.clone().clamped(),
            toast: Some(match lang {
                UiLanguage::Vietnamese => format!("Mẫu {kind_label}: {tpl_name}"),
                UiLanguage::English => format!("{kind_label} template: {tpl_name}"),
            }),
            throttled: false,
            release_commit: true,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_widget_specific_controls(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    ui_state: &mut WidgetsUiState,
    kind: DesktopWidgetKind,
    settings: &mut DesktopWidgetsSettings,
    telemetry: &DaemonTelemetry,
    actions: &mut Vec<ViewAction>,
) {
    match kind {
        DesktopWidgetKind::Music => {
            let mut changed = false;
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện ảnh bìa album", "Show Album Art"),
                &mut settings.music.show_album_art,
                "Toggle: Show Album Art",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện thanh tiến trình", "Show Progress Bar"),
                &mut settings.music.show_progress,
                "Toggle: Show Progress Bar",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện nút điều khiển nhạc", "Show Media Controls"),
                &mut settings.music.show_controls,
                "Toggle: Show Media Controls",
            );
            if changed {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }

            ui.add_space(4.0);
            ui.label(
                RichText::new(tr(lang, "Thử điều khiển nhạc nhanh", "Live Media Test Strip"))
                    .size(11.5)
                    .color(p.text_muted),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if secondary_button(ui, p, studio, tr(lang, "Trước", "Prev"), Some(Icon::SkipBack))
                    .accessible_name("Media Control: Previous Track")
                    .clicked()
                {
                    actions.push(ViewAction::MediaControl(DesktopMediaAction::Prev));
                }
                let play_lbl = if telemetry.desktop_widgets_status.music_playing {
                    tr(lang, "Tạm dừng", "Pause")
                } else {
                    tr(lang, "Phát / Dừng", "Play / Pause")
                };
                let play_ic = if telemetry.desktop_widgets_status.music_playing {
                    Icon::Pause
                } else {
                    Icon::Play
                };
                if primary_button(ui, p, studio, play_lbl, Some(play_ic))
                    .accessible_name("Media Control: Play or Pause")
                    .clicked()
                {
                    actions.push(ViewAction::MediaControl(DesktopMediaAction::PlayPause));
                }
                if secondary_button(ui, p, studio, tr(lang, "Tiếp", "Next"), Some(Icon::SkipForward))
                    .accessible_name("Media Control: Next Track")
                    .clicked()
                {
                    actions.push(ViewAction::MediaControl(DesktopMediaAction::Next));
                }
            });
        }
        DesktopWidgetKind::ClockCalendar => {
            let mut changed = false;
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Đồng hồ 24 giờ", "24-Hour Clock"),
                &mut settings.clock.use_24h,
                "Toggle: 24-Hour Clock",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện giây", "Show Seconds"),
                &mut settings.clock.show_seconds,
                "Toggle: Show Seconds",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện lưới lịch tháng", "Show Calendar Grid"),
                &mut settings.clock.show_calendar_grid,
                "Toggle: Show Calendar Grid",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Tuần bắt đầu từ Thứ 2", "Week Starts Monday"),
                &mut settings.clock.week_starts_monday,
                "Toggle: Week Starts Monday",
            );
            if changed {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }

            // Custom Quote Editor for `ClockTemplate::WideDayQuote`
            if ui_state.clock_quote_synced_from != settings.clock.custom_quote {
                ui_state.clock_quote_draft = settings.clock.custom_quote.clone();
                ui_state.clock_quote_synced_from = settings.clock.custom_quote.clone();
            }
            let wide_quote_active = settings.clock.template == ClockTemplate::WideDayQuote;
            ui.add_space(4.0);
            Frame::new()
                .fill(if wide_quote_active {
                    p.surface
                } else {
                    p.surface_section
                })
                .stroke(Stroke::new(
                    studio.hairline(),
                    if wide_quote_active {
                        p.accent_royal
                    } else {
                        p.border
                    },
                ))
                .corner_radius(studio.radius_sm())
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tr(
                                lang,
                                "Câu trích dẫn (Wide Day + Quote)",
                                "Display Quote (Wide Day + Quote)",
                            ))
                            .size(11.5)
                            .strong()
                            .color(if wide_quote_active {
                                p.accent_text
                            } else {
                                p.text_secondary
                            }),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let char_count = ui_state.clock_quote_draft.chars().count();
                            ui.label(
                                RichText::new(format!("{char_count}/160"))
                                    .monospace()
                                    .size(10.5)
                                    .color(p.text_muted),
                            );
                        });
                    });

                    let edit_resp = ui
                        .add(
                            egui::TextEdit::singleline(&mut ui_state.clock_quote_draft)
                                .char_limit(160)
                                .desired_width(ui.available_width())
                                .hint_text("Leave empty for rotating daily quote"),
                        )
                        .accessible_name("Clock Display Quote");
                    let enter_pressed =
                        edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let apply_clicked = primary_button(
                            ui,
                            p,
                            studio,
                            tr(lang, "Áp dụng", "Apply"),
                            Some(Icon::CheckCircle),
                        )
                        .accessible_name("Apply Clock Display Quote")
                        .clicked();
                        let clear_clicked = secondary_button(
                            ui,
                            p,
                            studio,
                            tr(lang, "Xóa", "Clear"),
                            Some(Icon::Close),
                        )
                        .accessible_name("Clear Clock Display Quote")
                        .clicked();

                        if apply_clicked || enter_pressed {
                            let cleaned: String = ui_state
                                .clock_quote_draft
                                .trim()
                                .chars()
                                .take(160)
                                .collect();
                            settings.clock.custom_quote = cleaned.clone();
                            ui_state.clock_quote_draft = cleaned.clone();
                            ui_state.clock_quote_synced_from = cleaned.clone();
                            let toast_msg = if cleaned.is_empty() {
                                tr(
                                    lang,
                                    "Đã khôi phục câu trích dẫn tự xoay theo ngày",
                                    "Restored rotating daily quote",
                                )
                                .to_string()
                            } else {
                                tr(
                                    lang,
                                    "Đã cập nhật câu trích dẫn đồng hồ",
                                    "Updated clock display quote",
                                )
                                .to_string()
                            };
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: Some(toast_msg),
                                throttled: false,
                                release_commit: true,
                            });
                        } else if clear_clicked {
                            settings.clock.custom_quote.clear();
                            ui_state.clock_quote_draft.clear();
                            ui_state.clock_quote_synced_from.clear();
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: Some(
                                    tr(
                                        lang,
                                        "Đã khôi phục câu trích dẫn tự xoay theo ngày",
                                        "Restored rotating daily quote",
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
        DesktopWidgetKind::Weather => {
            ui.horizontal(|ui| {
                let edit_w = (ui.available_width() - 88.0).max(120.0);
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut ui_state.weather_search_query)
                            .desired_width(edit_w)
                            .hint_text("Search city (e.g. Hanoi, Tokyo)..."),
                    )
                    .accessible_name("Search Weather City");
                let enter_pressed =
                    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (primary_button(
                    ui,
                    p,
                    studio,
                    tr(lang, "Tìm", "Search"),
                    Some(Icon::Search),
                )
                    .accessible_name("Run Weather City Search")
                    .clicked()
                    || enter_pressed)
                    && !ui_state.weather_search_query.trim().is_empty()
                {
                    ui_state.weather_searching = true;
                    ui_state.weather_search_error = None;
                    actions.push(ViewAction::SearchWeatherCity(
                        ui_state.weather_search_query.trim().to_string(),
                    ));
                }
            });

            if ui_state.weather_searching {
                ui.label(
                    RichText::new(tr(
                        lang,
                        "Đang tìm kiếm địa điểm qua Open-Meteo...",
                        "Searching Open-Meteo geocoding...",
                    ))
                    .size(11.5)
                    .color(p.accent_text),
                );
            }
            if let Some(ref err) = ui_state.weather_search_error {
                ui.label(RichText::new(err).size(11.5).color(p.danger));
            }
            if !ui_state.weather_search_results.is_empty() {
                let mut picked: Option<WeatherCityMatch> = None;
                Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(studio.hairline(), p.border))
                    .corner_radius(studio.radius_sm())
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (idx, city) in ui_state.weather_search_results.iter().enumerate() {
                            let label = format_city_match_label(city);
                            if ui
                                .selectable_label(false, &label)
                                .accessible_name(format!("Select City #{}: {label}", idx + 1))
                                .clicked()
                            {
                                picked = Some(city.clone());
                            }
                        }
                    });
                if let Some(city) = picked {
                    let display = format_city_match_label(&city);
                    settings.weather.city_name = city.name;
                    settings.weather.latitude = Some(city.latitude);
                    settings.weather.longitude = Some(city.longitude);
                    ui_state.weather_search_results.clear();
                    ui_state.weather_search_query.clear();
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: Some(match lang {
                            UiLanguage::Vietnamese => format!("Đã đặt thành phố thời tiết: {display}"),
                            UiLanguage::English => format!("Weather city set to {display}"),
                        }),
                        throttled: false,
                        release_commit: true,
                    });
                    actions.push(ViewAction::RefreshWeatherNow);
                }
            }

            if !settings.weather.city_name.trim().is_empty() {
                ui.label(
                    RichText::new(match lang {
                        UiLanguage::Vietnamese => {
                            format!("Thành phố hiện tại: {}", settings.weather.city_name)
                        }
                        UiLanguage::English => {
                            format!("Active City: {}", settings.weather.city_name)
                        }
                    })
                    .size(12.0)
                    .strong()
                    .color(p.accent_text),
                );
            }

            // Unit (°C / °F)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Đơn vị", "Unit"))
                        .size(12.5)
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for unit in [TemperatureUnit::Fahrenheit, TemperatureUnit::Celsius] {
                        let sel = settings.weather.unit == unit;
                        if filter_chip(ui, p, studio, unit.display_label(), None, sel)
                            .accessible_name(format!("Temperature Unit: {}", unit.display_label()))
                            .clicked()
                            && !sel
                        {
                            settings.weather.unit = unit;
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: None,
                                throttled: false,
                                release_commit: true,
                            });
                        }
                    }
                });
            });

            // Refresh Interval (15m / 30m / 60m)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Chu kỳ làm mới", "Refresh Interval"))
                        .size(12.5)
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for mins in [60u16, 30, 15] {
                        let sel = settings.weather.refresh_minutes == mins;
                        if filter_chip(ui, p, studio, &format!("{mins}m"), None, sel)
                            .accessible_name(format!("Weather Refresh Interval: {mins} minutes"))
                            .clicked()
                            && !sel
                        {
                            settings.weather.refresh_minutes = mins;
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: None,
                                throttled: false,
                                release_commit: true,
                            });
                        }
                    }
                });
            });

            if secondary_button(
                ui,
                p,
                studio,
                tr(lang, "Làm mới ngay", "Refresh Now"),
                Some(Icon::Refresh),
            )
            .accessible_name("Refresh Weather Now")
            .clicked()
            {
                actions.push(ViewAction::RefreshWeatherNow);
            }

            ui.label(
                RichText::new(tr(
                    lang,
                    "Open-Meteo theo yêu cầu · 0 lưu lượng mạng khi tắt",
                    "Opt-in Open-Meteo · 0 network traffic when disabled",
                ))
                .size(11.0)
                .color(p.text_muted),
            );
        }
        DesktopWidgetKind::SystemMonitor => {
            let mut changed = false;
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Biểu đồ đường 60 giây", "60s Sparklines"),
                &mut settings.system_monitor.show_sparklines,
                "Toggle: 60s Sparklines",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện GPU VRAM & FPS", "Show GPU VRAM & FPS"),
                &mut settings.system_monitor.show_gpu_vram,
                "Toggle: Show GPU VRAM and FPS",
            );
            if changed {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }
        }
        DesktopWidgetKind::AudioVisualizer => {
            // Bar Count (16 / 24 / 32) — visualizer template/mode lives in Section 1 Layout Template
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Số thanh sóng", "Bar Count"))
                        .size(12.5)
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for count in [32u8, 24, 16] {
                        let sel = settings.audio_visualizer.bar_count == count;
                        if filter_chip(ui, p, studio, &count.to_string(), None, sel)
                            .accessible_name(format!("Audio Bar Count: {count}"))
                            .clicked()
                            && !sel
                        {
                            settings.audio_visualizer.bar_count = count;
                            actions.push(ViewAction::UpdateDesktopWidgets {
                                config: settings.clone().clamped(),
                                toast: None,
                                throttled: false,
                                release_commit: true,
                            });
                        }
                    }
                });
            });

            // Sensitivity slider (0.5x - 2.5x, throttled)
            let mut sens = settings.audio_visualizer.sensitivity;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr(lang, "Độ nhạy", "Sensitivity"))
                        .size(12.5)
                        .color(p.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{sens:.2}x"))
                            .monospace()
                            .size(12.5)
                            .color(p.accent_text),
                    );
                });
            });
            let sens_resp = ui
                .add(egui::Slider::new(&mut sens, 0.5..=2.5).show_value(false))
                .accessible_name("Audio Visualizer Sensitivity");
            if sens_resp.changed() || sens_resp.drag_stopped() {
                settings.audio_visualizer.sensitivity = sens;
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: true,
                    release_commit: sens_resp.drag_stopped(),
                });
            }

            if inspector_toggle_row(
                ui,
                p,
                tr(
                    lang,
                    "Đồng bộ 16 băng âm thanh vào WGSL Shader",
                    "Sync 16-Band Audio to WGSL Shaders",
                ),
                &mut settings.audio_visualizer.feed_wgsl_shaders,
                "Toggle: Sync 16-Band Audio to WGSL Shaders",
            ) {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }
        }
        DesktopWidgetKind::NetworkBattery => {
            let mut changed = false;
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện tổng lưu lượng phiên", "Show Session Totals"),
                &mut settings.network_battery.show_session_totals,
                "Toggle: Show Session Totals",
            );
            changed |= inspector_toggle_row(
                ui,
                p,
                tr(lang, "Hiện biểu đồ lưu lượng", "Show Traffic Graph"),
                &mut settings.network_battery.show_graph,
                "Toggle: Show Traffic Graph",
            );
            if changed {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }
        }
        DesktopWidgetKind::CountdownTimer => {
            // Mode chips (Countdown / Pomodoro / Stopwatch)
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for mode in TimerMode::ALL {
                    let sel = settings.timer.mode == mode;
                    if filter_chip(ui, p, studio, mode.display_label(), None, sel)
                        .accessible_name(format!("Timer Mode: {}", mode.display_label()))
                        .clicked()
                        && !sel
                    {
                        settings.timer.mode = mode;
                        actions.push(ViewAction::UpdateDesktopWidgets {
                            config: settings.clone().clamped(),
                            toast: None,
                            throttled: false,
                            release_commit: true,
                        });
                        actions.push(ViewAction::TimerControl(DesktopTimerAction::SetMode(mode)));
                    }
                }
            });

            // Quick presets (5m, 10m, 15m, 25m, 45m)
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for mins in [5u32, 10, 15, 25, 45] {
                    let secs = mins * 60;
                    let sel = settings.timer.countdown_secs == secs;
                    if filter_chip(ui, p, studio, &format!("{mins}m"), None, sel)
                        .accessible_name(format!("Timer Preset: {mins} minutes"))
                        .clicked()
                    {
                        settings.timer.countdown_secs = secs;
                        actions.push(ViewAction::UpdateDesktopWidgets {
                            config: settings.clone().clamped(),
                            toast: None,
                            throttled: false,
                            release_commit: true,
                        });
                        actions.push(ViewAction::TimerControl(
                            DesktopTimerAction::SetCountdownSecs(secs),
                        ));
                    }
                }
            });

            // Pomodoro Work / Break steppers
            if settings.timer.mode == TimerMode::Pomodoro {
                let mut pom_changed = false;
                pom_changed |= stepper_row(
                    ui,
                    p,
                    studio,
                    tr(lang, "Thời gian làm việc", "Work Duration"),
                    &mut settings.timer.pomodoro_work_mins,
                    5,
                    5,
                    120,
                    "Pomodoro Work",
                );
                pom_changed |= stepper_row(
                    ui,
                    p,
                    studio,
                    tr(lang, "Thời gian nghỉ", "Break Duration"),
                    &mut settings.timer.pomodoro_break_mins,
                    1,
                    1,
                    30,
                    "Pomodoro Break",
                );
                if pom_changed {
                    actions.push(ViewAction::UpdateDesktopWidgets {
                        config: settings.clone().clamped(),
                        toast: None,
                        throttled: false,
                        release_commit: true,
                    });
                }
            }

            if inspector_toggle_row(
                ui,
                p,
                tr(lang, "Âm báo khi hết giờ", "Sound Alert"),
                &mut settings.timer.sound_alert,
                "Toggle: Timer Sound Alert",
            ) {
                actions.push(ViewAction::UpdateDesktopWidgets {
                    config: settings.clone().clamped(),
                    toast: None,
                    throttled: false,
                    release_commit: true,
                });
            }

            // Live Start / Pause + Reset buttons
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let running = telemetry.desktop_widgets_status.timer_running;
                let btn_lbl = if running { "Pause" } else { "Start" };
                let btn_ic = if running { Icon::Pause } else { Icon::Play };
                if primary_button(ui, p, studio, btn_lbl, Some(btn_ic))
                    .accessible_name(if running {
                        "Timer Control: Pause"
                    } else {
                        "Timer Control: Start"
                    })
                    .clicked()
                {
                    actions.push(ViewAction::TimerControl(DesktopTimerAction::Toggle));
                }
                if secondary_button(ui, p, studio, "Reset", Some(Icon::Reset))
                    .accessible_name("Timer Control: Reset")
                    .clicked()
                {
                    actions.push(ViewAction::TimerControl(DesktopTimerAction::Reset));
                }
            });
        }
    }
}

/// Studio header button for one of the 7 Curated Designer Desk Presets with an accent cue dot.
fn designer_preset_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    preset: DeskPreset,
) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(preset.label().to_string(), font, p.text);
    let cue = preset.cue_palette();
    let dot_space = if cue.is_some() { 14.0 } else { 0.0 };
    let desired = vec2(galley.size().x + dot_space + 20.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Widget Preset: {}", preset.label()),
        )
    });

    if ui.is_rect_visible(rect) {
        let (fill, stroke) = if resp.is_pointer_button_down_on() {
            (p.surface_section, Stroke::new(studio.hairline(), p.accent))
        } else if resp.hovered() {
            (p.surface_hover, Stroke::new(studio.hairline(), p.accent_sky))
        } else {
            (p.surface_elevated, Stroke::new(studio.hairline(), p.border_strong))
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_sm(), fill);
        painter.rect_stroke(rect, studio.radius_sm(), stroke, StrokeKind::Inside);

        let mut text_x = rect.left() + 9.0;
        if let Some(pal) = cue {
            let dot_c = pos2(rect.left() + 13.0, rect.center().y);
            painter.circle_filled(dot_c, 4.4, pal.primary);
            painter.circle_filled(pos2(dot_c.x + 1.0, dot_c.y - 1.0), 2.1, pal.secondary);
            painter.circle_stroke(dot_c, 4.7, Stroke::new(0.75, with_alpha(pal.glow, 180)));
            text_x += 14.0;
        }
        painter.galley(
            pos2(text_x, rect.center().y - galley.size().y * 0.5),
            galley,
            p.text,
        );
    }

    resp
}

/// Crisp circular dual-tone color swatch painted with `egui::Painter` for the 6 Accent Palettes.
fn accent_swatch_button(
    ui: &mut Ui,
    p: &ThemePalette,
    theme: WidgetAccentTheme,
    selected: bool,
) -> egui::Response {
    let pal = accent_preview_palette(theme);
    let size = 30.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Accent Palette: {}", theme.display_label()),
        )
    });

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let c = rect.center();
        let outer_r = 11.0;

        if selected {
            // Subtle outer glow halo + crisp bright selection ring
            painter.circle_stroke(c, outer_r + 3.2, Stroke::new(2.2, with_alpha(pal.glow, 110)));
            painter.circle_stroke(c, outer_r + 1.8, Stroke::new(1.5, p.text));
        } else if resp.hovered() {
            painter.circle_stroke(c, outer_r + 2.0, Stroke::new(1.25, p.accent_sky));
        } else {
            painter.circle_stroke(c, outer_r + 1.0, Stroke::new(0.75, p.border_strong));
        }

        // Base primary circle + upper-right vibrant secondary sheen circle for dual-tone look
        painter.circle_filled(c, outer_r, pal.primary);
        let segs = 14;
        let mut half_pts = Vec::with_capacity(segs + 1);
        for i in 0..=segs {
            let a = -std::f32::consts::FRAC_PI_4 * 3.0
                + (i as f32 / segs as f32) * std::f32::consts::PI;
            half_pts.push(c + vec2(a.cos(), a.sin()) * (outer_r - 0.6));
        }
        painter.add(Shape::convex_polygon(half_pts, pal.secondary, Stroke::NONE));

        // Subtle inner rim for glass polish
        painter.circle_stroke(c, outer_r - 0.5, Stroke::new(0.75, with_alpha(pal.glow, 170)));
    }

    resp
}

#[allow(clippy::too_many_arguments)]
fn selectable_style_card(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    style: DesktopWidgetStyle,
    accent_theme: WidgetAccentTheme,
    selected: bool,
) -> egui::Response {
    let w = ui.available_width().max(116.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Card Style: {}", style.display_label()),
        )
    });
    if ui.is_rect_visible(rect) {
        let accent = accent_preview_palette(accent_theme);
        let (fill, stroke, title_col) = if selected {
            (
                p.accent_subtle,
                Stroke::new(1.5, p.accent),
                p.on_accent_subtle,
            )
        } else if resp.hovered() {
            (p.surface_hover, Stroke::new(studio.hairline(), p.accent_sky), p.text)
        } else {
            (
                p.surface_elevated,
                Stroke::new(studio.hairline(), p.border),
                p.text,
            )
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_sm(), fill);
        painter.rect_stroke(rect, studio.radius_sm(), stroke, StrokeKind::Inside);

        // Miniature visual style badge on top-right
        let glyph = Rect::from_min_size(pos2(rect.right() - 24.0, rect.top() + 8.0), vec2(16.0, 11.0));
        match style {
            DesktopWidgetStyle::ObsidianGlass => {
                painter.rect_filled(glyph, CornerRadius::same(2), p.surface_sunken);
                painter.rect_stroke(
                    glyph,
                    CornerRadius::same(2),
                    Stroke::new(0.9, accent.primary),
                    StrokeKind::Inside,
                );
            }
            DesktopWidgetStyle::MinimalFloating => {
                painter.line_segment(
                    [pos2(glyph.left() + 2.0, glyph.bottom() - 2.0), pos2(glyph.right() - 2.0, glyph.bottom() - 2.0)],
                    Stroke::new(1.4, accent.secondary),
                );
            }
            DesktopWidgetStyle::LiquidAurora => {
                paint_gradient_rounded_rect(painter, glyph, 3.0, accent.primary, accent.secondary);
            }
            DesktopWidgetStyle::CyberHud => {
                painter.rect_filled(glyph, CornerRadius::same(1), p.surface_sunken);
                let l = glyph.left();
                let r = glyph.right();
                let t = glyph.top();
                let b = glyph.bottom();
                let s = Stroke::new(1.1, accent.secondary);
                painter.line_segment([pos2(l, t + 4.0), pos2(l, t)], s);
                painter.line_segment([pos2(l, t), pos2(l + 4.0, t)], s);
                painter.line_segment([pos2(r - 4.0, b), pos2(r, b)], s);
                painter.line_segment([pos2(r, b - 4.0), pos2(r, b)], s);
            }
            DesktopWidgetStyle::NeonOutline => {
                painter.rect_stroke(
                    glyph,
                    CornerRadius::same(3),
                    Stroke::new(1.4, accent.secondary),
                    StrokeKind::Inside,
                );
            }
        }

        painter.text(
            pos2(rect.left() + 9.0, rect.top() + 15.0),
            Align2::LEFT_CENTER,
            style.display_label(),
            FontId::proportional(12.0),
            title_col,
        );
        painter.text(
            pos2(rect.left() + 9.0, rect.top() + 31.0),
            Align2::LEFT_CENTER,
            style_description_i18n(style, lang),
            FontId::proportional(10.0),
            p.text_muted,
        );
    }
    resp
}

fn inspector_toggle_row(
    ui: &mut Ui,
    p: &ThemePalette,
    label: &str,
    value: &mut bool,
    accessible_label: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.5).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, p, value, accessible_label).changed() {
                changed = true;
            }
        });
    });
    changed
}

#[allow(clippy::too_many_arguments)]
fn stepper_row(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    value: &mut u16,
    step: u16,
    min: u16,
    max: u16,
    a11y_prefix: &str,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.5).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if filter_chip(ui, p, studio, "+", None, false)
                .accessible_name(format!("{a11y_prefix}: Increase"))
                .clicked()
            {
                let next = value.saturating_add(step).min(max);
                if next != *value {
                    *value = next;
                    changed = true;
                }
            }
            ui.label(
                RichText::new(format!("{value}m"))
                    .monospace()
                    .size(12.5)
                    .color(p.accent_text),
            );
            if filter_chip(ui, p, studio, "-", None, false)
                .accessible_name(format!("{a11y_prefix}: Decrease"))
                .clicked()
            {
                let next = value.saturating_sub(step).max(min);
                if next != *value {
                    *value = next;
                    changed = true;
                }
            }
        });
    });
    changed
}

fn format_city_match_label(city: &WeatherCityMatch) -> String {
    let mut parts = vec![city.name.clone()];
    if let Some(ref admin) = city.admin1
        && !admin.trim().is_empty()
        && !admin.eq_ignore_ascii_case(&city.name)
    {
        parts.push(admin.clone());
    }
    if let Some(ref country) = city.country
        && !country.trim().is_empty()
    {
        parts.push(country.clone());
    }
    parts.join(", ")
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_ui_state_defaults_to_clock_calendar_and_empty_search() {
        let state = WidgetsUiState::default();
        assert_eq!(state.selected_kind, DesktopWidgetKind::ClockCalendar);
        assert!(state.weather_search_query.is_empty());
        assert!(state.weather_search_results.is_empty());
        assert!(!state.weather_searching);
        assert!(state.weather_search_error.is_none());
        assert!(state.clock_quote_draft.is_empty());
        assert!(state.clock_quote_synced_from.is_empty());
    }

    #[test]
    fn desk_presets_configure_all_7_designer_presets_and_turn_all_off() {
        let mut cfg = DesktopWidgetsSettings::default();
        assert_eq!(DeskPreset::DESIGNER.len(), 7);
        for preset in DeskPreset::DESIGNER {
            assert!(preset.cue_palette().is_some(), "missing cue dot for {preset:?}");
        }
        assert!(DeskPreset::AllOff.cue_palette().is_none());

        // 1. Aura Classic
        let msg = apply_desk_preset(&mut cfg, DeskPreset::AuraClassic);
        assert!(msg.contains("Aura Classic"));
        assert!(cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::SystemMonitor).unwrap().enabled);
        assert!(!cfg.instance(DesktopWidgetKind::Weather).unwrap().enabled);
        assert_eq!(cfg.clock.template, ClockTemplate::ModernCard);
        assert_eq!(cfg.music.template, MusicTemplate::GlassCard);
        assert_eq!(cfg.system_monitor.template, SystemMonitorTemplate::SparklineDeck);
        assert_eq!(
            cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().style,
            DesktopWidgetStyle::ObsidianGlass
        );
        assert_eq!(
            cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().accent_theme,
            WidgetAccentTheme::AuraIce
        );

        // 2. Liquid Glass
        let msg = apply_desk_preset(&mut cfg, DeskPreset::LiquidGlass);
        assert!(msg.contains("Liquid Glass"));
        assert_eq!(cfg.clock.template, ClockTemplate::TypographicHero);
        assert_eq!(cfg.music.template, MusicTemplate::VinylSpin);
        assert_eq!(cfg.weather.template, WeatherTemplate::MinimalBadge);
        let lg_music = cfg.instance(DesktopWidgetKind::Music).unwrap();
        assert!(lg_music.enabled);
        assert_eq!(lg_music.style, DesktopWidgetStyle::LiquidAurora);
        assert_eq!(lg_music.accent_theme, WidgetAccentTheme::MonochromeFrost);
        assert_eq!(lg_music.surface_effect, WidgetSurfaceEffect::BorderShimmer);

        // 3. Cyber Studio
        let msg = apply_desk_preset(&mut cfg, DeskPreset::CyberStudio);
        assert!(msg.contains("Cyber Studio"));
        assert_eq!(cfg.clock.template, ClockTemplate::FlipRetro);
        assert_eq!(cfg.audio_visualizer.mode, AudioVisualizerMode::LiquidOrbit);
        assert_eq!(cfg.system_monitor.template, SystemMonitorTemplate::RadialGauges);
        assert_eq!(cfg.network_battery.template, NetworkBatteryTemplate::DualDeck);
        let cs_audio = cfg.instance(DesktopWidgetKind::AudioVisualizer).unwrap();
        assert!(cs_audio.enabled);
        assert_eq!(cs_audio.style, DesktopWidgetStyle::CyberHud);
        assert_eq!(cs_audio.accent_theme, WidgetAccentTheme::CyberViolet);
        assert_eq!(cs_audio.surface_effect, WidgetSurfaceEffect::AudioReactiveGlow);

        // 4. Zen Minimal
        let msg = apply_desk_preset(&mut cfg, DeskPreset::ZenMinimal);
        assert!(msg.contains("Zen Minimal"));
        assert_eq!(cfg.clock.template, ClockTemplate::AnalogMinimal);
        assert_eq!(cfg.timer.template, TimerTemplate::FocusBanner);
        assert_eq!(cfg.weather.template, WeatherTemplate::MinimalBadge);
        let zm_timer = cfg.instance(DesktopWidgetKind::CountdownTimer).unwrap();
        assert!(zm_timer.enabled);
        assert_eq!(zm_timer.style, DesktopWidgetStyle::MinimalFloating);
        assert_eq!(zm_timer.accent_theme, WidgetAccentTheme::EmeraldPulse);
        assert_eq!(zm_timer.surface_effect, WidgetSurfaceEffect::BreathingGlow);

        // 5. Anime Editorial
        let msg = apply_desk_preset(&mut cfg, DeskPreset::AnimeEditorial);
        assert!(msg.contains("Anime Editorial"));
        assert_eq!(cfg.clock.template, ClockTemplate::EditorialPoster);
        assert_eq!(cfg.music.template, MusicTemplate::SpectrumDeck);
        assert_eq!(cfg.audio_visualizer.mode, AudioVisualizerMode::HorizonSkyline);
        assert!(cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::AudioVisualizer).unwrap().enabled);
        assert!(!cfg.instance(DesktopWidgetKind::SystemMonitor).unwrap().enabled);
        let ae_clock = cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap();
        assert_eq!(ae_clock.style, DesktopWidgetStyle::MinimalFloating);
        assert_eq!(ae_clock.accent_theme, WidgetAccentTheme::AuraIce);
        assert_eq!(ae_clock.surface_effect, WidgetSurfaceEffect::None);

        // 6. Crimson Wuxia
        let msg = apply_desk_preset(&mut cfg, DeskPreset::CrimsonWuxia);
        assert!(msg.contains("Crimson Wuxia"));
        assert_eq!(cfg.clock.template, ClockTemplate::EditorialPoster);
        assert_eq!(cfg.music.template, MusicTemplate::SpectrumDeck);
        assert_eq!(cfg.weather.template, WeatherTemplate::EditorialWeather);
        assert!(cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::Weather).unwrap().enabled);
        assert!(!cfg.instance(DesktopWidgetKind::AudioVisualizer).unwrap().enabled);
        let cw_weather = cfg.instance(DesktopWidgetKind::Weather).unwrap();
        assert_eq!(cw_weather.style, DesktopWidgetStyle::MinimalFloating);
        assert_eq!(cw_weather.accent_theme, WidgetAccentTheme::CrimsonRose);
        assert_eq!(cw_weather.surface_effect, WidgetSurfaceEffect::AudioReactiveGlow);

        // 7. Neon Blade
        let msg = apply_desk_preset(&mut cfg, DeskPreset::NeonBlade);
        assert!(msg.contains("Neon Blade"));
        assert_eq!(cfg.clock.template, ClockTemplate::ScriptOverlap);
        assert_eq!(cfg.music.template, MusicTemplate::EditorialLine);
        assert_eq!(cfg.system_monitor.template, SystemMonitorTemplate::EditorialHud);
        assert!(cfg.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(cfg.instance(DesktopWidgetKind::SystemMonitor).unwrap().enabled);
        assert!(!cfg.instance(DesktopWidgetKind::Weather).unwrap().enabled);
        let nb_sys = cfg.instance(DesktopWidgetKind::SystemMonitor).unwrap();
        assert_eq!(nb_sys.style, DesktopWidgetStyle::MinimalFloating);
        assert_eq!(nb_sys.accent_theme, WidgetAccentTheme::AuraIce);
        assert_eq!(nb_sys.surface_effect, WidgetSurfaceEffect::BreathingGlow);

        // 8. Turn All Off
        let off_msg = apply_desk_preset(&mut cfg, DeskPreset::AllOff);
        assert!(off_msg.contains("Disabled"));
        assert!(cfg.instances.iter().all(|i| !i.enabled));
    }

    #[test]
    fn nominal_widget_size_matches_all_31_templates_including_editorial_v3() {
        let mut cfg = DesktopWidgetsSettings::default();
        let total_templates = ClockTemplate::ALL.len()
            + MusicTemplate::ALL.len()
            + AudioVisualizerMode::ALL.len()
            + WeatherTemplate::ALL.len()
            + SystemMonitorTemplate::ALL.len()
            + NetworkBatteryTemplate::ALL.len()
            + TimerTemplate::ALL.len();
        assert_eq!(total_templates, 31, "expected 31 total templates across 7 widgets");

        // Verify all 10 Editorial v3 templates match daemon Stage 1 `base_size_dip`
        let editorial_clocks = [
            (ClockTemplate::EditorialPoster, (244, 138)),
            (ClockTemplate::ScriptOverlap, (256, 124)),
            (ClockTemplate::WideDayQuote, (336, 98)),
            (ClockTemplate::VerticalEditorial, (132, 252)),
        ];
        for (tpl, expected) in editorial_clocks {
            cfg.clock.template = tpl;
            assert_eq!(nominal_widget_size(DesktopWidgetKind::ClockCalendar, &cfg), expected);
            assert!(!active_template_label(DesktopWidgetKind::ClockCalendar, &cfg).is_empty());
        }

        cfg.music.template = MusicTemplate::SpectrumDeck;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::Music, &cfg), (316, 146));
        cfg.music.template = MusicTemplate::EditorialLine;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::Music, &cfg), (312, 106));

        cfg.audio_visualizer.mode = AudioVisualizerMode::HorizonSkyline;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::AudioVisualizer, &cfg), (348, 104));

        cfg.weather.template = WeatherTemplate::EditorialWeather;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::Weather, &cfg), (248, 116));

        cfg.system_monitor.template = SystemMonitorTemplate::EditorialHud;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::SystemMonitor, &cfg), (228, 148));

        cfg.timer.template = TimerTemplate::EditorialClock;
        assert_eq!(nominal_widget_size(DesktopWidgetKind::CountdownTimer, &cfg), (268, 122));
    }

    #[test]
    fn accent_swatches_styles_and_templates_expose_distinct_metadata() {
        let mut swatch_primaries = std::collections::HashSet::new();
        for theme in WidgetAccentTheme::ALL {
            let pal = accent_preview_palette(theme);
            assert!(
                swatch_primaries.insert(pal.primary.to_array()),
                "duplicate swatch primary color for {:?}",
                theme
            );
            assert_ne!(pal.primary, pal.secondary);
        }
        assert_eq!(swatch_primaries.len(), 6);

        let mut short_tags = std::collections::HashSet::new();
        for style in DesktopWidgetStyle::ALL {
            assert!(short_tags.insert(style_short_label(style)));
            assert!(!style_description(style).is_empty());
        }
        assert_eq!(short_tags.len(), 5);

        let mut cfg = DesktopWidgetsSettings::default();
        for kind in DesktopWidgetKind::ALL {
            assert!(!active_template_label(kind, &cfg).is_empty());
            let (w, h) = nominal_widget_size(kind, &cfg);
            assert!(w >= 180 && h >= 50);
        }

        // Verify template changes update both active_template_label and nominal_widget_size
        cfg.music.template = MusicTemplate::CompactPill;
        assert_eq!(active_template_label(DesktopWidgetKind::Music, &cfg), "Compact Pill");
        assert_eq!(nominal_widget_size(DesktopWidgetKind::Music, &cfg), (284, 54));

        cfg.audio_visualizer.mode = AudioVisualizerMode::LiquidOrbit;
        assert_eq!(
            active_template_label(DesktopWidgetKind::AudioVisualizer, &cfg),
            "Liquid Orbit"
        );
        assert_eq!(nominal_widget_size(DesktopWidgetKind::AudioVisualizer, &cfg), (212, 212));

        // Verify Apply Theme to All unifies all 7 widget instances
        cfg.apply_theme_to_all(
            Some(DesktopWidgetStyle::NeonOutline),
            Some(WidgetAccentTheme::CrimsonRose),
            Some(WidgetSurfaceEffect::BorderShimmer),
        );
        for inst in &cfg.instances {
            assert_eq!(inst.style, DesktopWidgetStyle::NeonOutline);
            assert_eq!(inst.accent_theme, WidgetAccentTheme::CrimsonRose);
            assert_eq!(inst.surface_effect, WidgetSurfaceEffect::BorderShimmer);
        }
    }

    #[test]
    fn corner_snap_computes_clean_monitor_work_area_coordinates() {
        let cfg = DesktopWidgetsSettings::default();
        let mon = MonitorInfo {
            monitor_key: "DISPLAY1".into(),
            layout_key: "0,0,1920,1080".into(),
            friendly_name: "Primary 1080p".into(),
            is_primary: true,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1032,
            dpi_scale: 1.0,
            refresh_hz: 60,
            adapter_luid: None,
        };

        let tl = compute_corner_snap_position(
            DesktopWidgetKind::ClockCalendar,
            &cfg,
            1.0,
            SnapCorner::TopLeft,
            Some(&mon),
        );
        let br = compute_corner_snap_position(
            DesktopWidgetKind::ClockCalendar,
            &cfg,
            1.0,
            SnapCorner::BottomRight,
            Some(&mon),
        );
        assert_eq!(tl, (28, 28));
        assert!(br.0 > 1200 && br.0 < 1920);
        assert!(br.1 > 600 && br.1 < 1080);

        // Compact template should snap further right/down than full card
        let mut compact_cfg = cfg.clone();
        compact_cfg.music.template = MusicTemplate::CompactPill;
        let br_card = compute_corner_snap_position(
            DesktopWidgetKind::Music,
            &cfg,
            1.0,
            SnapCorner::BottomRight,
            Some(&mon),
        );
        let br_pill = compute_corner_snap_position(
            DesktopWidgetKind::Music,
            &compact_cfg,
            1.0,
            SnapCorner::BottomRight,
            Some(&mon),
        );
        assert!(br_pill.1 > br_card.1);
    }

    #[test]
    fn temperature_formatter_handles_celsius_and_fahrenheit() {
        assert_eq!(format_temperature(25.0, TemperatureUnit::Celsius), "25°C");
        assert_eq!(format_temperature(25.0, TemperatureUnit::Fahrenheit), "77°F");
        assert_eq!(format_temperature(0.0, TemperatureUnit::Fahrenheit), "32°F");
    }

    #[test]
    fn widgets_view_accesskit_hygiene_and_zero_idle_repaint_across_all_7_widgets() {
        use std::collections::HashSet;

        let studio = StudioTheme::load_embedded().expect("embedded studio theme");
        let palette = studio.dark;
        let monitors = vec![MonitorInfo {
            monitor_key: "DISPLAY1".into(),
            layout_key: "0,0,1920,1080".into(),
            friendly_name: "Primary 1080p".into(),
            is_primary: true,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1032,
            dpi_scale: 1.0,
            refresh_hz: 60,
            adapter_luid: None,
        }];
        let mut telemetry = DaemonTelemetry::default();
        telemetry.system_metrics.cpu_percent = 24.0;
        telemetry.system_metrics.ram_percent = 56;
        telemetry.desktop_widgets_status.music_title = Some("Night Drive".into());
        telemetry.desktop_widgets_status.weather_temp_c = Some(23.5);

        let presets = DeskPreset::DESIGNER;

        for (kind_idx, kind) in DesktopWidgetKind::ALL.into_iter().enumerate() {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut settings = DesktopWidgetsSettings::default();
            let _ = apply_desk_preset(&mut settings, presets[kind_idx % presets.len()]);
            // Cycle styles, accents & effects so gallery cards exercise all variants
            for (i, inst) in settings.instances.iter_mut().enumerate() {
                inst.style = DesktopWidgetStyle::ALL[i % DesktopWidgetStyle::ALL.len()];
                inst.accent_theme = WidgetAccentTheme::ALL[i % WidgetAccentTheme::ALL.len()];
                inst.surface_effect = WidgetSurfaceEffect::ALL[i % WidgetSurfaceEffect::ALL.len()];
            }

            let mut ui_state = WidgetsUiState {
                selected_kind: kind,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut full_output = None;
            // Run 4 frames so egui's initial layout & ScrollArea sizing passes settle completely
            for frame_idx in 0..4 {
                let raw_input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 1000.0))),
                    time: Some(frame_idx as f64 * 0.5),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw_input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        show_widgets_view(
                            ui,
                            &palette,
                            &studio,
                            UiLanguage::English,
                            &mut ui_state,
                            &mut settings,
                            &monitors,
                            &telemetry,
                            true,
                            &mut actions,
                        );
                    });
                });
                out.textures_delta.clear();
                full_output = Some(out);
            }
            let full_output = full_output.expect("rendered frame");

            // Verify 0 FPS idle repaint once settled (no continuous repaint requested)
            for vp in full_output.viewport_output.values() {
                assert!(
                    vp.repaint_delay >= std::time::Duration::from_secs(1),
                    "show_widgets_view must not schedule continuous idle repaints (got {:?})",
                    vp.repaint_delay
                );
            }

            let update = full_output
                .platform_output
                .accesskit_update
                .expect("accesskit update");

            let mut seen_interactive: HashSet<(egui::accesskit::Role, String)> = HashSet::new();
            let mut found_apply_all = false;
            let mut found_quote_input = false;
            let mut clock_template_buttons = 0usize;
            let mut style_buttons = 0usize;
            let mut accent_buttons = 0usize;
            let mut effect_buttons = 0usize;
            let mut preset_buttons = 0usize;

            for (_id, node) in &update.nodes {
                let role = node.role();
                assert_ne!(
                    role,
                    egui::accesskit::Role::Unknown,
                    "zero Unknown roles allowed in Widgets Studio view for {kind:?}"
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
                    let label = node.label().unwrap_or_default().trim().to_string();
                    assert!(
                        !label.is_empty(),
                        "unnamed interactive control ({role:?}) in Widgets Studio for {kind:?}"
                    );
                    if role == egui::accesskit::Role::TextInput && label == "Clock Display Quote" {
                        found_quote_input = true;
                    }
                    if role == egui::accesskit::Role::Button {
                        if label == "Apply Theme to All 7 Widgets" {
                            found_apply_all = true;
                        } else if label.starts_with("Template: Clock — ") {
                            clock_template_buttons += 1;
                        } else if label.starts_with("Card Style: ") {
                            style_buttons += 1;
                        } else if label.starts_with("Accent Palette: ") {
                            accent_buttons += 1;
                        } else if label.starts_with("Surface Effect: ") {
                            effect_buttons += 1;
                        } else if label.starts_with("Widget Preset: ") {
                            preset_buttons += 1;
                        }
                    }
                    assert!(
                        seen_interactive.insert((role, label.clone())),
                        "duplicate interactive control ({role:?}, {label:?}) for {kind:?}"
                    );
                }
            }

            assert!(found_apply_all, "missing Apply Theme to All 7 Widgets button");
            assert_eq!(style_buttons, 5, "expected 5 unique Card Style buttons");
            assert_eq!(accent_buttons, 6, "expected 6 unique Accent Palette swatch buttons");
            assert_eq!(effect_buttons, 4, "expected 4 unique Surface Effect buttons");
            assert_eq!(
                preset_buttons, 8,
                "expected 8 unique Widget Preset buttons (7 designer + All Off)"
            );
            if kind == DesktopWidgetKind::ClockCalendar {
                assert!(found_quote_input, "missing Clock Display Quote text input");
                assert_eq!(clock_template_buttons, 8, "expected all 8 ClockTemplate buttons");
            }
        }
    }

    #[test]
    fn editorial_v3_templates_render_across_narrow_and_wide_viewports_with_zero_idle_repaint() {
        let studio = StudioTheme::load_embedded().expect("embedded studio theme");
        let palette = studio.dark;
        let telemetry = DaemonTelemetry::default();
        let monitors = Vec::new();

        // Exercise all 4 editorial clock templates + all 6 other editorial templates at 960px and 1440px
        let scenarios: [(ClockTemplate, MusicTemplate, f32); 4] = [
            (ClockTemplate::EditorialPoster, MusicTemplate::SpectrumDeck, 960.0),
            (ClockTemplate::ScriptOverlap, MusicTemplate::EditorialLine, 1280.0),
            (ClockTemplate::WideDayQuote, MusicTemplate::SpectrumDeck, 1440.0),
            (ClockTemplate::VerticalEditorial, MusicTemplate::EditorialLine, 1024.0),
        ];

        for (clock_tpl, music_tpl, width) in scenarios {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut settings = DesktopWidgetsSettings::default();
            let _ = apply_desk_preset(&mut settings, DeskPreset::AnimeEditorial);
            settings.clock.template = clock_tpl;
            settings.clock.custom_quote = "Stay calm, build with craft.".into();
            settings.music.template = music_tpl;
            settings.audio_visualizer.mode = AudioVisualizerMode::HorizonSkyline;
            settings.weather.template = WeatherTemplate::EditorialWeather;
            settings.system_monitor.template = SystemMonitorTemplate::EditorialHud;
            settings.timer.template = TimerTemplate::EditorialClock;

            let mut ui_state = WidgetsUiState {
                selected_kind: DesktopWidgetKind::ClockCalendar,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut full_output = None;
            for frame_idx in 0..4 {
                let raw_input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 900.0))),
                    time: Some(frame_idx as f64 * 0.5),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw_input, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        show_widgets_view(
                            ui,
                            &palette,
                            &studio,
                            UiLanguage::English,
                            &mut ui_state,
                            &mut settings,
                            &monitors,
                            &telemetry,
                            true,
                            &mut actions,
                        );
                    });
                });
                out.textures_delta.clear();
                full_output = Some(out);
            }
            let full_output = full_output.expect("rendered editorial frame");
            for vp in full_output.viewport_output.values() {
                assert!(
                    vp.repaint_delay >= std::time::Duration::from_secs(1),
                    "editorial template {clock_tpl:?} / {music_tpl:?} must keep 0 FPS idle repaint"
                );
            }
            assert_eq!(ui_state.clock_quote_draft, "Stay calm, build with craft.");
        }
    }

    #[test]
    fn widget_packages_card_and_install_modal_pass_accesskit_and_zero_idle_in_vi_and_en() {
        let studio = StudioTheme::load_embedded().expect("embedded studio theme");
        let palette = studio.dark;
        let telemetry = DaemonTelemetry::default();
        let monitors = Vec::new();

        let builtin_pkg = WidgetPackageSummary {
            id: "sora-builtin-clock".into(),
            name_vi: "Đồng hồ Tích hợp".into(),
            name_en: "Built-in Clock".into(),
            description_vi: "Gói tích hợp".into(),
            description_en: "Built-in package".into(),
            category: rwe_core::WidgetCategory::Clock,
            author: "Sora Aura".into(),
            version: "1.0.0".into(),
            default_width: 260,
            default_height: 110,
            legacy_kind: None,
            legacy_template: None,
            permissions: vec![],
            blake3_hex: "b".repeat(64),
            signed: true,
            is_builtin: true,
            has_preview: false,
            source_dir: None,
            warnings: vec![],
        };
        let custom_pkg = WidgetPackageSummary {
            id: "community-sys-hud".into(),
            name_vi: "HUD Hệ thống".into(),
            name_en: "System HUD".into(),
            description_vi: "Theo dõi CPU/RAM".into(),
            description_en: "CPU/RAM monitor".into(),
            category: rwe_core::WidgetCategory::System,
            author: "Community".into(),
            version: "0.2.0".into(),
            default_width: 280,
            default_height: 140,
            legacy_kind: None,
            legacy_template: None,
            permissions: vec![
                WidgetPermission::SystemStats,
                WidgetPermission::Network,
            ],
            blake3_hex: "c".repeat(64),
            signed: false,
            is_builtin: false,
            has_preview: false,
            source_dir: None,
            warnings: vec!["unsigned".into()],
        };

        for lang in UiLanguage::ALL {
            let t = UiText::for_lang(lang);
            let ctx = egui::Context::default();
            ctx.enable_accesskit();

            let mut settings = DesktopWidgetsSettings::default();
            let mut ui_state = WidgetsUiState {
                installed_packages: vec![builtin_pkg.clone(), custom_pkg.clone()],
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut last = None;
            for i in 0..4 {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 1000.0))),
                    time: Some(i as f64 * 0.5),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        show_widgets_view(
                            ui,
                            &palette,
                            &studio,
                            lang,
                            &mut ui_state,
                            &mut settings,
                            &monitors,
                            &telemetry,
                            true,
                            &mut actions,
                        );
                    });
                });
                out.textures_delta.clear();
                last = Some(out);
            }
            let out = last.unwrap();
            for vp in out.viewport_output.values() {
                assert!(vp.repaint_delay >= std::time::Duration::from_secs(1));
            }
            let update = out.platform_output.accesskit_update.as_ref().unwrap();
            let mut seen = std::collections::HashSet::new();
            let mut found_import = false;
            let mut found_uninstall = false;
            for (_id, node) in &update.nodes {
                let role = node.role();
                assert_ne!(role, egui::accesskit::Role::Unknown);
                if matches!(
                    role,
                    egui::accesskit::Role::Button
                        | egui::accesskit::Role::CheckBox
                        | egui::accesskit::Role::Slider
                        | egui::accesskit::Role::ComboBox
                        | egui::accesskit::Role::TextInput
                ) {
                    let lbl = node.label().unwrap_or_default().trim().to_string();
                    assert!(!lbl.is_empty());
                    if lbl == t.dw_pkg_import_btn {
                        found_import = true;
                    }
                    if lbl == format!("{}: community-sys-hud", t.dw_pkg_uninstall_btn) {
                        found_uninstall = true;
                    }
                    assert!(
                        seen.insert((role, lbl.clone())),
                        "duplicate interactive control ({role:?}, {lbl:?}) in {lang:?}"
                    );
                }
            }
            assert!(found_import, "missing Import .soraw button in {lang:?}");
            assert!(found_uninstall, "missing Uninstall button for custom package in {lang:?}");

            // Render both valid-unsigned and invalid modal states and assert zero idle repaint & AccessKit hygiene
            for modal_state in [
                WidgetPackageModalState {
                    open: true,
                    source_path: Some(PathBuf::from("C:/Downloads/community-sys-hud.soraw")),
                    validated: Some(custom_pkg.clone()),
                    license: "MIT".into(),
                    validation_error: None,
                    force_overwrite: false,
                    confirm_install: false,
                },
                WidgetPackageModalState {
                    open: true,
                    source_path: Some(PathBuf::from("C:/Downloads/bad.soraw")),
                    validated: None,
                    license: String::new(),
                    validation_error: Some("missing required package file(s): layout.json".into()),
                    force_overwrite: false,
                    confirm_install: false,
                },
            ] {
                let mctx = egui::Context::default();
                mctx.enable_accesskit();
                let mut st = modal_state;
                let mut mlast = None;
                for i in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = mctx.run_ui(raw, |ui| {
                        let ctx = ui.ctx().clone();
                        egui::CentralPanel::default().show(ui, |_ui| {});
                        show_widget_package_install_modal(&ctx, &palette, &studio, lang, &mut st);
                    });
                    out.textures_delta.clear();
                    mlast = Some(out);
                }
                let mout = mlast.unwrap();
                for vp in mout.viewport_output.values() {
                    assert!(vp.repaint_delay >= std::time::Duration::from_secs(1));
                }
                let mupdate = mout.platform_output.accesskit_update.as_ref().unwrap();
                let mut mseen = std::collections::HashSet::new();
                for (_id, node) in &mupdate.nodes {
                    let role = node.role();
                    assert_ne!(role, egui::accesskit::Role::Unknown);
                    if matches!(
                        role,
                        egui::accesskit::Role::Button
                            | egui::accesskit::Role::CheckBox
                            | egui::accesskit::Role::Slider
                            | egui::accesskit::Role::ComboBox
                            | egui::accesskit::Role::TextInput
                    ) {
                        let lbl = node.label().unwrap_or_default().trim().to_string();
                        assert!(!lbl.is_empty());
                        assert!(
                            mseen.insert((role, lbl.clone())),
                            "duplicate modal interactive control ({role:?}, {lbl:?}) in {lang:?}"
                        );
                    }
                }
            }
        }
    }
}
