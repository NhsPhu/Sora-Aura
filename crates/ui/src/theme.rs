//! Sora Aura theme & design tokens deserialized directly from `assets/themes/tokens.json`.
//! Zero hardcoded hex literals inside UI components; zero backdrop blur; zero card drop shadows.

use std::collections::BTreeMap;
use std::path::Path;

use egui::epaint::Shadow;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use rwe_core::{ThemeMode, WallpaperKind};
use serde::Deserialize;

/// Source-of-truth design token JSON embedded at compile time.
pub const TOKENS_JSON: &str = include_str!("../../../assets/themes/tokens.json");

#[derive(Debug, Clone, Deserialize)]
pub struct DesignTokens {
    pub color: RawColorSection,
    #[serde(rename = "type")]
    pub type_scale: BTreeMap<String, TypeToken>,
    pub space: Vec<f32>,
    pub radius: RadiusTokens,
    #[serde(rename = "borderWidth")]
    pub border_width: BorderWidthTokens,
    pub layout: LayoutTokens,
    pub shadow: ShadowTokens,
    pub motion: MotionTokens,
    #[serde(rename = "gpuBudget")]
    pub gpu_budget: GpuBudgetTokens,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TypeToken {
    pub size: f32,
    #[allow(dead_code)]
    pub line: f32,
    #[allow(dead_code)]
    pub weight: u16,
    #[serde(default)]
    #[allow(dead_code)]
    pub tabular: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RadiusTokens {
    pub none: u8,
    pub xs: u8,
    pub sm: u8,
    pub md: u8,
    pub lg: u8,
    pub pill: u16,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct BorderWidthTokens {
    pub hairline: f32,
    pub focus: f32,
    #[serde(rename = "activeBar")]
    pub active_bar: f32,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Dimensions {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Breakpoints {
    #[serde(rename = "compactRailBelow")]
    pub compact_rail_below: f32,
    #[serde(rename = "drawerInspectorBelow")]
    pub drawer_inspector_below: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LayoutTokens {
    #[serde(rename = "windowDefault")]
    pub window_default: Dimensions,
    #[serde(rename = "windowMin")]
    pub window_min: Dimensions,
    pub breakpoints: Breakpoints,
    #[serde(rename = "toolbarHeight")]
    pub toolbar_height: f32,
    #[serde(rename = "monitorBarExpandedHeight")]
    pub monitor_bar_expanded_height: f32,
    #[serde(rename = "monitorBarCollapsedHeight")]
    pub monitor_bar_collapsed_height: f32,
    #[serde(rename = "sidebarExpandedWidth")]
    pub sidebar_expanded_width: f32,
    #[serde(rename = "sidebarCollapsedWidth")]
    pub sidebar_collapsed_width: f32,
    #[serde(rename = "inspectorWidth")]
    pub inspector_width: f32,
    #[serde(rename = "inspectorCompactWidth")]
    pub inspector_compact_width: f32,
    #[serde(rename = "playlistBarHeight")]
    pub playlist_bar_height: f32,
    #[serde(rename = "telemetryStripHeight")]
    pub telemetry_strip_height: f32,
    #[serde(rename = "cardMinWidth")]
    pub card_min_width: f32,
    #[serde(rename = "cardMaxWidth")]
    pub card_max_width: f32,
    #[serde(rename = "gridGutter")]
    pub grid_gutter: f32,
    #[serde(rename = "stagePadding")]
    pub stage_padding: f32,
    #[serde(rename = "controlMinHeight")]
    pub control_min_height: f32,
    #[serde(rename = "iconButtonMinSize")]
    pub icon_button_min_size: f32,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct RustShadowSpec {
    #[serde(rename = "offsetY")]
    pub offset_y: i8,
    pub blur: u8,
    pub spread: u8,
    pub rgba: [u8; 4],
}

impl RustShadowSpec {
    pub fn to_egui_shadow(self) -> Shadow {
        Shadow {
            offset: [0, self.offset_y],
            blur: self.blur,
            spread: self.spread,
            color: Color32::from_rgba_unmultiplied(
                self.rgba[0],
                self.rgba[1],
                self.rgba[2],
                self.rgba[3],
            ),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShadowTokens {
    pub card: String,
    #[serde(rename = "popRust")]
    pub pop_rust: RustShadowSpec,
    #[serde(rename = "modalRust")]
    pub modal_rust: RustShadowSpec,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MotionTokens {
    #[serde(rename = "telemetryPollMs")]
    pub telemetry_poll_ms: u64,
    #[serde(rename = "hoverPreviewDelayMs")]
    #[allow(dead_code)]
    pub hover_preview_delay_ms: u64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct GpuBudgetTokens {
    #[serde(rename = "allowBackdropBlur")]
    pub allow_backdrop_blur: bool,
    #[serde(rename = "allowCardDropShadows")]
    pub allow_card_drop_shadows: bool,
    #[serde(rename = "idleRepaintFps")]
    pub idle_repaint_fps: u32,
    #[serde(rename = "thumbnailDecodePx")]
    pub thumbnail_decode_px: [u32; 2],
    #[serde(rename = "thumbnailHidpiPx")]
    pub thumbnail_hidpi_px: [u32; 2],
    #[serde(rename = "maxGpuThumbnailSlots")]
    pub max_gpu_thumbnail_slots: usize,
    #[serde(rename = "maxDiskCacheMb")]
    pub max_disk_cache_mb: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawColorPalette {
    pub bg: String,
    #[serde(rename = "surface-section")]
    pub surface_section: String,
    pub surface: String,
    #[serde(rename = "surface-elevated")]
    pub surface_elevated: String,
    #[serde(rename = "surface-sunken")]
    pub surface_sunken: String,
    #[serde(rename = "surface-hover")]
    pub surface_hover: String,
    pub border: String,
    #[serde(rename = "border-card")]
    pub border_card: String,
    #[serde(rename = "border-strong")]
    pub border_strong: String,
    #[serde(rename = "border-input")]
    pub border_input: String,
    pub text: String,
    #[serde(rename = "text-secondary")]
    pub text_secondary: String,
    #[serde(rename = "text-muted")]
    pub text_muted: String,
    pub accent: String,
    #[serde(rename = "accent-hover")]
    pub accent_hover: String,
    #[serde(rename = "accent-pressed")]
    pub accent_pressed: String,
    #[serde(rename = "on-accent")]
    pub on_accent: String,
    #[serde(rename = "accent-text")]
    pub accent_text: String,
    #[serde(rename = "accent-eyebrow")]
    pub accent_eyebrow: String,
    #[serde(rename = "accent-sky")]
    pub accent_sky: String,
    #[serde(rename = "accent-cyan")]
    pub accent_cyan: String,
    #[serde(rename = "accent-royal")]
    pub accent_royal: String,
    #[serde(rename = "accent-subtle")]
    pub accent_subtle: String,
    #[serde(rename = "on-accent-subtle")]
    pub on_accent_subtle: String,
    #[serde(rename = "focus-ring")]
    pub focus_ring: String,
    #[serde(rename = "toast-bg")]
    pub toast_bg: String,
    #[serde(rename = "toast-fg")]
    pub toast_fg: String,
    #[serde(rename = "toast-border")]
    pub toast_border: String,
    pub success: String,
    #[serde(rename = "success-subtle")]
    pub success_subtle: String,
    #[serde(rename = "on-success-subtle")]
    pub on_success_subtle: String,
    pub warning: String,
    #[serde(rename = "warning-subtle")]
    pub warning_subtle: String,
    #[serde(rename = "on-warning-subtle")]
    pub on_warning_subtle: String,
    pub danger: String,
    #[serde(rename = "danger-fill")]
    pub danger_fill: String,
    #[serde(rename = "on-danger-fill")]
    pub on_danger_fill: String,
    #[serde(rename = "danger-subtle")]
    pub danger_subtle: String,
    #[serde(rename = "on-danger-subtle")]
    pub on_danger_subtle: String,
    pub info: String,
    #[serde(rename = "info-subtle")]
    pub info_subtle: String,
    #[serde(rename = "on-info-subtle")]
    pub on_info_subtle: String,
    #[serde(rename = "badge-video-bg")]
    pub badge_video_bg: String,
    #[serde(rename = "badge-video-fg")]
    pub badge_video_fg: String,
    #[serde(rename = "badge-shader-bg")]
    pub badge_shader_bg: String,
    #[serde(rename = "badge-shader-fg")]
    pub badge_shader_fg: String,
    #[serde(rename = "badge-animated-bg")]
    pub badge_animated_bg: String,
    #[serde(rename = "badge-animated-fg")]
    pub badge_animated_fg: String,
    #[serde(rename = "badge-image-bg")]
    pub badge_image_bg: String,
    #[serde(rename = "badge-image-fg")]
    pub badge_image_fg: String,
    #[serde(rename = "overlay-bg")]
    pub overlay_bg: String,
    #[serde(rename = "overlay-fg")]
    pub overlay_fg: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawColorSection {
    #[serde(flatten)]
    pub dark: RawColorPalette,
    pub light: RawColorPalette,
}

/// Resolved concrete Sora Aura color palette (Dark Blue & Black or Light).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg: Color32,
    pub surface_section: Color32,
    pub surface: Color32,
    pub surface_elevated: Color32,
    pub surface_sunken: Color32,
    pub surface_hover: Color32,
    pub border: Color32,
    pub border_card: Color32,
    pub border_strong: Color32,
    pub border_input: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    pub on_accent: Color32,
    pub accent_text: Color32,
    pub accent_eyebrow: Color32,
    pub accent_sky: Color32,
    pub accent_cyan: Color32,
    pub accent_royal: Color32,
    pub accent_subtle: Color32,
    pub on_accent_subtle: Color32,
    pub focus_ring: Color32,
    pub toast_bg: Color32,
    pub toast_fg: Color32,
    pub toast_border: Color32,
    pub success: Color32,
    pub success_subtle: Color32,
    pub on_success_subtle: Color32,
    pub warning: Color32,
    pub warning_subtle: Color32,
    pub on_warning_subtle: Color32,
    pub danger: Color32,
    pub danger_fill: Color32,
    pub on_danger_fill: Color32,
    pub danger_subtle: Color32,
    pub on_danger_subtle: Color32,
    pub info: Color32,
    pub info_subtle: Color32,
    pub on_info_subtle: Color32,
    pub badge_video_bg: Color32,
    pub badge_video_fg: Color32,
    pub badge_shader_bg: Color32,
    pub badge_shader_fg: Color32,
    pub badge_animated_bg: Color32,
    pub badge_animated_fg: Color32,
    pub badge_image_bg: Color32,
    pub badge_image_fg: Color32,
    pub overlay_bg: Color32,
    pub overlay_fg: Color32,
}

impl ThemePalette {
    pub fn from_raw(raw: &RawColorPalette, is_dark: bool) -> Result<Self, String> {
        Ok(Self {
            is_dark,
            bg: parse_hex_color(&raw.bg)?,
            surface_section: parse_hex_color(&raw.surface_section)?,
            surface: parse_hex_color(&raw.surface)?,
            surface_elevated: parse_hex_color(&raw.surface_elevated)?,
            surface_sunken: parse_hex_color(&raw.surface_sunken)?,
            surface_hover: parse_hex_color(&raw.surface_hover)?,
            border: parse_hex_color(&raw.border)?,
            border_card: parse_hex_color(&raw.border_card)?,
            border_strong: parse_hex_color(&raw.border_strong)?,
            border_input: parse_hex_color(&raw.border_input)?,
            text: parse_hex_color(&raw.text)?,
            text_secondary: parse_hex_color(&raw.text_secondary)?,
            text_muted: parse_hex_color(&raw.text_muted)?,
            accent: parse_hex_color(&raw.accent)?,
            accent_hover: parse_hex_color(&raw.accent_hover)?,
            accent_pressed: parse_hex_color(&raw.accent_pressed)?,
            on_accent: parse_hex_color(&raw.on_accent)?,
            accent_text: parse_hex_color(&raw.accent_text)?,
            accent_eyebrow: parse_hex_color(&raw.accent_eyebrow)?,
            accent_sky: parse_hex_color(&raw.accent_sky)?,
            accent_cyan: parse_hex_color(&raw.accent_cyan)?,
            accent_royal: parse_hex_color(&raw.accent_royal)?,
            accent_subtle: parse_hex_color(&raw.accent_subtle)?,
            on_accent_subtle: parse_hex_color(&raw.on_accent_subtle)?,
            focus_ring: parse_hex_color(&raw.focus_ring)?,
            toast_bg: parse_hex_color(&raw.toast_bg)?,
            toast_fg: parse_hex_color(&raw.toast_fg)?,
            toast_border: parse_hex_color(&raw.toast_border)?,
            success: parse_hex_color(&raw.success)?,
            success_subtle: parse_hex_color(&raw.success_subtle)?,
            on_success_subtle: parse_hex_color(&raw.on_success_subtle)?,
            warning: parse_hex_color(&raw.warning)?,
            warning_subtle: parse_hex_color(&raw.warning_subtle)?,
            on_warning_subtle: parse_hex_color(&raw.on_warning_subtle)?,
            danger: parse_hex_color(&raw.danger)?,
            danger_fill: parse_hex_color(&raw.danger_fill)?,
            on_danger_fill: parse_hex_color(&raw.on_danger_fill)?,
            danger_subtle: parse_hex_color(&raw.danger_subtle)?,
            on_danger_subtle: parse_hex_color(&raw.on_danger_subtle)?,
            info: parse_hex_color(&raw.info)?,
            info_subtle: parse_hex_color(&raw.info_subtle)?,
            on_info_subtle: parse_hex_color(&raw.on_info_subtle)?,
            badge_video_bg: parse_hex_color(&raw.badge_video_bg)?,
            badge_video_fg: parse_hex_color(&raw.badge_video_fg)?,
            badge_shader_bg: parse_hex_color(&raw.badge_shader_bg)?,
            badge_shader_fg: parse_hex_color(&raw.badge_shader_fg)?,
            badge_animated_bg: parse_hex_color(&raw.badge_animated_bg)?,
            badge_animated_fg: parse_hex_color(&raw.badge_animated_fg)?,
            badge_image_bg: parse_hex_color(&raw.badge_image_bg)?,
            badge_image_fg: parse_hex_color(&raw.badge_image_fg)?,
            overlay_bg: parse_hex_color(&raw.overlay_bg)?,
            overlay_fg: parse_hex_color(&raw.overlay_fg)?,
        })
    }

    /// Returns `(bg, fg)` opaque badge colors for a wallpaper kind.
    pub fn kind_badge_colors(&self, kind: WallpaperKind) -> (Color32, Color32) {
        match kind {
            WallpaperKind::Video => (self.badge_video_bg, self.badge_video_fg),
            WallpaperKind::WgslShader => (self.badge_shader_bg, self.badge_shader_fg),
            WallpaperKind::AnimatedImage => (self.badge_animated_bg, self.badge_animated_fg),
            WallpaperKind::StaticImage => (self.badge_image_bg, self.badge_image_fg),
        }
    }

    /// Dimmed modal scrim color (opaque-blended without backdrop blur).
    pub fn modal_scrim(&self) -> Color32 {
        let [r, g, b, _] = self.surface_sunken.to_array();
        Color32::from_rgba_unmultiplied(r, g, b, if self.is_dark { 196 } else { 112 })
    }

    /// Returns every resolved color in this palette for completeness validation in unit tests.
    #[cfg(test)]
    pub fn all_colors(&self) -> [(&'static str, Color32); 52] {
        [
            ("bg", self.bg),
            ("surface_section", self.surface_section),
            ("surface", self.surface),
            ("surface_elevated", self.surface_elevated),
            ("surface_sunken", self.surface_sunken),
            ("surface_hover", self.surface_hover),
            ("border", self.border),
            ("border_card", self.border_card),
            ("border_strong", self.border_strong),
            ("border_input", self.border_input),
            ("text", self.text),
            ("text_secondary", self.text_secondary),
            ("text_muted", self.text_muted),
            ("accent", self.accent),
            ("accent_hover", self.accent_hover),
            ("accent_pressed", self.accent_pressed),
            ("on_accent", self.on_accent),
            ("accent_text", self.accent_text),
            ("accent_eyebrow", self.accent_eyebrow),
            ("accent_sky", self.accent_sky),
            ("accent_cyan", self.accent_cyan),
            ("accent_royal", self.accent_royal),
            ("accent_subtle", self.accent_subtle),
            ("on_accent_subtle", self.on_accent_subtle),
            ("focus_ring", self.focus_ring),
            ("toast_bg", self.toast_bg),
            ("toast_fg", self.toast_fg),
            ("toast_border", self.toast_border),
            ("success", self.success),
            ("success_subtle", self.success_subtle),
            ("on_success_subtle", self.on_success_subtle),
            ("warning", self.warning),
            ("warning_subtle", self.warning_subtle),
            ("on_warning_subtle", self.on_warning_subtle),
            ("danger", self.danger),
            ("danger_fill", self.danger_fill),
            ("on_danger_fill", self.on_danger_fill),
            ("danger_subtle", self.danger_subtle),
            ("on_danger_subtle", self.on_danger_subtle),
            ("info", self.info),
            ("info_subtle", self.info_subtle),
            ("on_info_subtle", self.on_info_subtle),
            ("badge_video_bg", self.badge_video_bg),
            ("badge_video_fg", self.badge_video_fg),
            ("badge_shader_bg", self.badge_shader_bg),
            ("badge_shader_fg", self.badge_shader_fg),
            ("badge_animated_bg", self.badge_animated_bg),
            ("badge_animated_fg", self.badge_animated_fg),
            ("badge_image_bg", self.badge_image_bg),
            ("badge_image_fg", self.badge_image_fg),
            ("overlay_bg", self.overlay_bg),
            ("overlay_fg", self.overlay_fg),
        ]
    }
}

/// Complete compiled theme bundle loaded from `assets/themes/tokens.json`.
#[derive(Debug, Clone)]
pub struct StudioTheme {
    pub tokens: DesignTokens,
    pub dark: ThemePalette,
    pub light: ThemePalette,
}

impl StudioTheme {
    /// Deserializes and validates `assets/themes/tokens.json` (including Sora Aura GPU hygiene
    /// invariants: zero backdrop blur, zero card drop shadows, 0 FPS idle repaint).
    pub fn load_embedded() -> Result<Self, String> {
        let tokens: DesignTokens = serde_json::from_str(TOKENS_JSON)
            .map_err(|e| format!("failed to deserialize assets/themes/tokens.json: {e}"))?;
        if tokens.gpu_budget.allow_backdrop_blur
            || tokens.gpu_budget.allow_card_drop_shadows
            || tokens.gpu_budget.idle_repaint_fps != 0
            || tokens.shadow.card != "none"
        {
            return Err("tokens.json violates Obsidian Studio zero-blur / zero-card-shadow / 0-FPS idle contract".to_string());
        }
        if tokens.space.first().copied() != Some(0.0) || tokens.radius.none != 0 {
            return Err("tokens.json base spacing/radius invariants invalid".to_string());
        }
        if tokens.layout.control_min_height < 24.0 || tokens.layout.icon_button_min_size < 24.0 {
            return Err("tokens.json WCAG 2.2 AA minimum target size violated".to_string());
        }
        let dark = ThemePalette::from_raw(&tokens.color.dark, true)?;
        let light = ThemePalette::from_raw(&tokens.color.light, false)?;
        Ok(Self {
            tokens,
            dark,
            light,
        })
    }

    pub fn palette_for(&self, mode: ThemeMode) -> ThemePalette {
        match mode {
            ThemeMode::Dark => self.dark,
            ThemeMode::Light => self.light,
            ThemeMode::System => {
                if detect_windows_light_theme() {
                    self.light
                } else {
                    self.dark
                }
            }
        }
    }

    pub fn radius_xs(&self) -> CornerRadius {
        CornerRadius::same(self.tokens.radius.xs)
    }

    pub fn radius_sm(&self) -> CornerRadius {
        CornerRadius::same(self.tokens.radius.sm)
    }

    pub fn radius_md(&self) -> CornerRadius {
        CornerRadius::same(self.tokens.radius.md)
    }

    pub fn radius_lg(&self) -> CornerRadius {
        CornerRadius::same(self.tokens.radius.lg)
    }

    pub fn radius_pill(&self) -> CornerRadius {
        CornerRadius::same(self.tokens.radius.pill.min(255) as u8)
    }

    pub fn hairline(&self) -> f32 {
        self.tokens.border_width.hairline
    }

    pub fn focus_width(&self) -> f32 {
        self.tokens.border_width.focus
    }
}

/// Parses `#RRGGBB` hex string into an opaque `egui::Color32`.
pub fn parse_hex_color(hex: &str) -> Result<Color32, String> {
    let trimmed = hex.trim();
    let body = trimmed
        .strip_prefix('#')
        .ok_or_else(|| format!("color '{trimmed}' missing '#' prefix"))?;
    if body.len() != 6 {
        return Err(format!("color '{trimmed}' must be 6 hex digits (#RRGGBB)"));
    }
    let r = u8::from_str_radix(&body[0..2], 16)
        .map_err(|e| format!("invalid red hex in '{trimmed}': {e}"))?;
    let g = u8::from_str_radix(&body[2..4], 16)
        .map_err(|e| format!("invalid green hex in '{trimmed}': {e}"))?;
    let b = u8::from_str_radix(&body[4..6], 16)
        .map_err(|e| format!("invalid blue hex in '{trimmed}': {e}"))?;
    Ok(Color32::from_rgb(r, g, b))
}

/// Applies the Obsidian Studio `ThemePalette`, typography scale, and zero-blur / zero-card-shadow
/// visuals to an `egui::Context`. Returns the active resolved [`ThemePalette`].
pub fn apply_theme(ctx: &egui::Context, studio: &StudioTheme, mode: ThemeMode) -> ThemePalette {
    let p = studio.palette_for(mode);
    let r_sm = studio.radius_sm();
    let r_md = studio.radius_md();
    let hairline = studio.hairline();
    let focus_w = studio.focus_width();

    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.dark_mode = p.is_dark;
    visuals.override_text_color = Some(p.text);
    visuals.weak_text_color = Some(p.text_muted);
    visuals.hyperlink_color = p.accent_sky;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.danger;

    visuals.panel_fill = p.bg;
    visuals.window_fill = p.surface_elevated;
    visuals.faint_bg_color = p.surface_section;
    visuals.extreme_bg_color = p.surface_elevated;
    visuals.text_edit_bg_color = Some(p.surface_elevated);

    visuals.window_corner_radius = r_md;
    visuals.window_stroke = Stroke::new(hairline, p.border_strong);
    // Zero per-card drop shadow; subtle floating overlay shadow only for popups.
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = studio.tokens.shadow.pop_rust.to_egui_shadow();

    visuals.selection.bg_fill = p.accent_subtle;
    visuals.selection.stroke = Stroke::new(focus_w, p.focus_ring);

    // Noninteractive (separators, resting frame strokes, body labels)
    visuals.widgets.noninteractive.bg_fill = p.surface;
    visuals.widgets.noninteractive.weak_bg_fill = p.surface_section;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(hairline, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_secondary);
    visuals.widgets.noninteractive.corner_radius = r_sm;
    visuals.widgets.noninteractive.expansion = 0.0;

    // Inactive controls (search inputs, slider tracks, combo boxes)
    visuals.widgets.inactive.bg_fill = p.surface_elevated;
    visuals.widgets.inactive.weak_bg_fill = p.surface_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(hairline, p.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    visuals.widgets.inactive.corner_radius = r_sm;
    visuals.widgets.inactive.expansion = 0.0;

    // Hovered controls (Sky Pulse hover outline, zero layout expansion!)
    visuals.widgets.hovered.bg_fill = p.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = p.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(hairline, p.accent_sky);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    visuals.widgets.hovered.corner_radius = r_sm;
    visuals.widgets.hovered.expansion = 0.0;

    // Active / pressed controls
    visuals.widgets.active.bg_fill = p.accent_subtle;
    visuals.widgets.active.weak_bg_fill = p.accent_subtle;
    visuals.widgets.active.bg_stroke = Stroke::new(focus_w, p.focus_ring);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.on_accent_subtle);
    visuals.widgets.active.corner_radius = r_sm;
    visuals.widgets.active.expansion = 0.0;

    // Open dropdown / combo button
    visuals.widgets.open.bg_fill = p.surface_elevated;
    visuals.widgets.open.weak_bg_fill = p.surface_elevated;
    visuals.widgets.open.bg_stroke = Stroke::new(hairline, p.accent_sky);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.text);
    visuals.widgets.open.corner_radius = r_sm;
    visuals.widgets.open.expansion = 0.0;

    let egui_pref = if p.is_dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    };
    ctx.set_theme(egui_pref);

    let body_size = studio
        .tokens
        .type_scale
        .get("sm")
        .map(|t| t.size)
        .unwrap_or(14.0);
    let compact_size = studio
        .tokens
        .type_scale
        .get("compact")
        .map(|t| t.size)
        .unwrap_or(13.0);
    let xs_size = studio
        .tokens
        .type_scale
        .get("xs")
        .map(|t| t.size)
        .unwrap_or(12.0);
    let heading_size = studio
        .tokens
        .type_scale
        .get("lg")
        .map(|t| t.size)
        .unwrap_or(20.0);
    let mono_size = studio
        .tokens
        .type_scale
        .get("mono-sm")
        .map(|t| t.size)
        .unwrap_or(12.0);

    let egui_theme = if p.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.style_mut_of(egui_theme, |style| {
        style.visuals = visuals.clone();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.slider_width = 160.0;
        style.spacing.scroll.bar_width = 7.0;
        style.animation_time = if windows_animations_enabled() {
            0.10
        } else {
            0.0
        };
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(heading_size, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(body_size, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(compact_size, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(xs_size, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(mono_size, FontFamily::Monospace),
        );
    });

    p
}

/// Registers at most 2 lightweight native Windows system font faces (`Segoe UI` + `Cascadia Mono`
/// or `Consolas`) with fallback to egui's built-in fonts so atlas VRAM stays minimal and tabular
/// monospace telemetry never jitters.
pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let sans_candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\SegUIVar.ttf",
    ];
    for path in sans_candidates {
        if Path::new(path).is_file()
            && let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(
                    "obsidian_sans".to_owned(),
                    FontData::from_owned(bytes).into(),
                );
                if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                    fam.insert(0, "obsidian_sans".to_owned());
                }
                break;
            }
    }

    let mono_candidates = [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ];
    for path in mono_candidates {
        if Path::new(path).is_file()
            && let Ok(bytes) = std::fs::read(path) {
                fonts.font_data.insert(
                    "obsidian_mono".to_owned(),
                    FontData::from_owned(bytes).into(),
                );
                if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                    fam.insert(0, "obsidian_mono".to_owned());
                }
                break;
            }
    }

    ctx.set_fonts(fonts);
}

/// Applies native Win32 DWM immersive dark mode, caption color (`palette.bg`), and border color
/// (`palette.border`) to the studio window HWND.
#[cfg(windows)]
pub fn apply_win32_titlebar_theme(hwnd_raw: isize, palette: &ThemePalette) {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DwmSetWindowAttribute,
    };

    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let dark_val: u32 = if palette.is_dark { 1 } else { 0 };
    let caption_colorref = color32_to_win32_colorref(palette.bg);
    let border_colorref = color32_to_win32_colorref(palette.border);

    // SAFETY: `hwnd` is a valid top-level window handle belonging to this process, and each
    // attribute pointer points to a stack `u32` whose size matches `size_of::<u32>()`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_val).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption_colorref).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const border_colorref).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_win32_titlebar_theme(_hwnd_raw: isize, _palette: &ThemePalette) {}

/// Converts `egui::Color32` to Win32 `COLORREF` (`0x00BBGGRR`).
pub const fn color32_to_win32_colorref(c: Color32) -> u32 {
    let [r, g, b, _] = c.to_array();
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Detects whether Windows Apps are configured to Light mode via HKCU Personalize registry key.
#[cfg(windows)]
pub fn detect_windows_light_theme() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    let mut value: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: Output buffer `value` has exact size `size` for `RRF_RT_REG_DWORD`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    status.is_ok() && value != 0
}

#[cfg(not(windows))]
pub fn detect_windows_light_theme() -> bool {
    false
}

/// Checks Windows `SPI_GETCLIENTAREAANIMATION` so UI animations collapse to `0ms` when reduced
/// motion is enabled in Windows Accessibility settings.
#[cfg(windows)]
fn windows_animations_enabled() -> bool {
    use std::ffi::c_void;
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut enabled: i32 = 1;
    // SAFETY: `enabled` is a valid stack `BOOL`/`i32` output buffer for `SPI_GETCLIENTAREAANIMATION`.
    let res = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    res.is_ok() && enabled != 0
}

#[cfg(not(windows))]
fn windows_animations_enabled() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_json_deserializes_all_dark_and_light_colors_non_transparent() {
        let studio = StudioTheme::load_embedded().expect("tokens.json must deserialize cleanly");

        // Verify exact Sora Aura Blue & Black palette hex values
        assert_eq!(studio.dark.surface_sunken, Color32::from_rgb(0x00, 0x00, 0x00)); // Pure Void
        assert_eq!(studio.dark.bg, Color32::from_rgb(0x0A, 0x0E, 0x17)); // Obsidian
        assert_eq!(studio.dark.surface_section, Color32::from_rgb(0x0F, 0x13, 0x1D)); // Deep Section
        assert_eq!(studio.dark.surface, Color32::from_rgb(0x15, 0x19, 0x25)); // Deep Slate
        assert_eq!(studio.dark.surface_elevated, Color32::from_rgb(0x20, 0x26, 0x33)); // Elevated Dark
        assert_eq!(studio.dark.border, Color32::from_rgb(0x1E, 0x24, 0x33));
        assert_eq!(studio.dark.border_card, Color32::from_rgb(0x24, 0x2A, 0x3B));
        assert_eq!(studio.dark.border_strong, Color32::from_rgb(0x44, 0x48, 0x52)); // Steel Border

        assert_eq!(studio.dark.accent_cyan, Color32::from_rgb(0x8C, 0xE7, 0xFF)); // Ice Cyan
        assert_eq!(studio.dark.accent_sky, Color32::from_rgb(0x2D, 0xB7, 0xF2)); // Sky Pulse
        assert_eq!(studio.dark.focus_ring, Color32::from_rgb(0x29, 0x6C, 0xFF)); // Electric Blue
        assert_eq!(studio.dark.accent, Color32::from_rgb(0x28, 0x6B, 0xFF)); // Electric Blue (AA CTA)
        assert_eq!(studio.dark.accent_pressed, Color32::from_rgb(0x00, 0x53, 0xDB)); // Cobalt Deep
        assert_eq!(studio.dark.accent_royal, Color32::from_rgb(0x00, 0x3E, 0xA8)); // Royal Navy
        assert_eq!(studio.dark.accent_subtle, Color32::from_rgb(0x00, 0x17, 0x4B)); // Midnight Blue
        assert_eq!(studio.dark.on_accent_subtle, Color32::from_rgb(0x8C, 0xE7, 0xFF)); // Ice Cyan
        assert_eq!(studio.dark.accent_text, Color32::from_rgb(0x7B, 0xD0, 0xFF)); // Telemetry Accent
        assert_eq!(studio.dark.accent_eyebrow, Color32::from_rgb(0x90, 0xAB, 0xFF)); // Periwinkle
        assert_eq!(studio.dark.text, Color32::from_rgb(0xEB, 0xED, 0xFB)); // Cool White
        assert_eq!(studio.dark.text_muted, Color32::from_rgb(0xA7, 0xAB, 0xB7)); // Mist Gray
        assert_eq!(studio.dark.danger, Color32::from_rgb(0xFF, 0x71, 0x6C)); // Coral Alert
        assert_eq!(studio.dark.toast_bg, Color32::from_rgb(0x00, 0x3E, 0xA8)); // Royal Navy
        assert_eq!(studio.dark.toast_border, Color32::from_rgb(0x2D, 0xB7, 0xF2)); // Sky Pulse

        assert_eq!(studio.light.accent, Color32::from_rgb(0x1D, 0x5C, 0xE6));
        assert_eq!(studio.light.bg, Color32::from_rgb(0xF2, 0xF5, 0xFA));

        // Verify every dark & light color token parsed into an opaque valid Color32
        for (name, color) in studio.dark.all_colors() {
            assert_eq!(color.a(), 255, "dark token '{name}' must be opaque");
        }
        for (name, color) in studio.light.all_colors() {
            assert_eq!(color.a(), 255, "light token '{name}' must be opaque");
        }

        // Verify GPU hygiene budgets in tokens.json
        assert!(!studio.tokens.gpu_budget.allow_backdrop_blur);
        assert!(!studio.tokens.gpu_budget.allow_card_drop_shadows);
        assert_eq!(studio.tokens.gpu_budget.idle_repaint_fps, 0);
        assert_eq!(studio.tokens.gpu_budget.max_gpu_thumbnail_slots, 80);
        assert_eq!(studio.tokens.gpu_budget.thumbnail_decode_px, [320, 180]);
        assert_eq!(studio.tokens.gpu_budget.thumbnail_hidpi_px, [480, 270]);
        assert_eq!(studio.tokens.shadow.card, "none");
    }

    #[test]
    fn win32_colorref_packs_bgr_order() {
        // Obsidian #0A0E17 -> R=0x0A, G=0x0E, B=0x17 -> 0x00170E0A
        assert_eq!(
            color32_to_win32_colorref(Color32::from_rgb(0x0A, 0x0E, 0x17)),
            0x0017_0E0A
        );
    }
}
