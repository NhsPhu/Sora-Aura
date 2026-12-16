//! Pure, UI-independent layout breakpoint math, library filtering/sorting, dynamic `project.json`
//! property clamping, hotkey labels, and telemetry formatters.

use chrono::{DateTime, Local};
use rwe_core::{
    AppRuleCondition, HotkeyAction, HotkeyBinding, LayoutMode, LibraryQuery, PauseAction,
    PauseReason, PropertyType, Wallpaper, WallpaperProperty, WallpaperSortBy,
};
use serde_json::{Value, json};

use crate::theme::LayoutTokens;

// Win32 RegisterHotKey modifier masks
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

/// How the right-hand `S03` Inspector is displayed for a given window width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InspectorPlacement {
    Docked(f32),
    Drawer(f32),
}

/// Computed Obsidian Studio layout geometry for the current viewport width (`design-system.md` §5.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResponsiveLayout {
    pub rail_width: f32,
    pub rail_compact: bool,
    pub inspector: InspectorPlacement,
    pub default_monitor_bar_compact: bool,
}

impl ResponsiveLayout {
    pub fn compute(window_width: f32, tokens: &LayoutTokens, user_pinned_compact_rail: bool) -> Self {
        let auto_compact = window_width < tokens.breakpoints.compact_rail_below;
        let rail_compact = auto_compact || user_pinned_compact_rail;
        let rail_width = if rail_compact {
            tokens.sidebar_collapsed_width
        } else {
            tokens.sidebar_expanded_width
        };

        let inspector = if window_width < tokens.breakpoints.drawer_inspector_below {
            InspectorPlacement::Drawer(tokens.inspector_compact_width)
        } else if window_width < tokens.window_default.width {
            InspectorPlacement::Docked(tokens.inspector_compact_width)
        } else {
            InspectorPlacement::Docked(tokens.inspector_width)
        };

        Self {
            rail_width,
            rail_compact,
            inspector,
            default_monitor_bar_compact: auto_compact,
        }
    }

    /// Computes fluid library card columns (`>= 1`) and exact card width inside `stage_width`.
    pub fn compute_grid_columns(stage_width: f32, tokens: &LayoutTokens) -> (usize, f32) {
        let usable = (stage_width - tokens.stage_padding * 2.0).max(tokens.card_min_width);
        let gutter = tokens.grid_gutter;
        let max_cols = ((usable + gutter) / (tokens.card_min_width + gutter)).floor() as usize;
        let cols = max_cols.max(1);
        let raw_w = (usable - gutter * ((cols.saturating_sub(1)) as f32)) / (cols as f32);
        let card_w = raw_w.clamp(tokens.card_min_width, tokens.card_max_width);
        (cols, card_w)
    }
}

/// Filters and sorts a slice of wallpapers purely in memory, returning matching indices in order.
pub fn filter_and_sort_wallpapers(wallpapers: &[Wallpaper], query: &LibraryQuery) -> Vec<usize> {
    let search_lower = query
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let tag_lower = query
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    let mut indices: Vec<usize> = wallpapers
        .iter()
        .enumerate()
        .filter(|(_, wp)| {
            if let Some(kind) = query.kind
                && wp.kind != kind {
                    return false;
                }
            if query.favorites_only && !wp.is_favorite {
                return false;
            }
            if !query.include_unsupported && wp.compat_status == rwe_core::CompatStatus::Unsupported
            {
                return false;
            }
            if let Some(ref tag) = tag_lower {
                let has_tag = wp
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase() == *tag);
                if !has_tag {
                    return false;
                }
            }
            if let Some(ref needle) = search_lower {
                let title_match = wp.title.to_ascii_lowercase().contains(needle);
                let tag_match = wp
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(needle));
                if !title_match && !tag_match {
                    return false;
                }
            }
            true
        })
        .map(|(idx, _)| idx)
        .collect();

    indices.sort_by(|&a, &b| {
        let wa = &wallpapers[a];
        let wb = &wallpapers[b];
        match query.sort_by {
            WallpaperSortBy::TitleAsc => wa
                .title
                .to_ascii_lowercase()
                .cmp(&wb.title.to_ascii_lowercase())
                .then_with(|| wa.id.cmp(&wb.id)),
            WallpaperSortBy::TitleDesc => wb
                .title
                .to_ascii_lowercase()
                .cmp(&wa.title.to_ascii_lowercase())
                .then_with(|| wa.id.cmp(&wb.id)),
            WallpaperSortBy::Newest => wb
                .created_at
                .cmp(&wa.created_at)
                .then_with(|| wa.id.cmp(&wb.id)),
            WallpaperSortBy::Oldest => wa
                .created_at
                .cmp(&wb.created_at)
                .then_with(|| wa.id.cmp(&wb.id)),
            WallpaperSortBy::RecentlyUsed => {
                // Items with `last_used_at = Some(...)` first (descending), then `created_at` desc.
                match (&wa.last_used_at, &wb.last_used_at) {
                    (Some(ta), Some(tb)) => tb
                        .cmp(ta)
                        .then_with(|| wb.created_at.cmp(&wa.created_at))
                        .then_with(|| wa.id.cmp(&wb.id)),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => wb
                        .created_at
                        .cmp(&wa.created_at)
                        .then_with(|| wa.id.cmp(&wb.id)),
                }
            }
            WallpaperSortBy::FileSizeDesc => wb
                .file_size_bytes
                .cmp(&wa.file_size_bytes)
                .then_with(|| {
                    wa.title
                        .to_ascii_lowercase()
                        .cmp(&wb.title.to_ascii_lowercase())
                }),
        }
    });

    indices
}

/// Extracts `(min, max, step)` constraints for a `PropertyType::Slider` property.
pub fn extract_slider_constraints(prop: &WallpaperProperty) -> (f64, f64, f64) {
    let min = prop
        .constraints
        .get("min")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let raw_max = prop
        .constraints
        .get("max")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(if min < 1.0 { 1.0 } else { min + 1.0 });
    let max = if raw_max > min { raw_max } else { min + 1.0 };
    let step = prop
        .constraints
        .get("step")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(((max - min) / 100.0).max(0.01));
    (min, max, step)
}

/// Extracts `(label, value)` options for a `PropertyType::Combo` property.
pub fn extract_combo_options(prop: &WallpaperProperty) -> Vec<(String, String)> {
    let Some(arr) = prop.constraints.get("options").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let label = obj.get("label")?.as_str()?.to_string();
            let value = match obj.get("value")? {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            Some((label, value))
        })
        .collect()
}

/// Default floating toast auto-dismiss duration (`2.4s`).
pub const TOAST_DURATION_MS: u64 = 2400;

/// Resolves `Ctrl+1`..`Ctrl+7` keyboard shortcut indices (`0..=6`) to navigation section indices.
pub const fn nav_index_for_digit_shortcut(digit: u8) -> Option<usize> {
    match digit {
        1 => Some(0), // Library
        2 => Some(1), // Monitors
        3 => Some(2), // Performance
        4 => Some(3), // Taskbar
        5 => Some(4), // Widgets
        6 => Some(5), // Playlists
        7 => Some(6), // Settings
        _ => None,
    }
}

/// Formats a user-facing apply toast confirmation message (e.g. `"Applied Signal Grid to Monitor #1"`).
pub fn format_apply_toast(wallpaper_title: &str, target_label: &str) -> String {
    format!("Applied {wallpaper_title} to {target_label}")
}

/// Extracts normalized `0..=1` `[r, g, b]` from a `PropertyType::Color` JSON value.
pub fn extract_color_rgb(val: &Value) -> [f32; 3] {
    if let Some(arr) = val.as_array()
        && arr.len() >= 3 {
            let r = arr[0].as_f64().unwrap_or(0.161) as f32;
            let g = arr[1].as_f64().unwrap_or(0.424) as f32;
            let b = arr[2].as_f64().unwrap_or(1.0) as f32;
            return [
                if r.is_finite() { r.clamp(0.0, 1.0) } else { 0.0 },
                if g.is_finite() { g.clamp(0.0, 1.0) } else { 0.0 },
                if b.is_finite() { b.clamp(0.0, 1.0) } else { 0.0 },
            ];
        }
    if let Some(s) = val.as_str()
        && let Some(rgb) = rwe_core::parse_scheme_color(s) {
            return rgb;
        }
    rwe_core::DEFAULT_SCHEME_COLOR_RGB
}

/// Validates and clamps a dynamic `project.json` / WGSL property value against its declared
/// `PropertyType` and `constraints` JSON object.
pub fn clamp_property_value(prop: &WallpaperProperty, candidate: Value) -> Value {
    match prop.prop_type {
        PropertyType::Slider => {
            let (min, max, step) = extract_slider_constraints(prop);
            let raw = candidate
                .as_f64()
                .or_else(|| candidate.as_str().and_then(|s| s.parse::<f64>().ok()))
                .filter(|v| v.is_finite())
                .unwrap_or_else(|| {
                    prop.default_value
                        .as_f64()
                        .filter(|v| v.is_finite())
                        .unwrap_or(min)
                });
            let clamped = raw.clamp(min, max);
            // Snap cleanly to step grid if step is meaningful, then re-clamp to [min, max]
            let snapped = if step > 0.0 && (max - min) / step <= 10_000.0 {
                let steps = ((clamped - min) / step).round();
                (min + steps * step).clamp(min, max)
            } else {
                clamped
            };
            // Round floating point noise to 6 decimals
            let clean = (snapped * 1_000_000.0).round() / 1_000_000.0;
            json!(clean)
        }
        PropertyType::Color => {
            let rgb = extract_color_rgb(&candidate);
            json!(rgb)
        }
        PropertyType::Bool => {
            let b = candidate
                .as_bool()
                .or_else(|| candidate.as_i64().map(|n| n != 0))
                .or_else(|| {
                    candidate
                        .as_str()
                        .map(|s| s.eq_ignore_ascii_case("true") || s == "1")
                })
                .unwrap_or(false);
            json!(b)
        }
        PropertyType::Combo => {
            let options = extract_combo_options(prop);
            let s = match candidate {
                Value::String(s) => s,
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => String::new(),
            };
            if options.is_empty() || options.iter().any(|(_, v)| v == &s) {
                Value::String(s)
            } else if let Some((_, first)) = options.first() {
                Value::String(first.clone())
            } else {
                Value::String(s)
            }
        }
        PropertyType::Text | PropertyType::File => match candidate {
            Value::String(s) => Value::String(s),
            other => Value::String(other.to_string()),
        },
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
}

/// Formats a count with proper English singular/plural noun (e.g. `"1 item"` vs `"3 items"`).
pub fn format_count(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

pub fn format_resolution(width: u32, height: u32) -> String {
    if width == 0 || height == 0 {
        return "Dynamic".to_string();
    }
    match (width, height) {
        (3840, 2160) => "4K".to_string(),
        (2560, 1440) => "1440p".to_string(),
        (1920, 1080) => "1080p".to_string(),
        (3440, 1440) => "UWQHD".to_string(),
        _ => format!("{width}x{height}"),
    }
}

pub fn format_countdown(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_timestamp_short(rfc3339: &str) -> String {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| rfc3339.to_string())
}

pub const fn pause_reason_label(reason: PauseReason) -> &'static str {
    match reason {
        PauseReason::None => "Active",
        PauseReason::Manual => "Manual",
        PauseReason::OtherAppFocused => "App Focused",
        PauseReason::OtherAppMaximized => "Maximized App",
        PauseReason::OtherAppFullscreen => "Fullscreen App",
        PauseReason::OtherAppAudio => "App Audio",
        PauseReason::Battery => "Battery",
        PauseReason::BatterySaver => "Battery Saver",
        PauseReason::SleepOrLock => "Locked / Sleep",
        PauseReason::RdpSession => "Remote Desktop",
        PauseReason::AppRule => "Per-App Rule",
    }
}

pub const fn pause_action_label(action: PauseAction) -> &'static str {
    match action {
        PauseAction::KeepRunning => "Keep Running",
        PauseAction::Mute => "Mute Audio",
        PauseAction::Pause => "Pause",
        PauseAction::StopFreeMemory => "Stop (Free VRAM)",
        PauseAction::LoadProfile => "Load Profile",
    }
}

pub const fn app_condition_label(cond: AppRuleCondition) -> &'static str {
    match cond {
        AppRuleCondition::Running => "Running",
        AppRuleCondition::Focused => "Focused",
        AppRuleCondition::Maximized => "Maximized",
        AppRuleCondition::Fullscreen => "Fullscreen",
        AppRuleCondition::PlayingAudio => "Playing Audio",
    }
}

pub const fn layout_mode_label(mode: LayoutMode) -> &'static str {
    match mode {
        LayoutMode::PerDisplay => "Per-Display",
        LayoutMode::Span => "Span",
        LayoutMode::Clone => "Clone",
    }
}

pub const fn sort_by_label(sort: WallpaperSortBy) -> &'static str {
    match sort {
        WallpaperSortBy::RecentlyUsed => "Recently Used",
        WallpaperSortBy::TitleAsc => "Title (A-Z)",
        WallpaperSortBy::TitleDesc => "Title (Z-A)",
        WallpaperSortBy::Newest => "Newest Added",
        WallpaperSortBy::Oldest => "Oldest Added",
        WallpaperSortBy::FileSizeDesc => "Largest File",
    }
}

pub const fn hotkey_action_label(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::TogglePause => "Toggle Pause All",
        HotkeyAction::ToggleMute => "Toggle Mute All",
        HotkeyAction::NextWallpaper => "Next Playlist Wallpaper",
        HotkeyAction::ToggleDesktopIcons => "Toggle Desktop Icons",
        HotkeyAction::LoadProfile => "Load Display Profile",
    }
}

pub fn vk_label(vk: u32) -> String {
    match vk {
        0x20 => "Space".to_string(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        other => format!("VK_0x{other:02X}"),
    }
}

pub fn format_hotkey(binding: &HotkeyBinding) -> String {
    let mut parts = Vec::new();
    if binding.modifiers_mask & MOD_CONTROL != 0 {
        parts.push("Ctrl".to_string());
    }
    if binding.modifiers_mask & MOD_ALT != 0 {
        parts.push("Alt".to_string());
    }
    if binding.modifiers_mask & MOD_SHIFT != 0 {
        parts.push("Shift".to_string());
    }
    if binding.modifiers_mask & MOD_WIN != 0 {
        parts.push("Win".to_string());
    }
    parts.push(vk_label(binding.virtual_key));
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::StudioTheme;
    use rwe_core::{CompatStatus, ImportSource, WallpaperKind};

    #[allow(clippy::too_many_arguments)]
    fn sample_wallpaper(
        id: &str,
        title: &str,
        kind: WallpaperKind,
        favorite: bool,
        size: u64,
        tags: &[&str],
        created_at: &str,
        last_used_at: Option<&str>,
    ) -> Wallpaper {
        Wallpaper {
            id: id.to_string(),
            title: title.to_string(),
            kind,
            source_path: format!("C:/wp/{id}"),
            entry_file: format!("C:/wp/{id}/main.mp4"),
            preview_path: None,
            thumbnail_cache_key: None,
            width: 1920,
            height: 1080,
            fps: Some(60.0),
            duration_ms: None,
            file_size_bytes: size,
            has_audio: kind == WallpaperKind::Video,
            supports_audio_fft: kind == WallpaperKind::WgslShader,
            is_favorite: favorite,
            import_source: ImportSource::LocalFile,
            compat_status: CompatStatus::Supported,
            compat_note: None,
            we_workshop_id: None,
            is_missing: false,
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            created_at: created_at.to_string(),
            updated_at: created_at.to_string(),
            last_used_at: last_used_at.map(str::to_string),
        }
    }

    #[test]
    fn library_filter_search_and_sort_logic() {
        let mut items = vec![
            sample_wallpaper(
                "1",
                "Obsidian Waves",
                WallpaperKind::WgslShader,
                true,
                4096,
                &["shader", "teal", "minimal"],
                "2026-01-01T00:00:00Z",
                Some("2026-06-01T12:00:00Z"),
            ),
            sample_wallpaper(
                "2",
                "Neon Rain Loop",
                WallpaperKind::Video,
                false,
                85_000_000,
                &["4K", "cyber", "rain"],
                "2026-03-01T00:00:00Z",
                Some("2026-06-05T12:00:00Z"),
            ),
            sample_wallpaper(
                "3",
                "Alpine Dusk",
                WallpaperKind::StaticImage,
                true,
                12_000_000,
                &["nature", "4K"],
                "2026-02-01T00:00:00Z",
                None,
            ),
        ];
        let mut unsupported = sample_wallpaper(
            "4",
            "Legacy Scene",
            WallpaperKind::WgslShader,
            false,
            1000,
            &["pkg"],
            "2026-04-01T00:00:00Z",
            None,
        );
        unsupported.compat_status = CompatStatus::Unsupported;
        items.push(unsupported);

        // Default excludes unsupported and sorts by RecentlyUsed
        let q = LibraryQuery::default();
        let res = filter_and_sort_wallpapers(&items, &q);
        assert_eq!(res, vec![1, 0, 2]);

        // Search matches tag ("4k" case-insensitive)
        let q_tag = LibraryQuery {
            search: Some("4k".into()),
            sort_by: WallpaperSortBy::TitleAsc,
            ..Default::default()
        };
        assert_eq!(filter_and_sort_wallpapers(&items, &q_tag), vec![2, 1]);

        // Kind + Favorites filter
        let q_fav_shader = LibraryQuery {
            kind: Some(WallpaperKind::WgslShader),
            favorites_only: true,
            ..Default::default()
        };
        assert_eq!(filter_and_sort_wallpapers(&items, &q_fav_shader), vec![0]);

        // File size descending + include unsupported
        let q_size = LibraryQuery {
            include_unsupported: true,
            sort_by: WallpaperSortBy::FileSizeDesc,
            ..Default::default()
        };
        assert_eq!(filter_and_sort_wallpapers(&items, &q_size), vec![1, 2, 0, 3]);
    }

    #[test]
    fn responsive_layout_breakpoints_match_design_system() {
        let studio = StudioTheme::load_embedded().expect("tokens.json");
        let lt = &studio.tokens.layout;

        // 1280px (Default): expanded 216px rail, 320px docked inspector, expanded monitor bar
        let wide = ResponsiveLayout::compute(1280.0, lt, false);
        assert_eq!(wide.rail_width, 216.0);
        assert!(!wide.rail_compact);
        assert_eq!(wide.inspector, InspectorPlacement::Docked(320.0));
        assert!(!wide.default_monitor_bar_compact);

        // 1120px (1080..1279): expanded 216px rail, compact 288px docked inspector
        let med = ResponsiveLayout::compute(1120.0, lt, false);
        assert_eq!(med.rail_width, 216.0);
        assert_eq!(med.inspector, InspectorPlacement::Docked(288.0));

        // 1000px (960..1079): auto-collapsed 56px rail, compact 288px docked inspector
        let compact = ResponsiveLayout::compute(1000.0, lt, false);
        assert_eq!(compact.rail_width, 56.0);
        assert!(compact.rail_compact);
        assert_eq!(compact.inspector, InspectorPlacement::Docked(288.0));
        assert!(compact.default_monitor_bar_compact);

        // 900px (Minimum): 56px rail + Drawer inspector
        let min_win = ResponsiveLayout::compute(900.0, lt, false);
        assert_eq!(min_win.rail_width, 56.0);
        assert!(min_win.rail_compact);
        assert_eq!(min_win.inspector, InspectorPlacement::Drawer(288.0));
        assert!(min_win.default_monitor_bar_compact);

        // Grid columns stay within 208..264px card widths
        let (cols_wide, w_wide) = ResponsiveLayout::compute_grid_columns(744.0, lt);
        assert!(cols_wide >= 3);
        assert!((208.0..=264.0).contains(&w_wide));

        let (cols_min, w_min) = ResponsiveLayout::compute_grid_columns(500.0, lt);
        assert!(cols_min >= 2);
        assert!((208.0..=264.0).contains(&w_min));
    }

    #[test]
    fn project_json_dynamic_property_clamping() {
        let slider_prop = WallpaperProperty {
            wallpaper_id: "w1".into(),
            prop_key: "speed".into(),
            prop_type: PropertyType::Slider,
            label: "Speed".into(),
            sort_order: 0,
            default_value: json!(1.0),
            constraints: json!({ "min": 0.25, "max": 2.0, "step": 0.25 }),
            current_value: json!(1.0),
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        assert_eq!(clamp_property_value(&slider_prop, json!(5.0)), json!(2.0));
        assert_eq!(clamp_property_value(&slider_prop, json!(-1.0)), json!(0.25));
        assert_eq!(clamp_property_value(&slider_prop, json!(1.14)), json!(1.25));

        let color_prop = WallpaperProperty {
            wallpaper_id: "w1".into(),
            prop_key: "accent".into(),
            prop_type: PropertyType::Color,
            label: "Accent".into(),
            sort_order: 1,
            default_value: json!([0.1, 0.2, 0.3]),
            constraints: json!({}),
            current_value: json!([0.1, 0.2, 0.3]),
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        let clamped_color = clamp_property_value(&color_prop, json!([-0.5, 1.8, 0.5]));
        assert_eq!(clamped_color, json!([0.0_f32, 1.0_f32, 0.5_f32]));

        let combo_prop = WallpaperProperty {
            wallpaper_id: "w1".into(),
            prop_key: "mode".into(),
            prop_type: PropertyType::Combo,
            label: "Mode".into(),
            sort_order: 2,
            default_value: json!("a"),
            constraints: json!({
                "options": [
                    { "label": "Alpha", "value": "a" },
                    { "label": "Beta", "value": "b" }
                ]
            }),
            current_value: json!("a"),
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        assert_eq!(clamp_property_value(&combo_prop, json!("b")), json!("b"));
        assert_eq!(
            clamp_property_value(&combo_prop, json!("invalid")),
            json!("a")
        );
    }

    #[test]
    fn format_count_uses_proper_singular_and_plural() {
        assert_eq!(format_count(0, "item", "items"), "0 items");
        assert_eq!(format_count(1, "item", "items"), "1 item");
        assert_eq!(format_count(2, "item", "items"), "2 items");
        assert_eq!(format_count(1, "display", "displays"), "1 display");
        assert_eq!(format_count(3, "display", "displays"), "3 displays");
        assert_eq!(format_count(1, "property", "properties"), "1 property");
        assert_eq!(format_count(4, "property", "properties"), "4 properties");
    }

    #[test]
    fn shortcuts_and_toast_helpers_match_ux_contract() {
        assert_eq!(TOAST_DURATION_MS, 2400);
        assert_eq!(nav_index_for_digit_shortcut(1), Some(0));
        assert_eq!(nav_index_for_digit_shortcut(2), Some(1));
        assert_eq!(nav_index_for_digit_shortcut(3), Some(2));
        assert_eq!(nav_index_for_digit_shortcut(4), Some(3));
        assert_eq!(nav_index_for_digit_shortcut(5), Some(4));
        assert_eq!(nav_index_for_digit_shortcut(6), Some(5));
        assert_eq!(nav_index_for_digit_shortcut(7), Some(6));
        assert_eq!(nav_index_for_digit_shortcut(0), None);
        assert_eq!(nav_index_for_digit_shortcut(8), None);
        assert_eq!(
            format_apply_toast("Signal Grid", "Monitor #1"),
            "Applied Signal Grid to Monitor #1"
        );
    }
}
