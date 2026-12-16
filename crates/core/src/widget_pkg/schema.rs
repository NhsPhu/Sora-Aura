//! Declarative widget package schema types for `.soraw` / `.auraw` bundles.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::toml_mini::{TomlDocument, TomlValue};
use super::{WidgetPkgError, WidgetPkgResult};

/// Declared runtime permission requested by a widget package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetPermission {
    Network,
    Audio,
    Media,
    SystemStats,
    Location,
}

impl WidgetPermission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Audio => "audio",
            Self::Media => "media",
            Self::SystemStats => "system-stats",
            Self::Location => "location",
        }
    }
}

impl FromStr for WidgetPermission {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "network" => Ok(Self::Network),
            "audio" => Ok(Self::Audio),
            "media" => Ok(Self::Media),
            "system-stats" | "system_stats" => Ok(Self::SystemStats),
            "location" => Ok(Self::Location),
            other => Err(format!("unknown widget permission `{other}`")),
        }
    }
}

/// High-level catalog category for a widget package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetCategory {
    #[default]
    Clock,
    Calendar,
    System,
    Music,
    AudioVisualizer,
    Weather,
    Productivity,
    Decor,
    TaskbarPill,
}

impl WidgetCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Calendar => "calendar",
            Self::System => "system",
            Self::Music => "music",
            Self::AudioVisualizer => "audio_visualizer",
            Self::Weather => "weather",
            Self::Productivity => "productivity",
            Self::Decor => "decor",
            Self::TaskbarPill => "taskbar_pill",
        }
    }
}

impl FromStr for WidgetCategory {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "clock" => Ok(Self::Clock),
            "calendar" => Ok(Self::Calendar),
            "system" => Ok(Self::System),
            "music" => Ok(Self::Music),
            "audio_visualizer" | "audio-visualizer" | "visualizer" => Ok(Self::AudioVisualizer),
            "weather" => Ok(Self::Weather),
            "productivity" => Ok(Self::Productivity),
            "decor" => Ok(Self::Decor),
            "taskbar_pill" | "taskbar-pill" => Ok(Self::TaskbarPill),
            other => Err(format!("unknown widget category `{other}`")),
        }
    }
}

/// Parsed `manifest.toml` metadata for a declarative widget package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetManifest {
    pub id: String,
    pub name_vi: String,
    pub name_en: String,
    #[serde(default)]
    pub description_vi: String,
    #[serde(default)]
    pub description_en: String,
    #[serde(default)]
    pub category: WidgetCategory,
    pub author: String,
    pub version: String,
    #[serde(default)]
    pub license: String,
    pub default_width: u32,
    pub default_height: u32,
    pub min_width: u32,
    pub min_height: u32,
    #[serde(default)]
    pub legacy_kind: Option<String>,
    #[serde(default)]
    pub legacy_template: Option<String>,
    #[serde(default)]
    pub permissions: Vec<WidgetPermission>,
}

impl WidgetManifest {
    /// Parses `manifest.toml` (supports root-level keys or `[package]` / `[widget]` sections).
    pub fn from_toml_str(input: &str) -> WidgetPkgResult<Self> {
        let doc = TomlDocument::parse(input).map_err(|message| WidgetPkgError::Toml {
            file: "manifest.toml".into(),
            message,
        })?;
        let secs = &["", "package", "widget", "manifest"];

        let req_str = |key: &str| -> WidgetPkgResult<String> {
            doc.get_str(secs, key)
                .map(ToString::to_string)
                .ok_or_else(|| WidgetPkgError::Toml {
                    file: "manifest.toml".into(),
                    message: format!("missing required string field `{key}`"),
                })
        };
        let req_u32 = |key: &str| -> WidgetPkgResult<u32> {
            doc.get_u32(secs, key).ok_or_else(|| WidgetPkgError::Toml {
                file: "manifest.toml".into(),
                message: format!("missing required positive integer field `{key}`"),
            })
        };

        let category = match doc.get_str(secs, "category") {
            Some(raw) => WidgetCategory::from_str(raw).map_err(|message| WidgetPkgError::Toml {
                file: "manifest.toml".into(),
                message,
            })?,
            None => WidgetCategory::Clock,
        };

        let mut permissions = Vec::new();
        if let Some(raw_perms) = doc.get_str_array(secs, "permissions") {
            for raw in raw_perms {
                let perm =
                    WidgetPermission::from_str(raw).map_err(|message| WidgetPkgError::Toml {
                        file: "manifest.toml".into(),
                        message,
                    })?;
                if !permissions.contains(&perm) {
                    permissions.push(perm);
                }
            }
        }

        let default_width = req_u32("default_width")?;
        let default_height = req_u32("default_height")?;
        let min_width = doc.get_u32(secs, "min_width").unwrap_or(default_width.min(120));
        let min_height = doc
            .get_u32(secs, "min_height")
            .unwrap_or(default_height.min(80));

        Ok(Self {
            id: req_str("id")?,
            name_vi: req_str("name_vi")?,
            name_en: req_str("name_en")?,
            description_vi: doc
                .get_str(secs, "description_vi")
                .unwrap_or_default()
                .to_string(),
            description_en: doc
                .get_str(secs, "description_en")
                .unwrap_or_default()
                .to_string(),
            category,
            author: req_str("author")?,
            version: req_str("version")?,
            license: doc
                .get_str(secs, "license")
                .unwrap_or("MIT")
                .to_string(),
            default_width,
            default_height,
            min_width,
            min_height,
            legacy_kind: doc
                .get_str(secs, "legacy_kind")
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            legacy_template: doc
                .get_str(secs, "legacy_template")
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            permissions,
        })
    }

    /// Deterministically serializes this manifest to `manifest.toml`.
    pub fn to_toml_string(&self) -> String {
        let mut doc = TomlDocument::new();
        let s = "package";
        doc.set(s, "id", TomlValue::Str(self.id.clone()));
        doc.set(s, "name_vi", TomlValue::Str(self.name_vi.clone()));
        doc.set(s, "name_en", TomlValue::Str(self.name_en.clone()));
        doc.set(
            s,
            "description_vi",
            TomlValue::Str(self.description_vi.clone()),
        );
        doc.set(
            s,
            "description_en",
            TomlValue::Str(self.description_en.clone()),
        );
        doc.set(
            s,
            "category",
            TomlValue::Str(self.category.as_str().to_string()),
        );
        doc.set(s, "author", TomlValue::Str(self.author.clone()));
        doc.set(s, "version", TomlValue::Str(self.version.clone()));
        doc.set(s, "license", TomlValue::Str(self.license.clone()));
        doc.set(s, "default_width", TomlValue::Int(i64::from(self.default_width)));
        doc.set(
            s,
            "default_height",
            TomlValue::Int(i64::from(self.default_height)),
        );
        doc.set(s, "min_width", TomlValue::Int(i64::from(self.min_width)));
        doc.set(s, "min_height", TomlValue::Int(i64::from(self.min_height)));
        if let Some(ref kind) = self.legacy_kind {
            doc.set(s, "legacy_kind", TomlValue::Str(kind.clone()));
        }
        if let Some(ref tpl) = self.legacy_template {
            doc.set(s, "legacy_template", TomlValue::Str(tpl.clone()));
        }
        doc.set(
            s,
            "permissions",
            TomlValue::StrArray(
                self.permissions
                    .iter()
                    .map(|p| p.as_str().to_string())
                    .collect(),
            ),
        );
        doc.to_toml_string()
    }
}

/// Parsed `style.toml` visual design tokens for a declarative widget package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetStyleTokens {
    pub card_style: String,
    pub palette: String,
    pub font_family: String,
    pub mono_font: String,
    pub radius: f32,
    pub border_width: f32,
    pub shadow_alpha: f32,
    pub blur_strength: f32,
    pub density: String,
    pub bg_top: String,
    pub bg_bottom: String,
    pub accent: String,
    pub accent_secondary: String,
    pub text_primary: String,
    pub text_muted: String,
}

impl Default for WidgetStyleTokens {
    fn default() -> Self {
        Self {
            card_style: "frosted_glass".into(),
            palette: "sora_ice".into(),
            font_family: "Segoe UI".into(),
            mono_font: "Cascadia Mono".into(),
            radius: 16.0,
            border_width: 1.0,
            shadow_alpha: 0.28,
            blur_strength: 12.0,
            density: "balanced".into(),
            bg_top: "#161B26D9".into(),
            bg_bottom: "#0F141EE6".into(),
            accent: "#5BC0FF".into(),
            accent_secondary: "#A78BFA".into(),
            text_primary: "#F4F7FC".into(),
            text_muted: "#9BA7BC".into(),
        }
    }
}

impl WidgetStyleTokens {
    /// Parses `style.toml` (supports root-level keys or `[style]` / `[colors]` sections).
    pub fn from_toml_str(input: &str) -> WidgetPkgResult<Self> {
        let doc = TomlDocument::parse(input).map_err(|message| WidgetPkgError::Toml {
            file: "style.toml".into(),
            message,
        })?;
        let secs = &["", "style", "tokens", "colors"];
        let def = Self::default();

        Ok(Self {
            card_style: doc
                .get_str(secs, "card_style")
                .map(ToString::to_string)
                .unwrap_or(def.card_style),
            palette: doc
                .get_str(secs, "palette")
                .map(ToString::to_string)
                .unwrap_or(def.palette),
            font_family: doc
                .get_str(secs, "font_family")
                .map(ToString::to_string)
                .unwrap_or(def.font_family),
            mono_font: doc
                .get_str(secs, "mono_font")
                .map(ToString::to_string)
                .unwrap_or(def.mono_font),
            radius: doc.get_f32(secs, "radius").unwrap_or(def.radius),
            border_width: doc
                .get_f32(secs, "border_width")
                .unwrap_or(def.border_width),
            shadow_alpha: doc
                .get_f32(secs, "shadow_alpha")
                .unwrap_or(def.shadow_alpha),
            blur_strength: doc
                .get_f32(secs, "blur_strength")
                .unwrap_or(def.blur_strength),
            density: doc
                .get_str(secs, "density")
                .map(ToString::to_string)
                .unwrap_or(def.density),
            bg_top: doc
                .get_str(secs, "bg_top")
                .map(ToString::to_string)
                .unwrap_or(def.bg_top),
            bg_bottom: doc
                .get_str(secs, "bg_bottom")
                .map(ToString::to_string)
                .unwrap_or(def.bg_bottom),
            accent: doc
                .get_str(secs, "accent")
                .map(ToString::to_string)
                .unwrap_or(def.accent),
            accent_secondary: doc
                .get_str(secs, "accent_secondary")
                .map(ToString::to_string)
                .unwrap_or(def.accent_secondary),
            text_primary: doc
                .get_str(secs, "text_primary")
                .map(ToString::to_string)
                .unwrap_or(def.text_primary),
            text_muted: doc
                .get_str(secs, "text_muted")
                .map(ToString::to_string)
                .unwrap_or(def.text_muted),
        })
    }

    /// Deterministically serializes these tokens to `style.toml`.
    pub fn to_toml_string(&self) -> String {
        let mut doc = TomlDocument::new();
        let s = "style";
        doc.set(s, "card_style", TomlValue::Str(self.card_style.clone()));
        doc.set(s, "palette", TomlValue::Str(self.palette.clone()));
        doc.set(s, "font_family", TomlValue::Str(self.font_family.clone()));
        doc.set(s, "mono_font", TomlValue::Str(self.mono_font.clone()));
        doc.set(s, "radius", TomlValue::Float(f64::from(self.radius)));
        doc.set(
            s,
            "border_width",
            TomlValue::Float(f64::from(self.border_width)),
        );
        doc.set(
            s,
            "shadow_alpha",
            TomlValue::Float(f64::from(self.shadow_alpha)),
        );
        doc.set(
            s,
            "blur_strength",
            TomlValue::Float(f64::from(self.blur_strength)),
        );
        doc.set(s, "density", TomlValue::Str(self.density.clone()));
        doc.set(s, "bg_top", TomlValue::Str(self.bg_top.clone()));
        doc.set(s, "bg_bottom", TomlValue::Str(self.bg_bottom.clone()));
        doc.set(s, "accent", TomlValue::Str(self.accent.clone()));
        doc.set(
            s,
            "accent_secondary",
            TomlValue::Str(self.accent_secondary.clone()),
        );
        doc.set(
            s,
            "text_primary",
            TomlValue::Str(self.text_primary.clone()),
        );
        doc.set(s, "text_muted", TomlValue::Str(self.text_muted.clone()));
        doc.to_toml_string()
    }
}

/// Visual layer node type in `layout.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    #[default]
    Group,
    Mask,
    Shape,
    Gradient,
    Text,
    Progress,
    Chart,
    Image,
    HitZone,
}

/// Geometric primitive for `LayerKind::Shape`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Rect,
    RoundedRect,
    Ellipse,
    Line,
    Arc,
    Ring,
    Needle,
    TickRing,
}

/// Visual style for `LayerKind::Progress`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressStyle {
    Bar,
    Ring,
    Arc,
    Segmented,
}

/// Visualization style for `LayerKind::Chart`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartStyle {
    Sparkline,
    Bars,
    MirroredWave,
    Radial,
    Orbit,
    Ribbon,
    Skyline,
}

fn default_opacity() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

/// Declarative scene-graph node in `layout.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerNode {
    pub id: String,
    pub kind: LayerKind,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub shape: Option<ShapeKind>,
    #[serde(default)]
    pub radius: Option<f32>,
    #[serde(default)]
    pub fill: Option<String>,
    #[serde(default)]
    pub stroke: Option<String>,
    #[serde(default)]
    pub stroke_width: Option<f32>,
    #[serde(default)]
    pub gradient_start: Option<String>,
    #[serde(default)]
    pub gradient_end: Option<String>,
    #[serde(default)]
    pub gradient_angle: Option<f32>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub font_size: Option<f32>,
    #[serde(default)]
    pub font_weight: Option<u16>,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub align: Option<String>,
    #[serde(default)]
    pub tabular: bool,
    #[serde(default)]
    pub progress_style: Option<ProgressStyle>,
    #[serde(default)]
    pub progress_value: Option<f32>,
    #[serde(default)]
    pub chart_style: Option<ChartStyle>,
    #[serde(default)]
    pub chart_source: Option<String>,
    #[serde(default)]
    pub image_source: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub children: Vec<LayerNode>,
}

impl Default for LayerNode {
    fn default() -> Self {
        Self {
            id: "root".into(),
            kind: LayerKind::Group,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            opacity: 1.0,
            rotation_deg: 0.0,
            visible: true,
            shape: None,
            radius: None,
            fill: None,
            stroke: None,
            stroke_width: None,
            gradient_start: None,
            gradient_end: None,
            gradient_angle: None,
            text: None,
            font_size: None,
            font_weight: None,
            italic: false,
            align: None,
            tabular: false,
            progress_style: None,
            progress_value: None,
            chart_style: None,
            chart_source: None,
            image_source: None,
            action: None,
            children: Vec::new(),
        }
    }
}

/// Configurable user property control kind in `properties.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetPropertyKind {
    Slider,
    Color,
    Dropdown,
    Font,
    Checkbox,
    File,
}

/// User-customizable property definition in `properties.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetPropertyDef {
    pub key: String,
    pub label_vi: String,
    pub label_en: String,
    pub kind: WidgetPropertyKind,
    pub default: serde_json::Value,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub options: Vec<String>,
}

/// Declarative data binding entry in `bindings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetBinding {
    pub target_layer: String,
    pub property: String,
    pub expr: String,
}

/// Animation trigger source in `animations.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationTrigger {
    #[default]
    Time,
    Audio,
    Hover,
    Event,
}

/// Animation easing curve in `animations.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Pulse,
}

/// Declarative property animation in `animations.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WidgetAnimation {
    pub target_layer: String,
    pub property: String,
    pub trigger: AnimationTrigger,
    pub duration_ms: u32,
    #[serde(default)]
    pub easing: AnimationEasing,
    pub from: serde_json::Value,
    pub to: serde_json::Value,
    #[serde(default)]
    pub repeat: bool,
}

/// Fully parsed and validated declarative widget package.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetPackage {
    pub manifest: WidgetManifest,
    pub style: WidgetStyleTokens,
    pub layout: LayerNode,
    pub properties: Vec<WidgetPropertyDef>,
    pub bindings: Vec<WidgetBinding>,
    pub animations: Vec<WidgetAnimation>,
    pub source_dir: Option<PathBuf>,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub preview_png: Option<Vec<u8>>,
    pub blake3_hex: String,
    pub signed: bool,
    pub warnings: Vec<String>,
    pub is_builtin: bool,
}

impl WidgetPackage {
    /// Builds a lightweight, IPC/CLI-friendly summary of this package.
    pub fn summary(&self) -> WidgetPackageSummary {
        WidgetPackageSummary {
            id: self.manifest.id.clone(),
            name_vi: self.manifest.name_vi.clone(),
            name_en: self.manifest.name_en.clone(),
            description_vi: self.manifest.description_vi.clone(),
            description_en: self.manifest.description_en.clone(),
            category: self.manifest.category,
            author: self.manifest.author.clone(),
            version: self.manifest.version.clone(),
            default_width: self.manifest.default_width,
            default_height: self.manifest.default_height,
            legacy_kind: self.manifest.legacy_kind.clone(),
            legacy_template: self.manifest.legacy_template.clone(),
            permissions: self.manifest.permissions.clone(),
            blake3_hex: self.blake3_hex.clone(),
            signed: self.signed,
            is_builtin: self.is_builtin,
            has_preview: self.preview_png.is_some(),
            source_dir: self.source_dir.clone(),
            warnings: self.warnings.clone(),
        }
    }
}

/// Lightweight widget package summary for IPC responses and CLI `--json` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetPackageSummary {
    pub id: String,
    pub name_vi: String,
    pub name_en: String,
    #[serde(default)]
    pub description_vi: String,
    #[serde(default)]
    pub description_en: String,
    pub category: WidgetCategory,
    pub author: String,
    pub version: String,
    pub default_width: u32,
    pub default_height: u32,
    #[serde(default)]
    pub legacy_kind: Option<String>,
    #[serde(default)]
    pub legacy_template: Option<String>,
    #[serde(default)]
    pub permissions: Vec<WidgetPermission>,
    pub blake3_hex: String,
    pub signed: bool,
    pub is_builtin: bool,
    #[serde(default)]
    pub has_preview: bool,
    #[serde(default)]
    pub source_dir: Option<PathBuf>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Result returned after installing a `.soraw` / `.auraw` widget package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetPackageInstallResult {
    pub package: WidgetPackageSummary,
    pub installed_dir: PathBuf,
    pub replaced_existing: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}
