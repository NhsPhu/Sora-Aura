use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{
    CompatStatus, CoreResult, ImportSource, PlaybackOverride, PropertyType, Wallpaper,
    WallpaperKind, WallpaperProperty, atomic_write_bytes, utc_now_rfc3339,
};

/// Static metadata & embedded WGSL source for a bundled clean-room starter shader.
#[derive(Debug, Clone, Copy)]
pub struct BundledShaderSpec {
    pub id: &'static str,
    pub slug: &'static str,
    pub title: &'static str,
    pub file_name: &'static str,
    pub description: &'static str,
    pub tags: &'static [&'static str],
    pub default_speed: f32,
    pub default_intensity: f32,
    pub default_primary_rgb: [f32; 3],
    pub default_secondary_rgb: [f32; 3],
    pub wgsl_source: &'static str,
}

/// All 3 clean-room Sora Aura WGSL starter shaders embedded in `rwe-core`.
pub const BUNDLED_SHADERS: &[BundledShaderSpec] = &[
    BundledShaderSpec {
        id: "00000000-0000-4000-8000-000000000001",
        slug: "obsidian_waves",
        title: "Obsidian Waves",
        file_name: "obsidian_waves.wgsl",
        description: "Layered sky-pulse and electric-blue silk ribbons over deep OLED obsidian.",
        tags: &["bundled", "shader", "abstract", "dark", "audio-reactive"],
        default_speed: 1.0,
        default_intensity: 1.0,
        // #2DB7F2 (Sky Pulse) & #296CFF (Electric Blue)
        default_primary_rgb: [0.176, 0.718, 0.949],
        default_secondary_rgb: [0.161, 0.424, 1.0],
        wgsl_source: include_str!("../../../assets/shaders/obsidian_waves.wgsl"),
    },
    BundledShaderSpec {
        id: "00000000-0000-4000-8000-000000000002",
        slug: "signal_grid",
        title: "Signal Grid",
        file_name: "signal_grid.wgsl",
        description: "Crisp perspective telemetry plane with travelling ice-cyan and cobalt light pulses.",
        tags: &["bundled", "shader", "grid", "minimal", "audio-reactive"],
        default_speed: 1.0,
        default_intensity: 1.0,
        // #8CE7FF (Ice Cyan) & #0053DB (Cobalt Deep)
        default_primary_rgb: [0.549, 0.906, 1.0],
        default_secondary_rgb: [0.0, 0.325, 0.859],
        wgsl_source: include_str!("../../../assets/shaders/signal_grid.wgsl"),
    },
    BundledShaderSpec {
        id: "00000000-0000-4000-8000-000000000003",
        slug: "aurora_drift",
        title: "Aurora Drift",
        file_name: "aurora_drift.wgsl",
        description: "Velvety electric-blue and periwinkle aurora curtains with ice-cyan crests over obsidian.",
        tags: &["bundled", "shader", "aurora", "nature", "audio-reactive"],
        default_speed: 1.0,
        default_intensity: 1.0,
        // #296CFF (Electric Blue) & #90ABFF (Periwinkle)
        default_primary_rgb: [0.161, 0.424, 1.0],
        default_secondary_rgb: [0.565, 0.671, 1.0],
        wgsl_source: include_str!("../../../assets/shaders/aurora_drift.wgsl"),
    },
];

impl BundledShaderSpec {
    /// Looks up a bundled shader by stable UUID or slug.
    pub fn find(id_or_slug: &str) -> Option<&'static BundledShaderSpec> {
        BUNDLED_SHADERS
            .iter()
            .find(|s| s.id == id_or_slug || s.slug == id_or_slug || s.file_name == id_or_slug)
    }

    /// Discovers an external bundled shader file in `<exe_dir>/../assets/shaders/<file_name>`
    /// (standard `bin/` + `assets/` install layout), `<exe_dir>/assets/shaders/<file_name>`
    /// (flat portable layout), or `<cwd>/assets/shaders/<file_name>` (workspace dev fallback).
    pub fn discover_external_path(&self) -> Option<PathBuf> {
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            if let Some(parent) = dir.parent() {
                let candidate = parent.join("assets").join("shaders").join(self.file_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            let candidate = dir.join("assets").join("shaders").join(self.file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("assets").join("shaders").join(self.file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    /// Resolves this bundled shader from `<exe_dir>/assets/shaders/` (or workspace fallback),
    /// materializing the embedded WGSL source into `fallback_shaders_dir` if no external copy exists.
    pub fn resolve_or_materialize(&self, fallback_shaders_dir: &Path) -> CoreResult<PathBuf> {
        if let Some(external) = self.discover_external_path() {
            return Ok(external);
        }
        self.materialize(fallback_shaders_dir)
    }

    /// Writes this bundled WGSL source file into `shaders_dir` if missing or outdated.
    pub fn materialize(&self, shaders_dir: &Path) -> CoreResult<PathBuf> {
        fs::create_dir_all(shaders_dir)?;
        let path = shaders_dir.join(self.file_name);
        let needs_write = match fs::read_to_string(&path) {
            Ok(existing) => existing != self.wgsl_source,
            Err(_) => true,
        };
        if needs_write {
            atomic_write_bytes(&path, self.wgsl_source.as_bytes())?;
        }
        Ok(path)
    }

    /// Builds the `Wallpaper`, default `WallpaperProperty` entries, and `PlaybackOverride` for this shader.
    pub fn build_records(
        &self,
        shaders_dir: &Path,
    ) -> (Wallpaper, Vec<WallpaperProperty>, PlaybackOverride) {
        let entry_path = shaders_dir.join(self.file_name);
        self.build_records_with_entry(&entry_path)
    }

    /// Builds the `Wallpaper`, default `WallpaperProperty` entries, and `PlaybackOverride` pointing to `entry_path`.
    pub fn build_records_with_entry(
        &self,
        entry_path: &Path,
    ) -> (Wallpaper, Vec<WallpaperProperty>, PlaybackOverride) {
        let now = utc_now_rfc3339();
        let entry_str = entry_path.to_string_lossy().into_owned();
        let file_size_bytes = fs::metadata(entry_path)
            .map(|m| m.len())
            .unwrap_or(self.wgsl_source.len() as u64);

        let wallpaper = Wallpaper {
            id: self.id.to_string(),
            title: self.title.to_string(),
            kind: WallpaperKind::WgslShader,
            source_path: format!("bundled://{}", self.slug),
            entry_file: entry_str,
            preview_path: None,
            thumbnail_cache_key: None,
            width: 1920,
            height: 1080,
            fps: Some(60.0),
            duration_ms: None,
            file_size_bytes,
            has_audio: false,
            supports_audio_fft: true,
            is_favorite: false,
            import_source: ImportSource::Bundled,
            compat_status: CompatStatus::Supported,
            compat_note: None,
            we_workshop_id: None,
            is_missing: false,
            tags: self.tags.iter().map(|t| (*t).to_string()).collect(),
            created_at: now.clone(),
            updated_at: now.clone(),
            last_used_at: None,
        };

        let props = vec![
            WallpaperProperty {
                wallpaper_id: self.id.to_string(),
                prop_key: "speed".to_string(),
                prop_type: PropertyType::Slider,
                label: "Animation Speed".to_string(),
                sort_order: 0,
                default_value: json!(self.default_speed),
                constraints: json!({ "min": 0.1, "max": 3.0, "step": 0.05 }),
                current_value: json!(self.default_speed),
                updated_at: now.clone(),
            },
            WallpaperProperty {
                wallpaper_id: self.id.to_string(),
                prop_key: "intensity".to_string(),
                prop_type: PropertyType::Slider,
                label: "Glow Intensity".to_string(),
                sort_order: 1,
                default_value: json!(self.default_intensity),
                constraints: json!({ "min": 0.2, "max": 2.0, "step": 0.05 }),
                current_value: json!(self.default_intensity),
                updated_at: now.clone(),
            },
            WallpaperProperty {
                wallpaper_id: self.id.to_string(),
                prop_key: "color_primary".to_string(),
                prop_type: PropertyType::Color,
                label: "Primary Color".to_string(),
                sort_order: 2,
                default_value: json!(self.default_primary_rgb),
                constraints: json!({}),
                current_value: json!(self.default_primary_rgb),
                updated_at: now.clone(),
            },
            WallpaperProperty {
                wallpaper_id: self.id.to_string(),
                prop_key: "color_secondary".to_string(),
                prop_type: PropertyType::Color,
                label: "Secondary Color".to_string(),
                sort_order: 3,
                default_value: json!(self.default_secondary_rgb),
                constraints: json!({}),
                current_value: json!(self.default_secondary_rgb),
                updated_at: now.clone(),
            },
        ];

        let mut ov = PlaybackOverride::default_for(self.id);
        ov.scheme_color_rgb = self.default_primary_rgb;
        ov.updated_at = now;

        (wallpaper, props, ov)
    }
}

/// Materializes all 3 bundled WGSL shaders into `shaders_dir`.
pub fn materialize_all_bundled(shaders_dir: &Path) -> CoreResult<Vec<std::path::PathBuf>> {
    BUNDLED_SHADERS
        .iter()
        .map(|s| s.materialize(shaders_dir))
        .collect()
}
