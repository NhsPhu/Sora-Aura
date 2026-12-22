use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{CoreError, utc_now_rfc3339};

// ============================================================================
// 1. Wallpapers, Tags, Properties & Playback Overrides
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperKind {
    Video,
    WgslShader,
    AnimatedImage,
    StaticImage,
}

impl WallpaperKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::WgslShader => "wgsl_shader",
            Self::AnimatedImage => "animated_image",
            Self::StaticImage => "static_image",
        }
    }

    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::WgslShader => "Shader",
            Self::AnimatedImage => "Animated",
            Self::StaticImage => "Image",
        }
    }
}

impl fmt::Display for WallpaperKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WallpaperKind {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "video" => Ok(Self::Video),
            "wgsl_shader" => Ok(Self::WgslShader),
            "animated_image" => Ok(Self::AnimatedImage),
            "static_image" => Ok(Self::StaticImage),
            other => Err(CoreError::InvalidInput(format!(
                "unknown wallpaper kind: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSource {
    LocalFile,
    WeProjectJson,
    Bundled,
}

impl ImportSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalFile => "local_file",
            Self::WeProjectJson => "we_project_json",
            Self::Bundled => "bundled",
        }
    }
}

impl FromStr for ImportSource {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "local_file" => Ok(Self::LocalFile),
            "we_project_json" => Ok(Self::WeProjectJson),
            "bundled" => Ok(Self::Bundled),
            other => Err(CoreError::InvalidInput(format!(
                "unknown import_source: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatStatus {
    #[default]
    Supported,
    Partial,
    Unsupported,
}

impl CompatStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Partial => "partial",
            Self::Unsupported => "unsupported",
        }
    }
}

impl FromStr for CompatStatus {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "supported" => Ok(Self::Supported),
            "partial" => Ok(Self::Partial),
            "unsupported" => Ok(Self::Unsupported),
            other => Err(CoreError::InvalidInput(format!(
                "unknown compat_status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wallpaper {
    pub id: String,
    pub title: String,
    pub kind: WallpaperKind,
    pub source_path: String,
    pub entry_file: String,
    pub preview_path: Option<String>,
    pub thumbnail_cache_key: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: Option<f32>,
    pub duration_ms: Option<u64>,
    pub file_size_bytes: u64,
    pub has_audio: bool,
    pub supports_audio_fft: bool,
    pub is_favorite: bool,
    pub import_source: ImportSource,
    pub compat_status: CompatStatus,
    pub compat_note: Option<String>,
    pub we_workshop_id: Option<String>,
    pub is_missing: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperTag {
    pub wallpaper_id: String,
    pub tag: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Color,
    Slider,
    Bool,
    Combo,
    Text,
    File,
}

impl PropertyType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Slider => "slider",
            Self::Bool => "bool",
            Self::Combo => "combo",
            Self::Text => "text",
            Self::File => "file",
        }
    }
}

impl FromStr for PropertyType {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "color" => Ok(Self::Color),
            "slider" => Ok(Self::Slider),
            "bool" => Ok(Self::Bool),
            "combo" => Ok(Self::Combo),
            "text" => Ok(Self::Text),
            "file" => Ok(Self::File),
            other => Err(CoreError::InvalidInput(format!(
                "unknown property type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallpaperProperty {
    pub wallpaper_id: String,
    pub prop_key: String,
    pub prop_type: PropertyType,
    pub label: String,
    pub sort_order: i32,
    pub default_value: serde_json::Value,
    pub constraints: serde_json::Value,
    pub current_value: serde_json::Value,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    #[default]
    Cover,
    Contain,
    Stretch,
    Center,
}

impl Alignment {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
            Self::Stretch => "stretch",
            Self::Center => "center",
        }
    }
}

impl FromStr for Alignment {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "cover" => Ok(Self::Cover),
            "contain" => Ok(Self::Contain),
            "stretch" => Ok(Self::Stretch),
            "center" => Ok(Self::Center),
            other => Err(CoreError::InvalidInput(format!(
                "unknown alignment: {other}"
            ))),
        }
    }
}

/// Default Signal Teal (`#2DD4BF`) normalized to `0..1` RGB.
pub const DEFAULT_SCHEME_COLOR_RGB: [f32; 3] = [0.176, 0.831, 0.749];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackOverride {
    pub wallpaper_id: String,
    pub alignment: Alignment,
    pub position_x: f32,
    pub position_y: f32,
    pub playback_rate: f32,
    pub volume: u8,
    pub muted: bool,
    pub audio_reactivity_gain: f32,
    pub scheme_color_rgb: [f32; 3],
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub hue_deg: f32,
    pub updated_at: String,
}

impl Default for PlaybackOverride {
    fn default() -> Self {
        Self::default_for(String::new())
    }
}

impl PlaybackOverride {
    pub fn default_for(wallpaper_id: impl Into<String>) -> Self {
        Self {
            wallpaper_id: wallpaper_id.into(),
            alignment: Alignment::Cover,
            position_x: 0.0,
            position_y: 0.0,
            playback_rate: 1.0,
            volume: 50,
            muted: false,
            audio_reactivity_gain: 1.0,
            scheme_color_rgb: DEFAULT_SCHEME_COLOR_RGB,
            brightness: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            hue_deg: 0.0,
            updated_at: utc_now_rfc3339(),
        }
    }

    /// Clamps numeric fields to valid schema bounds.
    pub fn clamped(mut self) -> Self {
        self.position_x = self.position_x.clamp(-1.0, 1.0);
        self.position_y = self.position_y.clamp(-1.0, 1.0);
        self.playback_rate = self.playback_rate.clamp(0.25, 2.0);
        self.volume = self.volume.min(100);
        self.audio_reactivity_gain = self.audio_reactivity_gain.clamp(0.0, 4.0);
        for c in &mut self.scheme_color_rgb {
            *c = c.clamp(0.0, 1.0);
        }
        self.brightness = self.brightness.clamp(0.2, 2.0);
        self.contrast = self.contrast.clamp(0.2, 2.0);
        self.saturation = self.saturation.clamp(0.0, 2.0);
        self.hue_deg = self.hue_deg.clamp(-180.0, 180.0);
        self
    }
}

// ============================================================================
// 2. Playlists & Scheduling
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistTriggerMode {
    #[default]
    Timer,
    TimeOfDay,
    Login,
    OnPause,
}

impl PlaylistTriggerMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::TimeOfDay => "time_of_day",
            Self::Login => "login",
            Self::OnPause => "on_pause",
        }
    }
}

impl FromStr for PlaylistTriggerMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "timer" => Ok(Self::Timer),
            "time_of_day" => Ok(Self::TimeOfDay),
            "login" => Ok(Self::Login),
            "on_pause" => Ok(Self::OnPause),
            other => Err(CoreError::InvalidInput(format!(
                "unknown playlist trigger_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistOrderMode {
    #[default]
    Sequential,
    Random,
}

impl PlaylistOrderMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sequential => "sequential",
            Self::Random => "random",
        }
    }
}

impl FromStr for PlaylistOrderMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "sequential" => Ok(Self::Sequential),
            "random" => Ok(Self::Random),
            other => Err(CoreError::InvalidInput(format!(
                "unknown playlist order_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionMode {
    None,
    #[default]
    Fade,
}

impl TransitionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
        }
    }
}

impl FromStr for TransitionMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "none" => Ok(Self::None),
            "fade" => Ok(Self::Fade),
            other => Err(CoreError::InvalidInput(format!(
                "unknown transition_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub playlist_id: String,
    pub sort_index: u32,
    pub wallpaper_id: String,
    pub schedule_time_hhmm: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub trigger_mode: PlaylistTriggerMode,
    pub interval_seconds: u32,
    pub order_mode: PlaylistOrderMode,
    pub transition_mode: TransitionMode,
    pub transition_ms: u32,
    pub pause_timer_on_fullscreen: bool,
    pub update_windows_accent: bool,
    #[serde(default)]
    pub entries: Vec<PlaylistEntry>,
    pub created_at: String,
    pub updated_at: String,
}

impl Default for Playlist {
    fn default() -> Self {
        let now = utc_now_rfc3339();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Playlist".to_string(),
            trigger_mode: PlaylistTriggerMode::Timer,
            interval_seconds: 900,
            order_mode: PlaylistOrderMode::Sequential,
            transition_mode: TransitionMode::Fade,
            transition_ms: 600,
            pause_timer_on_fullscreen: true,
            update_windows_accent: false,
            entries: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }
}

// ============================================================================
// 3. Multi-Monitor Topology, Assignments & Display Profiles
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    #[default]
    PerDisplay,
    Span,
    Clone,
}

impl LayoutMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PerDisplay => "per_display",
            Self::Span => "span",
            Self::Clone => "clone",
        }
    }
}

impl FromStr for LayoutMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "per_display" => Ok(Self::PerDisplay),
            "span" => Ok(Self::Span),
            "clone" => Ok(Self::Clone),
            other => Err(CoreError::InvalidInput(format!(
                "unknown layout_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorIdMode {
    #[default]
    DevicePath,
    Layout,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub monitor_key: String,
    pub layout_key: String,
    pub friendly_name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: u32,
    pub work_height: u32,
    pub dpi_scale: f32,
    pub refresh_hz: u32,
    pub is_primary: bool,
    pub adapter_luid: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MonitorAssignment {
    pub monitor_key: String,
    pub wallpaper_id: Option<String>,
    pub playlist_id: Option<String>,
    pub muted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayProfile {
    pub id: String,
    pub name: String,
    pub layout_mode: LayoutMode,
    pub assignments: BTreeMap<String, MonitorAssignment>,
    pub created_at: String,
    pub updated_at: String,
}

// ============================================================================
// 4. Performance Rules, Per-App Rules & Global Hotkeys
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseAction {
    #[default]
    KeepRunning,
    Mute,
    Pause,
    StopFreeMemory,
    LoadProfile,
}

impl PauseAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KeepRunning => "keep_running",
            Self::Mute => "mute",
            Self::Pause => "pause",
            Self::StopFreeMemory => "stop_free_memory",
            Self::LoadProfile => "load_profile",
        }
    }

    /// Precedence rank among playback actions (`StopFreeMemory > Pause > Mute > KeepRunning`).
    pub const fn strength(self) -> u8 {
        match self {
            Self::KeepRunning => 0,
            Self::Mute => 1,
            Self::Pause => 2,
            Self::StopFreeMemory => 3,
            Self::LoadProfile => 4,
        }
    }

    /// Returns the stronger playback action between `self` and `other`.
    pub const fn max_severity(self, other: Self) -> Self {
        if self.strength() >= other.strength() {
            self
        } else {
            other
        }
    }
}

impl FromStr for PauseAction {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "keep_running" => Ok(Self::KeepRunning),
            "mute" => Ok(Self::Mute),
            "pause" => Ok(Self::Pause),
            "stop_free_memory" => Ok(Self::StopFreeMemory),
            "load_profile" => Ok(Self::LoadProfile),
            other => Err(CoreError::InvalidInput(format!(
                "unknown pause action: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceRules {
    pub on_other_app_focused: PauseAction,
    pub on_other_app_maximized: PauseAction,
    pub on_other_app_fullscreen: PauseAction,
    pub on_other_app_audio: PauseAction,
    pub on_battery: PauseAction,
    pub on_sleep_or_lock: PauseAction,
    pub per_monitor_pause: bool,
    pub fps_cap: u32,
    pub hw_video_decode: bool,
    pub shader_render_scale: f32,
    pub msaa_samples: u8,
    pub pause_on_rdp: bool,
}

impl Default for PerformanceRules {
    fn default() -> Self {
        Self::balanced()
    }
}

impl PerformanceRules {
    pub const fn balanced() -> Self {
        Self {
            on_other_app_focused: PauseAction::Pause,
            on_other_app_maximized: PauseAction::Pause,
            on_other_app_fullscreen: PauseAction::Pause,
            on_other_app_audio: PauseAction::Mute,
            on_battery: PauseAction::Pause,
            on_sleep_or_lock: PauseAction::StopFreeMemory,
            per_monitor_pause: true,
            fps_cap: 30,
            hw_video_decode: true,
            shader_render_scale: 1.0,
            msaa_samples: 1,
            pause_on_rdp: true,
        }
    }

    pub const fn gaming_zero_impact() -> Self {
        Self {
            on_other_app_focused: PauseAction::KeepRunning,
            on_other_app_maximized: PauseAction::Pause,
            on_other_app_fullscreen: PauseAction::StopFreeMemory,
            on_other_app_audio: PauseAction::Mute,
            on_battery: PauseAction::StopFreeMemory,
            on_sleep_or_lock: PauseAction::StopFreeMemory,
            per_monitor_pause: true,
            fps_cap: 30,
            hw_video_decode: true,
            shader_render_scale: 0.75,
            msaa_samples: 1,
            pause_on_rdp: true,
        }
    }

    pub const fn battery_saver() -> Self {
        Self {
            on_other_app_focused: PauseAction::KeepRunning,
            on_other_app_maximized: PauseAction::StopFreeMemory,
            on_other_app_fullscreen: PauseAction::StopFreeMemory,
            on_other_app_audio: PauseAction::Mute,
            on_battery: PauseAction::StopFreeMemory,
            on_sleep_or_lock: PauseAction::StopFreeMemory,
            per_monitor_pause: true,
            fps_cap: 20,
            hw_video_decode: true,
            shader_render_scale: 0.75,
            msaa_samples: 1,
            pause_on_rdp: true,
        }
    }

    pub fn clamped(mut self) -> Self {
        self.fps_cap = self.fps_cap.clamp(10, 144);
        self.shader_render_scale = self.shader_render_scale.clamp(0.5, 1.0);
        self.msaa_samples = match self.msaa_samples {
            1 | 2 | 4 => self.msaa_samples,
            _ => 1,
        };
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppRuleCondition {
    Running,
    Focused,
    Maximized,
    Fullscreen,
    PlayingAudio,
}

impl AppRuleCondition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Focused => "focused",
            Self::Maximized => "maximized",
            Self::Fullscreen => "fullscreen",
            Self::PlayingAudio => "playing_audio",
        }
    }
}

impl FromStr for AppRuleCondition {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "running" => Ok(Self::Running),
            "focused" => Ok(Self::Focused),
            "maximized" => Ok(Self::Maximized),
            "fullscreen" => Ok(Self::Fullscreen),
            "playing_audio" => Ok(Self::PlayingAudio),
            other => Err(CoreError::InvalidInput(format!(
                "unknown app_rule condition: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    pub id: String,
    pub process_name: String,
    pub condition: AppRuleCondition,
    pub action: PauseAction,
    pub target_profile_id: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    TogglePause,
    ToggleMute,
    NextWallpaper,
    ToggleDesktopIcons,
    LoadProfile,
}

impl HotkeyAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TogglePause => "toggle_pause",
            Self::ToggleMute => "toggle_mute",
            Self::NextWallpaper => "next_wallpaper",
            Self::ToggleDesktopIcons => "toggle_desktop_icons",
            Self::LoadProfile => "load_profile",
        }
    }
}

impl FromStr for HotkeyAction {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "toggle_pause" => Ok(Self::TogglePause),
            "toggle_mute" => Ok(Self::ToggleMute),
            "next_wallpaper" => Ok(Self::NextWallpaper),
            "toggle_desktop_icons" => Ok(Self::ToggleDesktopIcons),
            "load_profile" => Ok(Self::LoadProfile),
            other => Err(CoreError::InvalidInput(format!(
                "unknown hotkey action: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub id: String,
    pub action: HotkeyAction,
    pub modifiers_mask: u32,
    pub virtual_key: u32,
    pub target_id: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

// ============================================================================
// 5. Global Application Settings & Persisted Config Snapshot
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuPreference {
    #[default]
    AutoLowPower,
    HighPerformance,
    AdapterLuid(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    #[default]
    Vietnamese,
    English,
}

impl UiLanguage {
    pub const ALL: [Self; 2] = [Self::Vietnamese, Self::English];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vietnamese => "vi",
            Self::English => "en",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Vietnamese => "Tiếng Việt",
            Self::English => "English",
        }
    }
}

impl fmt::Display for UiLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UiLanguage {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "vi" | "vietnamese" | "vi-vn" | "vi_vn" => Ok(Self::Vietnamese),
            "en" | "english" | "en-us" | "en_us" => Ok(Self::English),
            other => Err(CoreError::InvalidInput(format!(
                "unknown ui_language `{other}` (expected: vi, vietnamese, en, english)"
            ))),
        }
    }
}

/// Validates and normalizes a GitHub repository slug (`owner/repo` or `https://github.com/owner/repo[.git]`).
///
/// Strictly enforces `[A-Za-z0-9._-]+/[A-Za-z0-9._-]+` and rejects `.`/`..` path segments
/// to prevent URL or path injection.
pub fn normalize_repo_slug(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }

    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "http://www.github.com/",
        "github.com/",
        "www.github.com/",
    ] {
        if let Some(rest) = strip_ascii_prefix_ignore_case(s, prefix) {
            s = rest;
            break;
        }
    }

    s = s.trim_end_matches('/');
    if let Some(without_git) = strip_ascii_suffix_ignore_case(s, ".git") {
        s = without_git;
    }

    let mut parts = s.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    if !is_valid_github_slug_segment(owner) || !is_valid_github_slug_segment(repo) {
        return None;
    }

    Some(format!("{owner}/{repo}"))
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let start = s.len().checked_sub(suffix.len())?;
    let tail = s.get(start..)?;
    if tail.eq_ignore_ascii_case(suffix) {
        Some(&s[..start])
    } else {
        None
    }
}

fn is_valid_github_slug_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 100
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheckStatus {
    #[default]
    UpToDate,
    UpdateAvailable,
    NotConfigured,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateCheckResult {
    pub status: UpdateCheckStatus,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_name: Option<String>,
    pub release_notes: Option<String>,
    pub html_url: Option<String>,
    pub published_at: Option<String>,
    pub message: String,
}

/// Default GitHub repository slug (`owner/repo`) for opt-in Release update checks.
pub const DEFAULT_UPDATE_REPO_SLUG: &str = "NhsPhu/Sora-Aura";

/// Current `settings.json` schema version. Older files are backed up before migration.
pub const CURRENT_CONFIG_SCHEMA_VERSION: u32 = 2;

const fn default_legacy_schema_version() -> u32 {
    1
}

fn default_update_repo_slug() -> String {
    DEFAULT_UPDATE_REPO_SLUG.to_string()
}

const fn default_auto_check_updates() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub autostart_enabled: bool,
    pub launch_minimized: bool,
    pub safe_mode_recovery: bool,
    pub monitor_id_mode: MonitorIdMode,
    pub ui_theme: ThemeMode,
    #[serde(default)]
    pub ui_language: UiLanguage,
    #[serde(default = "default_update_repo_slug")]
    pub update_repo_slug: String,
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    pub gpu_preference: GpuPreference,
    pub hdr_opt_in: bool,
    pub sync_windows_accent: bool,
    pub global_audio_enabled: bool,
    pub global_muted: bool,
    pub audio_loopback_device_id: Option<String>,
    pub library_dirs: Vec<String>,
    pub thumbnail_cache_max_mb: u32,
    pub recent_wallpaper_ids: Vec<String>,
    pub onboarding_completed: bool,
    #[serde(default)]
    pub taskbar: TaskbarSettings,
    #[serde(default)]
    pub taskbar_widget: TaskbarWidgetSettings,
    #[serde(default)]
    pub desktop_widgets: DesktopWidgetsSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autostart_enabled: false,
            launch_minimized: true,
            safe_mode_recovery: true,
            monitor_id_mode: MonitorIdMode::DevicePath,
            ui_theme: ThemeMode::Dark,
            ui_language: UiLanguage::Vietnamese,
            update_repo_slug: default_update_repo_slug(),
            auto_check_updates: true,
            gpu_preference: GpuPreference::AutoLowPower,
            hdr_opt_in: false,
            sync_windows_accent: false,
            global_audio_enabled: true,
            global_muted: false,
            audio_loopback_device_id: None,
            library_dirs: Vec::new(),
            thumbnail_cache_max_mb: 256,
            recent_wallpaper_ids: Vec::new(),
            onboarding_completed: false,
            taskbar: TaskbarSettings::default(),
            taskbar_widget: TaskbarWidgetSettings::default(),
            desktop_widgets: DesktopWidgetsSettings::default(),
        }
    }
}

// ============================================================================
// 5b. Taskbar Styler & Telemetry Utility Widget Models
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarStyle {
    #[default]
    Normal,
    Clear,
    Blur,
    Acrylic,
    Opaque,
}

impl TaskbarStyle {
    pub const ALL: [Self; 5] = [
        Self::Normal,
        Self::Clear,
        Self::Blur,
        Self::Acrylic,
        Self::Opaque,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Clear => "clear",
            Self::Blur => "blur",
            Self::Acrylic => "acrylic",
            Self::Opaque => "opaque",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Clear => "Clear",
            Self::Blur => "Blur",
            Self::Acrylic => "Acrylic",
            Self::Opaque => "Opaque",
        }
    }
}

impl fmt::Display for TaskbarStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskbarStyle {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "stock" | "default" => Ok(Self::Normal),
            "clear" | "transparent" => Ok(Self::Clear),
            "blur" => Ok(Self::Blur),
            "acrylic" => Ok(Self::Acrylic),
            "opaque" | "tinted" | "solid" => Ok(Self::Opaque),
            other => Err(CoreError::InvalidInput(format!(
                "unknown taskbar style `{other}` (expected: normal, clear, blur, acrylic, opaque)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarRuleAppearance {
    pub style: TaskbarStyle,
    /// `[R, G, B, A]` tint color (`0..=255`). Converted to Win32 `0xAABBGGRR` at apply time.
    pub color_rgba: [u8; 4],
    /// Whether to keep the subtle 1px top border line (effective on Win10 / Win11 Mixed).
    pub show_border_line: bool,
}

impl Default for TaskbarRuleAppearance {
    fn default() -> Self {
        Self {
            style: TaskbarStyle::Clear,
            color_rgba: [17, 18, 21, 0],
            show_border_line: false,
        }
    }
}

impl TaskbarRuleAppearance {
    pub const fn new(style: TaskbarStyle, color_rgba: [u8; 4], show_border_line: bool) -> Self {
        Self {
            style,
            color_rgba,
            show_border_line,
        }
    }

    /// Sanitizes appearance fields for safe DWM application (e.g. Acrylic requires alpha >= 1).
    pub const fn clamped(mut self) -> Self {
        if matches!(self.style, TaskbarStyle::Acrylic) && self.color_rgba[3] == 0 {
            self.color_rgba[3] = 1;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarDynamicRules {
    pub on_maximized: Option<TaskbarRuleAppearance>,
    pub on_start_open: Option<TaskbarRuleAppearance>,
    pub on_battery: Option<TaskbarRuleAppearance>,
    pub restore_on_fullscreen: bool,
}

impl Default for TaskbarDynamicRules {
    fn default() -> Self {
        Self {
            on_maximized: None,
            on_start_open: Some(TaskbarRuleAppearance {
                style: TaskbarStyle::Acrylic,
                color_rgba: [17, 18, 21, 210],
                show_border_line: false,
            }),
            on_battery: None,
            restore_on_fullscreen: true,
        }
    }
}

impl TaskbarDynamicRules {
    pub fn clamped(mut self) -> Self {
        self.on_maximized = self.on_maximized.map(TaskbarRuleAppearance::clamped);
        self.on_start_open = self.on_start_open.map(TaskbarRuleAppearance::clamped);
        self.on_battery = self.on_battery.map(TaskbarRuleAppearance::clamped);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarSettings {
    pub enabled: bool,
    pub desktop: TaskbarRuleAppearance,
    pub rules: TaskbarDynamicRules,
    pub apply_all_monitors: bool,
    /// Opt-in experimental Win11 XAML Diagnostics TAP (`sora_taskbar_tap.dll`). Defaults OFF.
    #[serde(default)]
    pub experimental_tap_enabled: bool,
    /// Automatic safety kill-switch tripped when Explorer restarts >= 2 times within 10 minutes.
    #[serde(default)]
    pub tap_kill_switch_tripped: bool,
    /// Recent Explorer restart timestamps (Unix seconds) used to evaluate the TAP kill-switch.
    #[serde(default)]
    pub tap_explorer_crash_timestamps: Vec<i64>,
}

impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            desktop: TaskbarRuleAppearance::default(),
            rules: TaskbarDynamicRules::default(),
            apply_all_monitors: true,
            experimental_tap_enabled: false,
            tap_kill_switch_tripped: false,
            tap_explorer_crash_timestamps: Vec::new(),
        }
    }
}

impl TaskbarSettings {
    pub fn clamped(mut self) -> Self {
        self.desktop = self.desktop.clamped();
        self.rules = self.rules.clamped();
        self
    }

    /// Repairs the dead-end state where `enabled == true` while `desktop.style == Normal`
    /// (for example, after a legacy "Restore default" followed by toggling the switch back on).
    pub fn heal_enabled_normal_trap(&mut self) -> bool {
        if self.enabled && self.desktop.style == TaskbarStyle::Normal {
            self.desktop.style = TaskbarStyle::Clear;
            self.desktop.color_rgba[3] = 0;
            if self
                .rules
                .on_maximized
                .is_some_and(|r| r.style == TaskbarStyle::Normal)
            {
                self.rules.on_maximized = None;
            }
            true
        } else {
            false
        }
    }

    /// Activates taskbar styling cleanly, upgrading `Normal` to `Clear` and optionally enabling
    /// Win11 XAML TAP on first activation when the safety kill-switch has not tripped.
    pub fn activate(&mut self, auto_enable_tap: bool) {
        self.enabled = true;
        let _ = self.heal_enabled_normal_trap();
        if auto_enable_tap && !self.tap_kill_switch_tripped {
            self.experimental_tap_enabled = true;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarWidgetAnchor {
    #[default]
    Auto,
    Left,
    Right,
}

impl TaskbarWidgetAnchor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

impl fmt::Display for TaskbarWidgetAnchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskbarWidgetAnchor {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            other => Err(CoreError::InvalidInput(format!(
                "unknown taskbar widget anchor `{other}` (expected: auto, left, right)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarWidgetStyle {
    #[default]
    GlassPill,
    MinimalFloating,
}

impl TaskbarWidgetStyle {
    pub const ALL: [Self; 2] = [Self::GlassPill, Self::MinimalFloating];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GlassPill => "glass_pill",
            Self::MinimalFloating => "minimal_floating",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::GlassPill => "Glass Pill",
            Self::MinimalFloating => "Minimal Floating",
        }
    }
}

impl fmt::Display for TaskbarWidgetStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskbarWidgetStyle {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "glass_pill" | "glass-pill" | "glass" | "pill" => Ok(Self::GlassPill),
            "minimal_floating" | "minimal-floating" | "minimal" | "floating" => {
                Ok(Self::MinimalFloating)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown taskbar widget style `{other}` (expected: glass_pill, minimal_floating)"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarWidgetSettings {
    pub enabled: bool,
    pub anchor: TaskbarWidgetAnchor,
    #[serde(default)]
    pub style: TaskbarWidgetStyle,
    pub offset_x_px: i32,
    pub compact: bool,
    pub show_cpu: bool,
    pub show_ram: bool,
    pub show_network: bool,
    pub show_vram_fps: bool,
    pub show_battery: bool,
    pub show_controls: bool,
    pub hide_in_fullscreen: bool,
    pub opacity: u8,
}

impl Default for TaskbarWidgetSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            anchor: TaskbarWidgetAnchor::Auto,
            style: TaskbarWidgetStyle::GlassPill,
            offset_x_px: 0,
            compact: false,
            show_cpu: true,
            show_ram: true,
            show_network: true,
            show_vram_fps: true,
            show_battery: false,
            show_controls: true,
            hide_in_fullscreen: true,
            opacity: 215,
        }
    }
}

impl TaskbarWidgetSettings {
    pub fn clamped(mut self) -> Self {
        self.offset_x_px = self.offset_x_px.clamp(-600, 600);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarArchitecture {
    #[default]
    Unknown,
    Classic,
    Mixed,
    Xaml,
}

impl TaskbarArchitecture {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Classic => "classic",
            Self::Mixed => "mixed",
            Self::Xaml => "xaml",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Unknown => "Unknown",
            Self::Classic => "Win10 Classic",
            Self::Mixed => "Win11 Mixed",
            Self::Xaml => "Win11 XAML (Safe Out-of-Process)",
        }
    }
}

impl fmt::Display for TaskbarArchitecture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskbarArchitecture {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "unknown" => Ok(Self::Unknown),
            "classic" => Ok(Self::Classic),
            "mixed" => Ok(Self::Mixed),
            "xaml" => Ok(Self::Xaml),
            other => Err(CoreError::InvalidInput(format!(
                "unknown taskbar architecture `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarRuntimeStatus {
    pub architecture: TaskbarArchitecture,
    pub active_style: TaskbarStyle,
    pub styled_taskbar_count: usize,
    #[serde(default)]
    pub tap_active: bool,
    #[serde(default)]
    pub tap_build_supported: bool,
    #[serde(default)]
    pub tap_kill_switch_tripped: bool,
    #[serde(default)]
    pub tap_warning: Option<String>,
    pub widget_visible: bool,
    pub widget_hidden_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemMetricsSnapshot {
    pub cpu_percent: f32,
    pub ram_percent: u8,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub net_down_bps: u64,
    pub net_up_bps: u64,
    #[serde(default)]
    pub net_session_rx_bytes: u64,
    #[serde(default)]
    pub net_session_tx_bytes: u64,
    pub battery_percent: Option<u8>,
    #[serde(default)]
    pub battery_life_secs: Option<u32>,
    #[serde(default)]
    pub battery_charging: bool,
    pub on_ac_power: bool,
}

// ============================================================================
// 5c. Desktop Widgets Suite Models (7 Independent Floating Desktop Widgets)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopWidgetKind {
    Music,
    ClockCalendar,
    Weather,
    SystemMonitor,
    AudioVisualizer,
    NetworkBattery,
    CountdownTimer,
}

impl DesktopWidgetKind {
    pub const ALL: [Self; 7] = [
        Self::Music,
        Self::ClockCalendar,
        Self::Weather,
        Self::SystemMonitor,
        Self::AudioVisualizer,
        Self::NetworkBattery,
        Self::CountdownTimer,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Music => "music",
            Self::ClockCalendar => "clock_calendar",
            Self::Weather => "weather",
            Self::SystemMonitor => "system_monitor",
            Self::AudioVisualizer => "audio_visualizer",
            Self::NetworkBattery => "network_battery",
            Self::CountdownTimer => "countdown_timer",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Music => "Music Now Playing",
            Self::ClockCalendar => "Clock & Calendar",
            Self::Weather => "Weather",
            Self::SystemMonitor => "System Monitor",
            Self::AudioVisualizer => "Audio Visualizer",
            Self::NetworkBattery => "Network & Battery",
            Self::CountdownTimer => "Countdown / Pomodoro",
        }
    }

    /// Clean non-overlapping default desktop position `(x_px, y_px)` relative to the target
    /// monitor's work area origin so enabling multiple widgets lays them out neatly.
    pub const fn default_position_for_index(self) -> (i32, i32) {
        match self {
            Self::ClockCalendar => (36, 36),
            Self::Weather => (36, 260),
            Self::CountdownTimer => (36, 480),
            Self::Music => (360, 36),
            Self::AudioVisualizer => (360, 196),
            Self::SystemMonitor => (720, 36),
            Self::NetworkBattery => (720, 260),
        }
    }
}

impl fmt::Display for DesktopWidgetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DesktopWidgetKind {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "music" | "media" | "now_playing" => Ok(Self::Music),
            "clock_calendar" | "clock-calendar" | "clock" | "calendar" => Ok(Self::ClockCalendar),
            "weather" => Ok(Self::Weather),
            "system_monitor" | "system-monitor" | "sysmon" | "system" => Ok(Self::SystemMonitor),
            "audio_visualizer" | "audio-visualizer" | "visualizer" | "audio" => {
                Ok(Self::AudioVisualizer)
            }
            "network_battery" | "network-battery" | "network" | "battery" => {
                Ok(Self::NetworkBattery)
            }
            "countdown_timer" | "countdown-timer" | "timer" | "pomodoro" | "countdown" => {
                Ok(Self::CountdownTimer)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown desktop widget kind `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopWidgetStyle {
    #[default]
    ObsidianGlass,
    MinimalFloating,
    LiquidAurora,
    CyberHud,
    NeonOutline,
}

impl DesktopWidgetStyle {
    pub const ALL: [Self; 5] = [
        Self::ObsidianGlass,
        Self::MinimalFloating,
        Self::LiquidAurora,
        Self::CyberHud,
        Self::NeonOutline,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ObsidianGlass => "obsidian_glass",
            Self::MinimalFloating => "minimal_floating",
            Self::LiquidAurora => "liquid_aurora",
            Self::CyberHud => "cyber_hud",
            Self::NeonOutline => "neon_outline",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::ObsidianGlass => "Obsidian Glass",
            Self::MinimalFloating => "Minimal Floating",
            Self::LiquidAurora => "Liquid Aurora",
            Self::CyberHud => "Cyber HUD",
            Self::NeonOutline => "Neon Outline",
        }
    }
}

impl fmt::Display for DesktopWidgetStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DesktopWidgetStyle {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "obsidian_glass" | "obsidian-glass" | "glass" | "obsidian" => Ok(Self::ObsidianGlass),
            "minimal_floating" | "minimal-floating" | "minimal" | "floating" => {
                Ok(Self::MinimalFloating)
            }
            "liquid_aurora" | "liquid-aurora" | "liquid" | "aurora" => Ok(Self::LiquidAurora),
            "cyber_hud" | "cyber-hud" | "cyber" | "hud" => Ok(Self::CyberHud),
            "neon_outline" | "neon-outline" | "neon" | "outline" => Ok(Self::NeonOutline),
            other => Err(CoreError::InvalidInput(format!(
                "unknown desktop widget style `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetAccentTheme {
    #[default]
    AuraIce,
    CyberViolet,
    EmeraldPulse,
    SolarAmber,
    CrimsonRose,
    MonochromeFrost,
}

impl WidgetAccentTheme {
    pub const ALL: [Self; 6] = [
        Self::AuraIce,
        Self::CyberViolet,
        Self::EmeraldPulse,
        Self::SolarAmber,
        Self::CrimsonRose,
        Self::MonochromeFrost,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuraIce => "aura_ice",
            Self::CyberViolet => "cyber_violet",
            Self::EmeraldPulse => "emerald_pulse",
            Self::SolarAmber => "solar_amber",
            Self::CrimsonRose => "crimson_rose",
            Self::MonochromeFrost => "monochrome_frost",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::AuraIce => "Aura Ice",
            Self::CyberViolet => "Cyber Violet",
            Self::EmeraldPulse => "Emerald Pulse",
            Self::SolarAmber => "Solar Amber",
            Self::CrimsonRose => "Crimson Rose",
            Self::MonochromeFrost => "Monochrome Frost",
        }
    }
}

impl fmt::Display for WidgetAccentTheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WidgetAccentTheme {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "aura_ice" | "aura-ice" | "ice" | "blue" => Ok(Self::AuraIce),
            "cyber_violet" | "cyber-violet" | "violet" | "purple" => Ok(Self::CyberViolet),
            "emerald_pulse" | "emerald-pulse" | "emerald" | "green" | "mint" => {
                Ok(Self::EmeraldPulse)
            }
            "solar_amber" | "solar-amber" | "amber" | "solar" | "gold" => Ok(Self::SolarAmber),
            "crimson_rose" | "crimson-rose" | "crimson" | "rose" | "red" => Ok(Self::CrimsonRose),
            "monochrome_frost" | "monochrome-frost" | "monochrome" | "frost" | "white" => {
                Ok(Self::MonochromeFrost)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown widget accent theme `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetSurfaceEffect {
    #[default]
    None,
    BreathingGlow,
    BorderShimmer,
    AudioReactiveGlow,
}

impl WidgetSurfaceEffect {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::BreathingGlow,
        Self::BorderShimmer,
        Self::AudioReactiveGlow,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::BreathingGlow => "breathing_glow",
            Self::BorderShimmer => "border_shimmer",
            Self::AudioReactiveGlow => "audio_reactive_glow",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::BreathingGlow => "Breathing Glow",
            Self::BorderShimmer => "Border Shimmer",
            Self::AudioReactiveGlow => "Audio Glow",
        }
    }
}

impl fmt::Display for WidgetSurfaceEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WidgetSurfaceEffect {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "static" => Ok(Self::None),
            "breathing_glow" | "breathing-glow" | "breathing" | "breathe" => {
                Ok(Self::BreathingGlow)
            }
            "border_shimmer" | "border-shimmer" | "shimmer" => Ok(Self::BorderShimmer),
            "audio_reactive_glow" | "audio-reactive-glow" | "audio_glow" | "audio-glow"
            | "audio" => Ok(Self::AudioReactiveGlow),
            other => Err(CoreError::InvalidInput(format!(
                "unknown widget surface effect `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockTemplate {
    #[default]
    ModernCard,
    AnalogMinimal,
    FlipRetro,
    TypographicHero,
    EditorialPoster,
    ScriptOverlap,
    WideDayQuote,
    VerticalEditorial,
}

impl ClockTemplate {
    pub const ALL: [Self; 8] = [
        Self::ModernCard,
        Self::AnalogMinimal,
        Self::FlipRetro,
        Self::TypographicHero,
        Self::EditorialPoster,
        Self::ScriptOverlap,
        Self::WideDayQuote,
        Self::VerticalEditorial,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModernCard => "modern_card",
            Self::AnalogMinimal => "analog_minimal",
            Self::FlipRetro => "flip_retro",
            Self::TypographicHero => "typographic_hero",
            Self::EditorialPoster => "editorial_poster",
            Self::ScriptOverlap => "script_overlap",
            Self::WideDayQuote => "wide_day_quote",
            Self::VerticalEditorial => "vertical_editorial",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::ModernCard => "Modern Card",
            Self::AnalogMinimal => "Analog Minimal",
            Self::FlipRetro => "Flip Retro",
            Self::TypographicHero => "Typographic Hero",
            Self::EditorialPoster => "Editorial Poster",
            Self::ScriptOverlap => "Script Overlap",
            Self::WideDayQuote => "Wide Day + Quote",
            Self::VerticalEditorial => "Vertical Editorial",
        }
    }
}

impl fmt::Display for ClockTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ClockTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "modern_card" | "modern-card" | "modern" | "digital" => Ok(Self::ModernCard),
            "analog_minimal" | "analog-minimal" | "analog" => Ok(Self::AnalogMinimal),
            "flip_retro" | "flip-retro" | "flip" | "retro" => Ok(Self::FlipRetro),
            "typographic_hero" | "typographic-hero" | "typographic" | "hero" => {
                Ok(Self::TypographicHero)
            }
            "editorial_poster" | "editorial-poster" | "poster" => Ok(Self::EditorialPoster),
            "script_overlap" | "script-overlap" | "script" | "overlap" => Ok(Self::ScriptOverlap),
            "wide_day_quote" | "wide-day-quote" | "wide_day" | "quote" => Ok(Self::WideDayQuote),
            "vertical_editorial" | "vertical-editorial" | "vertical" => {
                Ok(Self::VerticalEditorial)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown clock template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicTemplate {
    #[default]
    GlassCard,
    VinylSpin,
    CompactPill,
    SpectrumDeck,
    EditorialLine,
}

impl MusicTemplate {
    pub const ALL: [Self; 5] = [
        Self::GlassCard,
        Self::VinylSpin,
        Self::CompactPill,
        Self::SpectrumDeck,
        Self::EditorialLine,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GlassCard => "glass_card",
            Self::VinylSpin => "vinyl_spin",
            Self::CompactPill => "compact_pill",
            Self::SpectrumDeck => "spectrum_deck",
            Self::EditorialLine => "editorial_line",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::GlassCard => "Glass Card",
            Self::VinylSpin => "Vinyl Spin",
            Self::CompactPill => "Compact Pill",
            Self::SpectrumDeck => "Spectrum Deck",
            Self::EditorialLine => "Editorial Line",
        }
    }
}

impl fmt::Display for MusicTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MusicTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "glass_card" | "glass-card" | "glass" | "card" => Ok(Self::GlassCard),
            "vinyl_spin" | "vinyl-spin" | "vinyl" => Ok(Self::VinylSpin),
            "compact_pill" | "compact-pill" | "compact" | "pill" => Ok(Self::CompactPill),
            "spectrum_deck" | "spectrum-deck" | "spectrum" => Ok(Self::SpectrumDeck),
            "editorial_line" | "editorial-line" | "editorial" | "line" => Ok(Self::EditorialLine),
            other => Err(CoreError::InvalidInput(format!(
                "unknown music template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemMonitorTemplate {
    #[default]
    SparklineDeck,
    RadialGauges,
    CompactTelemetry,
    EditorialHud,
}

impl SystemMonitorTemplate {
    pub const ALL: [Self; 4] = [
        Self::SparklineDeck,
        Self::RadialGauges,
        Self::CompactTelemetry,
        Self::EditorialHud,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SparklineDeck => "sparkline_deck",
            Self::RadialGauges => "radial_gauges",
            Self::CompactTelemetry => "compact_telemetry",
            Self::EditorialHud => "editorial_hud",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::SparklineDeck => "Sparkline Deck",
            Self::RadialGauges => "Radial Gauges",
            Self::CompactTelemetry => "Compact Telemetry",
            Self::EditorialHud => "Editorial HUD",
        }
    }
}

impl fmt::Display for SystemMonitorTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SystemMonitorTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sparkline_deck" | "sparkline-deck" | "sparkline" | "deck" => Ok(Self::SparklineDeck),
            "radial_gauges" | "radial-gauges" | "radial" | "gauges" => Ok(Self::RadialGauges),
            "compact_telemetry" | "compact-telemetry" | "compact" | "telemetry" => {
                Ok(Self::CompactTelemetry)
            }
            "editorial_hud" | "editorial-hud" | "editorial" => Ok(Self::EditorialHud),
            other => Err(CoreError::InvalidInput(format!(
                "unknown system monitor template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeatherTemplate {
    #[default]
    ForecastCard,
    MinimalBadge,
    EditorialWeather,
}

impl WeatherTemplate {
    pub const ALL: [Self; 3] = [
        Self::ForecastCard,
        Self::MinimalBadge,
        Self::EditorialWeather,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ForecastCard => "forecast_card",
            Self::MinimalBadge => "minimal_badge",
            Self::EditorialWeather => "editorial_weather",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::ForecastCard => "Forecast Card",
            Self::MinimalBadge => "Minimal Badge",
            Self::EditorialWeather => "Editorial Poster",
        }
    }
}

impl fmt::Display for WeatherTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WeatherTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "forecast_card" | "forecast-card" | "forecast" | "card" => Ok(Self::ForecastCard),
            "minimal_badge" | "minimal-badge" | "minimal" | "badge" => Ok(Self::MinimalBadge),
            "editorial_weather" | "editorial-weather" | "editorial" | "poster" => {
                Ok(Self::EditorialWeather)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown weather template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkBatteryTemplate {
    #[default]
    DualDeck,
    SlimCapsule,
}

impl NetworkBatteryTemplate {
    pub const ALL: [Self; 2] = [Self::DualDeck, Self::SlimCapsule];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DualDeck => "dual_deck",
            Self::SlimCapsule => "slim_capsule",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::DualDeck => "Dual Deck",
            Self::SlimCapsule => "Slim Capsule",
        }
    }
}

impl fmt::Display for NetworkBatteryTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NetworkBatteryTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dual_deck" | "dual-deck" | "dual" | "deck" => Ok(Self::DualDeck),
            "slim_capsule" | "slim-capsule" | "slim" | "capsule" => Ok(Self::SlimCapsule),
            other => Err(CoreError::InvalidInput(format!(
                "unknown network battery template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerTemplate {
    #[default]
    RadialRing,
    FocusBanner,
    EditorialClock,
}

impl TimerTemplate {
    pub const ALL: [Self; 3] = [Self::RadialRing, Self::FocusBanner, Self::EditorialClock];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RadialRing => "radial_ring",
            Self::FocusBanner => "focus_banner",
            Self::EditorialClock => "editorial_clock",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::RadialRing => "Radial Ring",
            Self::FocusBanner => "Focus Banner",
            Self::EditorialClock => "Editorial Focus",
        }
    }
}

impl fmt::Display for TimerTemplate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TimerTemplate {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "radial_ring" | "radial-ring" | "radial" | "ring" => Ok(Self::RadialRing),
            "focus_banner" | "focus-banner" | "focus" | "banner" => Ok(Self::FocusBanner),
            "editorial_clock" | "editorial-clock" | "editorial_focus" | "editorial" => {
                Ok(Self::EditorialClock)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown timer template `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioVisualizerMode {
    #[default]
    SpectrumBars,
    MirroredWave,
    NeonArc,
    LiquidOrbit,
    RibbonEqualizer,
    HorizonSkyline,
}

impl AudioVisualizerMode {
    pub const ALL: [Self; 6] = [
        Self::SpectrumBars,
        Self::MirroredWave,
        Self::NeonArc,
        Self::LiquidOrbit,
        Self::RibbonEqualizer,
        Self::HorizonSkyline,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpectrumBars => "spectrum_bars",
            Self::MirroredWave => "mirrored_wave",
            Self::NeonArc => "neon_arc",
            Self::LiquidOrbit => "liquid_orbit",
            Self::RibbonEqualizer => "ribbon_equalizer",
            Self::HorizonSkyline => "horizon_skyline",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::SpectrumBars => "Spectrum Bars",
            Self::MirroredWave => "Mirrored Wave",
            Self::NeonArc => "Neon Arc",
            Self::LiquidOrbit => "Liquid Orbit",
            Self::RibbonEqualizer => "Ribbon Equalizer",
            Self::HorizonSkyline => "Horizon Skyline",
        }
    }
}

impl fmt::Display for AudioVisualizerMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AudioVisualizerMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "spectrum_bars" | "spectrum-bars" | "bars" => Ok(Self::SpectrumBars),
            "mirrored_wave" | "mirrored-wave" | "wave" => Ok(Self::MirroredWave),
            "neon_arc" | "neon-arc" | "arc" => Ok(Self::NeonArc),
            "liquid_orbit" | "liquid-orbit" | "orbit" => Ok(Self::LiquidOrbit),
            "ribbon_equalizer" | "ribbon-equalizer" | "ribbon" | "eq" => {
                Ok(Self::RibbonEqualizer)
            }
            "horizon_skyline" | "horizon-skyline" | "horizon" | "skyline" => {
                Ok(Self::HorizonSkyline)
            }
            other => Err(CoreError::InvalidInput(format!(
                "unknown audio visualizer mode `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

impl TemperatureUnit {
    pub const ALL: [Self; 2] = [Self::Celsius, Self::Fahrenheit];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Celsius => "celsius",
            Self::Fahrenheit => "fahrenheit",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Celsius => "°C",
            Self::Fahrenheit => "°F",
        }
    }
}

impl fmt::Display for TemperatureUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TemperatureUnit {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "celsius" | "c" | "°c" => Ok(Self::Celsius),
            "fahrenheit" | "f" | "°f" => Ok(Self::Fahrenheit),
            other => Err(CoreError::InvalidInput(format!(
                "unknown temperature unit `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerMode {
    #[default]
    Countdown,
    Pomodoro,
    Stopwatch,
}

impl TimerMode {
    pub const ALL: [Self; 3] = [Self::Countdown, Self::Pomodoro, Self::Stopwatch];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Pomodoro => "pomodoro",
            Self::Stopwatch => "stopwatch",
        }
    }

    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Countdown => "Countdown",
            Self::Pomodoro => "Pomodoro",
            Self::Stopwatch => "Stopwatch",
        }
    }
}

impl fmt::Display for TimerMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TimerMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "countdown" => Ok(Self::Countdown),
            "pomodoro" => Ok(Self::Pomodoro),
            "stopwatch" => Ok(Self::Stopwatch),
            other => Err(CoreError::InvalidInput(format!(
                "unknown timer mode `{other}`"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopWidgetInstanceConfig {
    pub kind: DesktopWidgetKind,
    pub enabled: bool,
    pub monitor_key: Option<String>,
    pub x_px: i32,
    pub y_px: i32,
    pub scale: f32,
    pub opacity: u8,
    pub style: DesktopWidgetStyle,
    pub accent_theme: WidgetAccentTheme,
    pub surface_effect: WidgetSurfaceEffect,
    pub always_on_top: bool,
    pub locked: bool,
    pub click_through: bool,
}

impl Default for DesktopWidgetInstanceConfig {
    fn default() -> Self {
        Self::default_for(DesktopWidgetKind::ClockCalendar)
    }
}

impl DesktopWidgetInstanceConfig {
    pub fn default_for(kind: DesktopWidgetKind) -> Self {
        let (x_px, y_px) = kind.default_position_for_index();
        Self {
            kind,
            enabled: false,
            monitor_key: None,
            x_px,
            y_px,
            scale: 1.0,
            opacity: 215,
            style: DesktopWidgetStyle::ObsidianGlass,
            accent_theme: WidgetAccentTheme::AuraIce,
            surface_effect: WidgetSurfaceEffect::None,
            always_on_top: false,
            locked: false,
            click_through: false,
        }
    }

    pub fn clamped(mut self) -> Self {
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(0.75, 1.50)
        } else {
            1.0
        };
        self.x_px = self.x_px.clamp(-16_384, 16_384);
        self.y_px = self.y_px.clamp(-16_384, 16_384);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockWidgetConfig {
    pub template: ClockTemplate,
    pub use_24h: bool,
    pub show_seconds: bool,
    pub show_calendar_grid: bool,
    pub week_starts_monday: bool,
    #[serde(default)]
    pub custom_quote: String,
}

impl Default for ClockWidgetConfig {
    fn default() -> Self {
        Self {
            template: ClockTemplate::ModernCard,
            use_24h: true,
            show_seconds: true,
            show_calendar_grid: true,
            week_starts_monday: true,
            custom_quote: String::new(),
        }
    }
}

impl ClockWidgetConfig {
    pub fn clamped(mut self) -> Self {
        self.custom_quote = self.custom_quote.trim().chars().take(160).collect();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherWidgetConfig {
    pub template: WeatherTemplate,
    pub city_name: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub unit: TemperatureUnit,
    pub refresh_minutes: u16,
}

impl Default for WeatherWidgetConfig {
    fn default() -> Self {
        Self {
            template: WeatherTemplate::ForecastCard,
            city_name: String::new(),
            latitude: None,
            longitude: None,
            unit: TemperatureUnit::Celsius,
            refresh_minutes: 30,
        }
    }
}

impl WeatherWidgetConfig {
    pub fn clamped(mut self) -> Self {
        self.refresh_minutes = self.refresh_minutes.clamp(10, 180);
        self.latitude = self
            .latitude
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-90.0, 90.0));
        self.longitude = self
            .longitude
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-180.0, 180.0));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicWidgetConfig {
    pub template: MusicTemplate,
    pub show_album_art: bool,
    pub show_progress: bool,
    pub show_controls: bool,
}

impl Default for MusicWidgetConfig {
    fn default() -> Self {
        Self {
            template: MusicTemplate::GlassCard,
            show_album_art: true,
            show_progress: true,
            show_controls: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemMonitorWidgetConfig {
    pub template: SystemMonitorTemplate,
    pub show_sparklines: bool,
    pub show_gpu_vram: bool,
}

impl Default for SystemMonitorWidgetConfig {
    fn default() -> Self {
        Self {
            template: SystemMonitorTemplate::SparklineDeck,
            show_sparklines: true,
            show_gpu_vram: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioVisualizerWidgetConfig {
    pub mode: AudioVisualizerMode,
    pub bar_count: u8,
    pub sensitivity: f32,
    pub feed_wgsl_shaders: bool,
}

impl Default for AudioVisualizerWidgetConfig {
    fn default() -> Self {
        Self {
            mode: AudioVisualizerMode::SpectrumBars,
            bar_count: 24,
            sensitivity: 1.2,
            feed_wgsl_shaders: true,
        }
    }
}

impl AudioVisualizerWidgetConfig {
    pub fn clamped(mut self) -> Self {
        self.bar_count = match self.bar_count {
            0..=19 => 16,
            20..=27 => 24,
            _ => 32,
        };
        self.sensitivity = if self.sensitivity.is_finite() {
            self.sensitivity.clamp(0.5, 2.5)
        } else {
            1.2
        };
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkBatteryWidgetConfig {
    pub template: NetworkBatteryTemplate,
    pub show_session_totals: bool,
    pub show_graph: bool,
}

impl Default for NetworkBatteryWidgetConfig {
    fn default() -> Self {
        Self {
            template: NetworkBatteryTemplate::DualDeck,
            show_session_totals: true,
            show_graph: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerWidgetConfig {
    pub template: TimerTemplate,
    pub mode: TimerMode,
    pub countdown_secs: u32,
    pub pomodoro_work_mins: u16,
    pub pomodoro_break_mins: u16,
    pub sound_alert: bool,
}

impl Default for TimerWidgetConfig {
    fn default() -> Self {
        Self {
            template: TimerTemplate::RadialRing,
            mode: TimerMode::Countdown,
            countdown_secs: 1500,
            pomodoro_work_mins: 25,
            pomodoro_break_mins: 5,
            sound_alert: true,
        }
    }
}

impl TimerWidgetConfig {
    pub fn clamped(mut self) -> Self {
        self.countdown_secs = self.countdown_secs.clamp(10, 86_400);
        self.pomodoro_work_mins = self.pomodoro_work_mins.clamp(1, 180);
        self.pomodoro_break_mins = self.pomodoro_break_mins.clamp(1, 60);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopWidgetsSettings {
    /// Global layout lock: disables dragging across ALL 7 desktop widgets simultaneously
    /// while keeping interactive buttons (Play/Pause/Next, Timer, Calendar, Weather refresh)
    /// 100% clickable.
    #[serde(default)]
    pub layout_locked: bool,
    pub instances: Vec<DesktopWidgetInstanceConfig>,
    pub clock: ClockWidgetConfig,
    pub weather: WeatherWidgetConfig,
    pub music: MusicWidgetConfig,
    pub system_monitor: SystemMonitorWidgetConfig,
    pub audio_visualizer: AudioVisualizerWidgetConfig,
    pub network_battery: NetworkBatteryWidgetConfig,
    pub timer: TimerWidgetConfig,
}

impl Default for DesktopWidgetsSettings {
    fn default() -> Self {
        Self {
            layout_locked: false,
            instances: DesktopWidgetKind::ALL
                .into_iter()
                .map(DesktopWidgetInstanceConfig::default_for)
                .collect(),
            clock: ClockWidgetConfig::default(),
            weather: WeatherWidgetConfig::default(),
            music: MusicWidgetConfig::default(),
            system_monitor: SystemMonitorWidgetConfig::default(),
            audio_visualizer: AudioVisualizerWidgetConfig::default(),
            network_battery: NetworkBatteryWidgetConfig::default(),
            timer: TimerWidgetConfig::default(),
        }
    }
}

impl DesktopWidgetsSettings {
    /// Ensures all 7 [`DesktopWidgetKind`] instances exist exactly once (preserving existing
    /// settings for known kinds) and clamps all numeric fields to valid bounds.
    pub fn clamped(mut self) -> Self {
        let mut normalized = Vec::with_capacity(DesktopWidgetKind::ALL.len());
        for kind in DesktopWidgetKind::ALL {
            if let Some(existing) = self.instances.iter().find(|i| i.kind == kind) {
                normalized.push(existing.clone().clamped());
            } else {
                normalized.push(DesktopWidgetInstanceConfig::default_for(kind));
            }
        }
        self.instances = normalized;
        self.clock = self.clock.clamped();
        self.weather = self.weather.clamped();
        self.audio_visualizer = self.audio_visualizer.clamped();
        self.timer = self.timer.clamped();
        self
    }

    /// Ensures all 7 widget kinds exist in `self.instances`.
    pub fn ensure_all_kinds(&mut self) {
        for kind in DesktopWidgetKind::ALL {
            if !self.instances.iter().any(|i| i.kind == kind) {
                self.instances
                    .push(DesktopWidgetInstanceConfig::default_for(kind));
            }
        }
    }

    /// Returns the instance configuration for `kind` if present.
    pub fn instance(&self, kind: DesktopWidgetKind) -> Option<&DesktopWidgetInstanceConfig> {
        self.instances.iter().find(|i| i.kind == kind)
    }

    /// Returns a mutable reference to the instance configuration for `kind`, inserting the
    /// default instance if missing so all 7 kinds are always accessible.
    pub fn instance_mut(&mut self, kind: DesktopWidgetKind) -> &mut DesktopWidgetInstanceConfig {
        if let Some(pos) = self.instances.iter().position(|i| i.kind == kind) {
            return &mut self.instances[pos];
        }
        self.instances
            .push(DesktopWidgetInstanceConfig::default_for(kind));
        self.instances.last_mut().expect("just pushed")
    }

    /// Applies optional visual theme overrides (`style`, `accent`, `effect`) uniformly to all
    /// 7 desktop widget instances.
    pub fn apply_theme_to_all(
        &mut self,
        style: Option<DesktopWidgetStyle>,
        accent: Option<WidgetAccentTheme>,
        effect: Option<WidgetSurfaceEffect>,
    ) {
        self.ensure_all_kinds();
        for inst in &mut self.instances {
            if let Some(s) = style {
                inst.style = s;
            }
            if let Some(a) = accent {
                inst.accent_theme = a;
            }
            if let Some(e) = effect {
                inst.surface_effect = e;
            }
        }
    }

    /// Applies a named desktop widget layout preset.
    ///
    /// Supported presets:
    /// - `"default_trio"`: Clock & Calendar + Music + System Monitor (`ObsidianGlass`)
    /// - `"creator_desk"`: Clock & Calendar + Music + Audio Visualizer + System Monitor + Timer (`ObsidianGlass`)
    /// - `"minimal_hud"`: Clock & Calendar + Network & Battery + Weather (`MinimalFloating`)
    /// - `"aura_classic"` / `"sora_classic"`: Clock (`ModernCard`) + Music (`GlassCard`) + System (`SparklineDeck`) · `ObsidianGlass` · `AuraIce` · `None`
    /// - `"liquid_glass"`: Clock (`TypographicHero`) + Music (`VinylSpin`) + Weather (`MinimalBadge`) · `LiquidAurora` · `MonochromeFrost` · `BorderShimmer`
    /// - `"cyber_studio"`: Clock (`FlipRetro`) + Audio (`LiquidOrbit`) + System (`RadialGauges`) + Network (`DualDeck`) · `CyberHud` · `CyberViolet` · `AudioReactiveGlow`
    /// - `"zen_minimal"`: Clock (`AnalogMinimal`) + Timer (`FocusBanner`) + Weather (`MinimalBadge`) · `MinimalFloating` · `EmeraldPulse` · `BreathingGlow`
    /// - `"anime_editorial"`: Clock (`EditorialPoster`, bottom-right) + Music (`SpectrumDeck`, bottom-left) + Audio (`HorizonSkyline`, top-center) · `MinimalFloating` · `AuraIce` · `None`
    /// - `"crimson_wuxia"`: Clock (`EditorialPoster`, bottom-right) + Music (`SpectrumDeck`, bottom-left) + Weather (`EditorialWeather`, top-right) · `MinimalFloating` · `CrimsonRose` · `AudioReactiveGlow`
    /// - `"neon_blade"`: Clock (`ScriptOverlap`, top-right) + Music (`EditorialLine`, mid-right) + System (`EditorialHud`, top-left) · `MinimalFloating` · `AuraIce` · `BreathingGlow`
    /// - `"reset_positions"`: Restores non-overlapping default positions & scale `1.0` without changing enabled flags
    pub fn apply_preset(&mut self, name: &str) -> bool {
        self.ensure_all_kinds();
        match name.trim().to_ascii_lowercase().as_str() {
            "default_trio" | "aura_classic" | "sora_classic" => {
                self.clock.template = ClockTemplate::ModernCard;
                self.music.template = MusicTemplate::GlassCard;
                self.system_monitor.template = SystemMonitorTemplate::SparklineDeck;
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::ObsidianGlass;
                    inst.accent_theme = WidgetAccentTheme::AuraIce;
                    inst.surface_effect = WidgetSurfaceEffect::None;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::SystemMonitor
                    );
                }
                true
            }
            "creator_desk" => {
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::ObsidianGlass;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::AudioVisualizer
                            | DesktopWidgetKind::SystemMonitor
                            | DesktopWidgetKind::CountdownTimer
                    );
                }
                true
            }
            "minimal_hud" => {
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::MinimalFloating;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::NetworkBattery
                            | DesktopWidgetKind::Weather
                    );
                }
                true
            }
            "liquid_glass" => {
                self.clock.template = ClockTemplate::TypographicHero;
                self.music.template = MusicTemplate::VinylSpin;
                self.weather.template = WeatherTemplate::MinimalBadge;
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::LiquidAurora;
                    inst.accent_theme = WidgetAccentTheme::MonochromeFrost;
                    inst.surface_effect = WidgetSurfaceEffect::BorderShimmer;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::Weather
                    );
                }
                true
            }
            "cyber_studio" => {
                self.clock.template = ClockTemplate::FlipRetro;
                self.audio_visualizer.mode = AudioVisualizerMode::LiquidOrbit;
                self.system_monitor.template = SystemMonitorTemplate::RadialGauges;
                self.network_battery.template = NetworkBatteryTemplate::DualDeck;
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::CyberHud;
                    inst.accent_theme = WidgetAccentTheme::CyberViolet;
                    inst.surface_effect = WidgetSurfaceEffect::AudioReactiveGlow;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::AudioVisualizer
                            | DesktopWidgetKind::SystemMonitor
                            | DesktopWidgetKind::NetworkBattery
                    );
                }
                true
            }
            "zen_minimal" => {
                self.clock.template = ClockTemplate::AnalogMinimal;
                self.timer.template = TimerTemplate::FocusBanner;
                self.weather.template = WeatherTemplate::MinimalBadge;
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::MinimalFloating;
                    inst.accent_theme = WidgetAccentTheme::EmeraldPulse;
                    inst.surface_effect = WidgetSurfaceEffect::BreathingGlow;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::CountdownTimer
                            | DesktopWidgetKind::Weather
                    );
                }
                true
            }
            "anime_editorial" | "anime-editorial" => {
                self.clock.template = ClockTemplate::EditorialPoster;
                self.music.template = MusicTemplate::SpectrumDeck;
                self.audio_visualizer.mode = AudioVisualizerMode::HorizonSkyline;
                for inst in &mut self.instances {
                    let (x, y) = match inst.kind {
                        DesktopWidgetKind::ClockCalendar => (1628, 854),
                        DesktopWidgetKind::Music => (48, 846),
                        DesktopWidgetKind::AudioVisualizer => (786, 36),
                        other => other.default_position_for_index(),
                    };
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::MinimalFloating;
                    inst.accent_theme = WidgetAccentTheme::AuraIce;
                    inst.surface_effect = WidgetSurfaceEffect::None;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::AudioVisualizer
                    );
                }
                true
            }
            "crimson_wuxia" | "crimson-wuxia" => {
                self.clock.template = ClockTemplate::EditorialPoster;
                self.music.template = MusicTemplate::SpectrumDeck;
                self.weather.template = WeatherTemplate::EditorialWeather;
                for inst in &mut self.instances {
                    let (x, y) = match inst.kind {
                        DesktopWidgetKind::ClockCalendar => (1628, 854),
                        DesktopWidgetKind::Music => (48, 846),
                        DesktopWidgetKind::Weather => (1624, 42),
                        other => other.default_position_for_index(),
                    };
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::MinimalFloating;
                    inst.accent_theme = WidgetAccentTheme::CrimsonRose;
                    inst.surface_effect = WidgetSurfaceEffect::AudioReactiveGlow;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::Weather
                    );
                }
                true
            }
            "neon_blade" | "neon-blade" => {
                self.clock.template = ClockTemplate::ScriptOverlap;
                self.music.template = MusicTemplate::EditorialLine;
                self.system_monitor.template = SystemMonitorTemplate::EditorialHud;
                for inst in &mut self.instances {
                    let (x, y) = match inst.kind {
                        DesktopWidgetKind::ClockCalendar => (1616, 42),
                        DesktopWidgetKind::Music => (1560, 440),
                        DesktopWidgetKind::SystemMonitor => (48, 42),
                        other => other.default_position_for_index(),
                    };
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.style = DesktopWidgetStyle::MinimalFloating;
                    inst.accent_theme = WidgetAccentTheme::AuraIce;
                    inst.surface_effect = WidgetSurfaceEffect::BreathingGlow;
                    inst.enabled = matches!(
                        inst.kind,
                        DesktopWidgetKind::ClockCalendar
                            | DesktopWidgetKind::Music
                            | DesktopWidgetKind::SystemMonitor
                    );
                }
                true
            }
            "reset_positions" => {
                for inst in &mut self.instances {
                    let (x, y) = inst.kind.default_position_for_index();
                    inst.x_px = x;
                    inst.y_px = y;
                    inst.scale = 1.0;
                    inst.monitor_key = None;
                }
                true
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherCityMatch {
    pub name: String,
    #[serde(default)]
    pub admin1: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopTimerAction {
    Start,
    Pause,
    Toggle,
    Reset,
    SetCountdownSecs(u32),
    SetMode(TimerMode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopMediaAction {
    PlayPause,
    Next,
    Prev,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopWidgetsRuntimeStatus {
    pub enabled_count: usize,
    pub visible_count: usize,
    pub music_title: Option<String>,
    pub music_artist: Option<String>,
    pub music_playing: bool,
    pub weather_summary: Option<String>,
    pub weather_temp_c: Option<f32>,
    pub weather_cached: bool,
    pub audio_active: bool,
    pub timer_running: bool,
    pub timer_remaining_secs: u32,
    pub timer_finished: bool,
}

impl AppSettings {
    /// Records a wallpaper ID at the front of `recent_wallpaper_ids`, keeping at most 8 unique entries.
    pub fn record_recent_wallpaper(&mut self, wallpaper_id: &str) {
        self.recent_wallpaper_ids.retain(|id| id != wallpaper_id);
        self.recent_wallpaper_ids
            .insert(0, wallpaper_id.to_string());
        self.recent_wallpaper_ids.truncate(8);
    }
}

/// Top-level JSON document stored atomically in `settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedConfig {
    #[serde(default = "default_legacy_schema_version")]
    pub schema_version: u32,
    pub settings: AppSettings,
    pub performance: PerformanceRules,
    pub layout_mode: LayoutMode,
    pub assignments: BTreeMap<String, MonitorAssignment>,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_CONFIG_SCHEMA_VERSION,
            settings: AppSettings::default(),
            performance: PerformanceRules::default(),
            layout_mode: LayoutMode::PerDisplay,
            assignments: BTreeMap::new(),
        }
    }
}

// ============================================================================
// 6. Runtime Telemetry, Processes, Playlist State & Library Query Filters
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorRuntimeState {
    #[default]
    Idle,
    Active,
    Paused,
    StoppedFreeMemory,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    #[default]
    None,
    Manual,
    OtherAppFocused,
    OtherAppMaximized,
    OtherAppFullscreen,
    OtherAppAudio,
    Battery,
    BatterySaver,
    SleepOrLock,
    RdpSession,
    AppRule,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MonitorTelemetry {
    pub monitor_key: String,
    pub friendly_name: String,
    pub wallpaper_id: Option<String>,
    pub wallpaper_title: Option<String>,
    pub backend_label: String,
    pub state: MonitorRuntimeState,
    pub pause_reason: PauseReason,
    pub triggering_process: Option<String>,
    pub fps: f32,
    pub muted: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonTelemetry {
    pub daemon_pid: u32,
    pub uptime_secs: u64,
    pub private_ram_bytes: u64,
    pub vram_bytes: u64,
    pub gpu_percent: f32,
    pub cpu_percent: f32,
    pub global_paused: bool,
    pub global_muted: bool,
    pub attach_strategy: String,
    pub monitors: Vec<MonitorTelemetry>,
    #[serde(default)]
    pub taskbar_status: TaskbarRuntimeStatus,
    #[serde(default)]
    pub system_metrics: SystemMetricsSnapshot,
    #[serde(default)]
    pub desktop_widgets_status: DesktopWidgetsRuntimeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessSummary {
    pub pid: u32,
    pub process_name: String,
    pub window_title: String,
    pub is_fullscreen: bool,
    pub is_maximized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ActivePlaylistState {
    pub monitor_key: String,
    pub playlist_id: Option<String>,
    pub current_index: usize,
    pub timer_paused: bool,
    pub next_switch_in_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperSortBy {
    #[default]
    RecentlyUsed,
    TitleAsc,
    TitleDesc,
    Newest,
    Oldest,
    FileSizeDesc,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LibraryQuery {
    pub search: Option<String>,
    pub kind: Option<WallpaperKind>,
    pub tag: Option<String>,
    pub favorites_only: bool,
    pub include_unsupported: bool,
    pub sort_by: WallpaperSortBy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn performance_presets_use_sane_multi_monitor_defaults() {
        let balanced = PerformanceRules::balanced();
        let gaming = PerformanceRules::gaming_zero_impact();
        let battery = PerformanceRules::battery_saver();

        for preset in [&balanced, &gaming, &battery] {
            assert!(
                preset.per_monitor_pause,
                "every preset must default to per_monitor_pause = true"
            );
            assert_eq!(preset.on_sleep_or_lock, PauseAction::StopFreeMemory);
            assert_eq!(preset.on_other_app_audio, PauseAction::Mute);
        }

        // Balanced pauses in place (0% GPU without destroying the wallpaper surface) for other apps & battery.
        assert_eq!(balanced.on_other_app_focused, PauseAction::Pause);
        assert_eq!(balanced.on_other_app_maximized, PauseAction::Pause);
        assert_eq!(balanced.on_other_app_fullscreen, PauseAction::Pause);
        assert_eq!(balanced.on_battery, PauseAction::Pause);

        // Gaming & Battery Saver keep StopFreeMemory on fullscreen for Zero-VRAM behavior.
        for preset in [&gaming, &battery] {
            assert_eq!(preset.on_other_app_focused, PauseAction::KeepRunning);
            assert_eq!(preset.on_other_app_fullscreen, PauseAction::StopFreeMemory);
        }

        assert_eq!(gaming.on_other_app_maximized, PauseAction::Pause);
        assert_ne!(balanced, gaming);
        assert_ne!(gaming, battery);
        assert_ne!(balanced, battery);
    }

    #[test]
    fn old_settings_json_without_taskbar_fields_deserializes_with_defaults() {
        let legacy_json = r#"{
            "schema_version": 1,
            "settings": {
                "autostart_enabled": true,
                "launch_minimized": true,
                "safe_mode_recovery": true,
                "monitor_id_mode": "device_path",
                "ui_theme": "dark",
                "gpu_preference": "auto_low_power",
                "hdr_opt_in": false,
                "sync_windows_accent": false,
                "global_audio_enabled": true,
                "global_muted": false,
                "audio_loopback_device_id": null,
                "library_dirs": [],
                "thumbnail_cache_max_mb": 256,
                "recent_wallpaper_ids": ["wp-1"],
                "onboarding_completed": true
            }
        }"#;

        let cfg: PersistedConfig = serde_json::from_str(legacy_json).expect("legacy settings.json must parse");
        assert!(cfg.settings.autostart_enabled);
        assert!(!cfg.settings.taskbar.enabled);
        assert_eq!(cfg.settings.taskbar.desktop.style, TaskbarStyle::Clear);
        assert!(cfg.settings.taskbar.apply_all_monitors);
        assert!(cfg.settings.taskbar.rules.restore_on_fullscreen);
        assert!(!cfg.settings.taskbar_widget.enabled);
        assert_eq!(cfg.settings.taskbar_widget.anchor, TaskbarWidgetAnchor::Auto);
        assert_eq!(cfg.settings.taskbar_widget.style, TaskbarWidgetStyle::GlassPill);
        assert_eq!(cfg.settings.taskbar_widget.opacity, 215);
    }

    #[test]
    fn taskbar_models_round_trip_and_clamp() {
        let mut settings = AppSettings::default();
        settings.taskbar.enabled = true;
        settings.taskbar.desktop = TaskbarRuleAppearance {
            style: TaskbarStyle::Acrylic,
            color_rgba: [10, 14, 23, 0],
            show_border_line: false,
        }
        .clamped();
        assert_eq!(settings.taskbar.desktop.color_rgba[3], 1);

        settings.taskbar_widget.enabled = true;
        settings.taskbar_widget.anchor = TaskbarWidgetAnchor::Left;
        settings.taskbar_widget.style = TaskbarWidgetStyle::MinimalFloating;
        settings.taskbar_widget.offset_x_px = 9999;
        settings.taskbar_widget = settings.taskbar_widget.clamped();
        assert_eq!(settings.taskbar_widget.offset_x_px, 600);

        assert_eq!(TaskbarWidgetStyle::GlassPill.as_str(), "glass_pill");
        assert_eq!(TaskbarWidgetStyle::GlassPill.display_label(), "Glass Pill");
        assert_eq!(TaskbarWidgetStyle::MinimalFloating.as_str(), "minimal_floating");
        assert_eq!(
            TaskbarWidgetStyle::MinimalFloating.display_label(),
            "Minimal Floating"
        );
        assert_eq!(
            "glass_pill".parse::<TaskbarWidgetStyle>().unwrap(),
            TaskbarWidgetStyle::GlassPill
        );
        assert_eq!(
            "minimal_floating".parse::<TaskbarWidgetStyle>().unwrap(),
            TaskbarWidgetStyle::MinimalFloating
        );
        assert!("unknown".parse::<TaskbarWidgetStyle>().is_err());

        let json = serde_json::to_string(&settings).unwrap();
        let decoded: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, settings);

        // Telemetry backward compat without taskbar_status / system_metrics / tap_active
        let legacy_tel_json = r#"{
            "daemon_pid": 1234,
            "uptime_secs": 42,
            "private_ram_bytes": 1024,
            "vram_bytes": 2048,
            "gpu_percent": 1.0,
            "cpu_percent": 0.5,
            "global_paused": false,
            "global_muted": false,
            "attach_strategy": "win11_raised_desktop_progman_child",
            "monitors": []
        }"#;
        let tel: DaemonTelemetry = serde_json::from_str(legacy_tel_json).unwrap();
        assert_eq!(tel.taskbar_status.architecture, TaskbarArchitecture::Unknown);
        assert_eq!(tel.taskbar_status.active_style, TaskbarStyle::Normal);
        assert!(!tel.taskbar_status.tap_active);
        assert_eq!(tel.system_metrics.ram_percent, 0);
        assert_eq!(tel.system_metrics.net_session_rx_bytes, 0);
        assert_eq!(tel.system_metrics.net_session_tx_bytes, 0);
        assert_eq!(tel.system_metrics.battery_life_secs, None);
        assert!(!tel.system_metrics.battery_charging);
        assert_eq!(tel.desktop_widgets_status.enabled_count, 0);
        assert_eq!(tel.desktop_widgets_status.visible_count, 0);
    }

    #[test]
    fn desktop_widgets_models_round_trip_clamp_presets_and_ensure_all_7_kinds() {
        // 1. Legacy settings.json without desktop_widgets deserializes cleanly with all 7 kinds
        let legacy = r#"{"schema_version":1,"settings":{"autostart_enabled":false}}"#;
        let parsed: PersistedConfig = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.settings.desktop_widgets.instances.len(), 7);
        assert!(
            parsed
                .settings
                .desktop_widgets
                .instances
                .iter()
                .all(|i| !i.enabled)
        );

        // 2. Ensure all 7 kinds have distinct non-overlapping default positions and Display/FromStr round-trip
        let mut positions = std::collections::HashSet::new();
        for kind in DesktopWidgetKind::ALL {
            let pos = kind.default_position_for_index();
            assert!(
                positions.insert(pos),
                "duplicate default position {:?} for {:?}",
                pos,
                kind
            );
            assert_eq!(kind.to_string().parse::<DesktopWidgetKind>().unwrap(), kind);
            assert!(!kind.display_label().is_empty());
        }

        // 3. Enum Display / FromStr round-trips
        for style in DesktopWidgetStyle::ALL {
            assert_eq!(style.to_string().parse::<DesktopWidgetStyle>().unwrap(), style);
            assert!(!style.display_label().is_empty());
        }
        assert_eq!(DesktopWidgetStyle::ALL.len(), 5);

        for accent in WidgetAccentTheme::ALL {
            assert_eq!(accent.to_string().parse::<WidgetAccentTheme>().unwrap(), accent);
            assert!(!accent.display_label().is_empty());
        }
        assert_eq!(WidgetAccentTheme::ALL.len(), 6);

        for effect in WidgetSurfaceEffect::ALL {
            assert_eq!(effect.to_string().parse::<WidgetSurfaceEffect>().unwrap(), effect);
            assert!(!effect.display_label().is_empty());
        }
        assert_eq!(WidgetSurfaceEffect::ALL.len(), 4);

        for tpl in ClockTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<ClockTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        assert_eq!(ClockTemplate::ALL.len(), 8);
        for tpl in MusicTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<MusicTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        assert_eq!(MusicTemplate::ALL.len(), 5);
        for tpl in SystemMonitorTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<SystemMonitorTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        assert_eq!(SystemMonitorTemplate::ALL.len(), 4);
        for mode in AudioVisualizerMode::ALL {
            assert_eq!(mode.to_string().parse::<AudioVisualizerMode>().unwrap(), mode);
            assert!(!mode.display_label().is_empty());
        }
        assert_eq!(AudioVisualizerMode::ALL.len(), 6);
        for tpl in WeatherTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<WeatherTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        assert_eq!(WeatherTemplate::ALL.len(), 3);
        for tpl in NetworkBatteryTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<NetworkBatteryTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        for tpl in TimerTemplate::ALL {
            assert_eq!(tpl.to_string().parse::<TimerTemplate>().unwrap(), tpl);
            assert!(!tpl.display_label().is_empty());
        }
        assert_eq!(TimerTemplate::ALL.len(), 3);
        for unit in TemperatureUnit::ALL {
            assert_eq!(unit.to_string().parse::<TemperatureUnit>().unwrap(), unit);
        }
        for mode in TimerMode::ALL {
            assert_eq!(mode.to_string().parse::<TimerMode>().unwrap(), mode);
        }

        // 3b. Backward compat: v1 settings.json with desktop_widgets lacking v2 fields
        let v1_widgets_json = r#"{
            "instances": [
                {
                    "kind": "clock_calendar",
                    "enabled": true,
                    "monitor_key": null,
                    "x_px": 48,
                    "y_px": 64,
                    "scale": 1.1,
                    "opacity": 210,
                    "style": "obsidian_glass",
                    "always_on_top": false,
                    "locked": false,
                    "click_through": false
                }
            ],
            "clock": { "use_24h": false, "show_seconds": true, "show_calendar_grid": true, "week_starts_monday": false },
            "music": { "show_album_art": true, "show_progress": true, "show_controls": true },
            "system_monitor": { "show_sparklines": true, "show_gpu_vram": true },
            "audio_visualizer": { "mode": "neon_arc", "bar_count": 24, "sensitivity": 1.3, "feed_wgsl_shaders": true },
            "weather": { "city_name": "Tokyo", "latitude": 35.68, "longitude": 139.76, "unit": "celsius", "refresh_minutes": 30 },
            "network_battery": { "show_session_totals": true, "show_graph": true },
            "timer": { "mode": "pomodoro", "countdown_secs": 1500, "pomodoro_work_mins": 25, "pomodoro_break_mins": 5, "sound_alert": true }
        }"#;
        let v1_parsed: DesktopWidgetsSettings =
            serde_json::from_str::<DesktopWidgetsSettings>(v1_widgets_json)
                .expect("v1 desktop_widgets JSON must deserialize cleanly")
                .clamped();
        let v1_clock = v1_parsed.instance(DesktopWidgetKind::ClockCalendar).unwrap();
        assert!(v1_clock.enabled);
        assert_eq!(v1_clock.accent_theme, WidgetAccentTheme::AuraIce);
        assert_eq!(v1_clock.surface_effect, WidgetSurfaceEffect::None);
        assert_eq!(v1_parsed.clock.template, ClockTemplate::ModernCard);
        assert_eq!(v1_parsed.clock.custom_quote, "");
        assert_eq!(v1_parsed.music.template, MusicTemplate::GlassCard);
        assert_eq!(v1_parsed.system_monitor.template, SystemMonitorTemplate::SparklineDeck);
        assert_eq!(v1_parsed.weather.template, WeatherTemplate::ForecastCard);
        assert_eq!(v1_parsed.network_battery.template, NetworkBatteryTemplate::DualDeck);
        assert_eq!(v1_parsed.timer.template, TimerTemplate::RadialRing);
        assert_eq!(v1_parsed.audio_visualizer.mode, AudioVisualizerMode::NeonArc);

        // 4. Clamping and missing-kind restoration
        let mut dw = DesktopWidgetsSettings {
            instances: vec![DesktopWidgetInstanceConfig {
                kind: DesktopWidgetKind::Music,
                enabled: true,
                scale: 9.5,
                x_px: 99_999,
                y_px: -99_999,
                ..DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::Music)
            }],
            weather: WeatherWidgetConfig {
                refresh_minutes: 1,
                latitude: Some(120.0),
                longitude: Some(-250.0),
                ..Default::default()
            },
            audio_visualizer: AudioVisualizerWidgetConfig {
                bar_count: 99,
                sensitivity: 5.0,
                ..Default::default()
            },
            timer: TimerWidgetConfig {
                countdown_secs: 0,
                pomodoro_work_mins: 0,
                pomodoro_break_mins: 999,
                ..Default::default()
            },
            ..Default::default()
        }
        .clamped();

        assert_eq!(dw.instances.len(), 7);
        let music = dw.instance(DesktopWidgetKind::Music).unwrap();
        assert!(music.enabled);
        assert_eq!(music.scale, 1.50);
        assert_eq!(music.x_px, 16_384);
        assert_eq!(music.y_px, -16_384);
        assert_eq!(dw.weather.refresh_minutes, 10);
        assert_eq!(dw.weather.latitude, Some(90.0));
        assert_eq!(dw.weather.longitude, Some(-180.0));
        assert_eq!(dw.audio_visualizer.bar_count, 32);
        assert_eq!(dw.audio_visualizer.sensitivity, 2.5);
        assert_eq!(dw.timer.countdown_secs, 10);
        assert_eq!(dw.timer.pomodoro_work_mins, 1);
        assert_eq!(dw.timer.pomodoro_break_mins, 60);

        // 5. Presets
        assert!(dw.apply_preset("default_trio"));
        assert!(dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::SystemMonitor).unwrap().enabled);
        assert!(!dw.instance(DesktopWidgetKind::Weather).unwrap().enabled);

        assert!(dw.apply_preset("creator_desk"));
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 5);
        assert!(dw.instance(DesktopWidgetKind::AudioVisualizer).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::CountdownTimer).unwrap().enabled);

        assert!(dw.apply_preset("minimal_hud"));
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert!(dw.instance(DesktopWidgetKind::Weather).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::NetworkBattery).unwrap().enabled);
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().style,
            DesktopWidgetStyle::MinimalFloating
        );

        assert!(dw.apply_preset("aura_classic"));
        assert_eq!(dw.clock.template, ClockTemplate::ModernCard);
        assert_eq!(dw.music.template, MusicTemplate::GlassCard);
        assert_eq!(dw.system_monitor.template, SystemMonitorTemplate::SparklineDeck);
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().style,
            DesktopWidgetStyle::ObsidianGlass
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().accent_theme,
            WidgetAccentTheme::AuraIce
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().surface_effect,
            WidgetSurfaceEffect::None
        );

        assert!(dw.apply_preset("liquid_glass"));
        assert_eq!(dw.clock.template, ClockTemplate::TypographicHero);
        assert_eq!(dw.music.template, MusicTemplate::VinylSpin);
        assert_eq!(dw.weather.template, WeatherTemplate::MinimalBadge);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert_eq!(
            dw.instance(DesktopWidgetKind::Music).unwrap().style,
            DesktopWidgetStyle::LiquidAurora
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::Music).unwrap().accent_theme,
            WidgetAccentTheme::MonochromeFrost
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::Music).unwrap().surface_effect,
            WidgetSurfaceEffect::BorderShimmer
        );

        assert!(dw.apply_preset("cyber_studio"));
        assert_eq!(dw.clock.template, ClockTemplate::FlipRetro);
        assert_eq!(dw.audio_visualizer.mode, AudioVisualizerMode::LiquidOrbit);
        assert_eq!(dw.system_monitor.template, SystemMonitorTemplate::RadialGauges);
        assert_eq!(dw.network_battery.template, NetworkBatteryTemplate::DualDeck);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 4);
        assert_eq!(
            dw.instance(DesktopWidgetKind::AudioVisualizer).unwrap().style,
            DesktopWidgetStyle::CyberHud
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::AudioVisualizer).unwrap().accent_theme,
            WidgetAccentTheme::CyberViolet
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::AudioVisualizer).unwrap().surface_effect,
            WidgetSurfaceEffect::AudioReactiveGlow
        );

        assert!(dw.apply_preset("zen_minimal"));
        assert_eq!(dw.clock.template, ClockTemplate::AnalogMinimal);
        assert_eq!(dw.timer.template, TimerTemplate::FocusBanner);
        assert_eq!(dw.weather.template, WeatherTemplate::MinimalBadge);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert_eq!(
            dw.instance(DesktopWidgetKind::CountdownTimer).unwrap().style,
            DesktopWidgetStyle::MinimalFloating
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::CountdownTimer).unwrap().accent_theme,
            WidgetAccentTheme::EmeraldPulse
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::CountdownTimer).unwrap().surface_effect,
            WidgetSurfaceEffect::BreathingGlow
        );

        dw.apply_theme_to_all(
            Some(DesktopWidgetStyle::NeonOutline),
            Some(WidgetAccentTheme::CrimsonRose),
            Some(WidgetSurfaceEffect::BorderShimmer),
        );
        assert!(dw.instances.iter().all(|i| {
            i.style == DesktopWidgetStyle::NeonOutline
                && i.accent_theme == WidgetAccentTheme::CrimsonRose
                && i.surface_effect == WidgetSurfaceEffect::BorderShimmer
        }));

        dw.instance_mut(DesktopWidgetKind::ClockCalendar).x_px = 500;
        assert!(dw.apply_preset("reset_positions"));
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().x_px,
            DesktopWidgetKind::ClockCalendar.default_position_for_index().0
        );
        assert!(!dw.apply_preset("nonexistent_preset"));

        // 6. Global layout_locked default, backward compat, and JSON round-trip
        assert!(!v1_parsed.layout_locked);
        dw.layout_locked = true;
        let json = serde_json::to_string(&dw).unwrap();
        let decoded: DesktopWidgetsSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, dw);
        assert!(decoded.layout_locked);
    }

    #[test]
    fn editorial_widgets_v3_enums_quote_clamping_presets_and_v2_compat() {
        // 1. All new v3 editorial variants round-trip via Display, FromStr, and serde JSON
        assert_eq!(
            "editorial_poster".parse::<ClockTemplate>().unwrap(),
            ClockTemplate::EditorialPoster
        );
        assert_eq!(
            "script_overlap".parse::<ClockTemplate>().unwrap(),
            ClockTemplate::ScriptOverlap
        );
        assert_eq!(
            "wide_day_quote".parse::<ClockTemplate>().unwrap(),
            ClockTemplate::WideDayQuote
        );
        assert_eq!(
            "vertical_editorial".parse::<ClockTemplate>().unwrap(),
            ClockTemplate::VerticalEditorial
        );
        assert_eq!(
            "spectrum_deck".parse::<MusicTemplate>().unwrap(),
            MusicTemplate::SpectrumDeck
        );
        assert_eq!(
            "editorial_line".parse::<MusicTemplate>().unwrap(),
            MusicTemplate::EditorialLine
        );
        assert_eq!(
            "horizon_skyline".parse::<AudioVisualizerMode>().unwrap(),
            AudioVisualizerMode::HorizonSkyline
        );
        assert_eq!(
            "editorial_weather".parse::<WeatherTemplate>().unwrap(),
            WeatherTemplate::EditorialWeather
        );
        assert_eq!(
            "editorial_hud".parse::<SystemMonitorTemplate>().unwrap(),
            SystemMonitorTemplate::EditorialHud
        );
        assert_eq!(
            "editorial_clock".parse::<TimerTemplate>().unwrap(),
            TimerTemplate::EditorialClock
        );

        // 2. ClockWidgetConfig::custom_quote clamping (trims & truncates multibyte UTF-8 <= 160 chars)
        let long_quote = format!("   {}   ", "星".repeat(200));
        let dw_quote = DesktopWidgetsSettings {
            clock: ClockWidgetConfig {
                custom_quote: long_quote,
                ..Default::default()
            },
            ..Default::default()
        }
        .clamped();
        assert_eq!(dw_quote.clock.custom_quote.chars().count(), 160);
        assert!(dw_quote.clock.custom_quote.chars().all(|c| c == '星'));

        // 3. All 3 new curated Editorial Desk Presets
        let mut dw = DesktopWidgetsSettings::default();
        assert!(dw.apply_preset("anime_editorial"));
        assert_eq!(dw.clock.template, ClockTemplate::EditorialPoster);
        assert_eq!(dw.music.template, MusicTemplate::SpectrumDeck);
        assert_eq!(dw.audio_visualizer.mode, AudioVisualizerMode::HorizonSkyline);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert!(dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::AudioVisualizer).unwrap().enabled);
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().style,
            DesktopWidgetStyle::MinimalFloating
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().accent_theme,
            WidgetAccentTheme::AuraIce
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().surface_effect,
            WidgetSurfaceEffect::None
        );

        assert!(dw.apply_preset("crimson_wuxia"));
        assert_eq!(dw.clock.template, ClockTemplate::EditorialPoster);
        assert_eq!(dw.music.template, MusicTemplate::SpectrumDeck);
        assert_eq!(dw.weather.template, WeatherTemplate::EditorialWeather);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert!(dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::Weather).unwrap().enabled);
        assert_eq!(
            dw.instance(DesktopWidgetKind::Weather).unwrap().style,
            DesktopWidgetStyle::MinimalFloating
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::Weather).unwrap().accent_theme,
            WidgetAccentTheme::CrimsonRose
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::Weather).unwrap().surface_effect,
            WidgetSurfaceEffect::AudioReactiveGlow
        );

        assert!(dw.apply_preset("neon_blade"));
        assert_eq!(dw.clock.template, ClockTemplate::ScriptOverlap);
        assert_eq!(dw.music.template, MusicTemplate::EditorialLine);
        assert_eq!(dw.system_monitor.template, SystemMonitorTemplate::EditorialHud);
        assert_eq!(dw.instances.iter().filter(|i| i.enabled).count(), 3);
        assert!(dw.instance(DesktopWidgetKind::ClockCalendar).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::Music).unwrap().enabled);
        assert!(dw.instance(DesktopWidgetKind::SystemMonitor).unwrap().enabled);
        assert_eq!(
            dw.instance(DesktopWidgetKind::SystemMonitor).unwrap().style,
            DesktopWidgetStyle::MinimalFloating
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::SystemMonitor).unwrap().accent_theme,
            WidgetAccentTheme::AuraIce
        );
        assert_eq!(
            dw.instance(DesktopWidgetKind::SystemMonitor).unwrap().surface_effect,
            WidgetSurfaceEffect::BreathingGlow
        );

        // 4. v2 settings.json (with v2 templates & themes but no v3 custom_quote) deserializes cleanly
        let v2_json = r#"{
            "schema_version": 1,
            "settings": {
                "desktop_widgets": {
                    "instances": [
                        {
                            "kind": "clock_calendar",
                            "enabled": true,
                            "x_px": 40,
                            "y_px": 40,
                            "scale": 1.0,
                            "opacity": 215,
                            "style": "liquid_aurora",
                            "accent_theme": "cyber_violet",
                            "surface_effect": "border_shimmer"
                        }
                    ],
                    "clock": { "template": "typographic_hero", "use_24h": true, "show_seconds": false }
                }
            }
        }"#;
        let v2_cfg: PersistedConfig = serde_json::from_str(v2_json).expect("v2 settings.json must parse");
        let v2_dw = v2_cfg.settings.desktop_widgets.clamped();
        assert_eq!(v2_dw.clock.template, ClockTemplate::TypographicHero);
        assert_eq!(v2_dw.clock.custom_quote, "");
        assert_eq!(v2_dw.instances.len(), 7);
    }

    #[test]
    fn ui_language_and_update_models_backward_compat_and_round_trip() {
        // 1. Workspace version constant is 1.1.0
        assert_eq!(crate::APP_VERSION, "1.1.0");

        // 2. UiLanguage helpers, Display, FromStr, and serde
        assert_eq!(UiLanguage::ALL, [UiLanguage::Vietnamese, UiLanguage::English]);
        assert_eq!(UiLanguage::default(), UiLanguage::Vietnamese);
        assert_eq!(UiLanguage::Vietnamese.as_str(), "vi");
        assert_eq!(UiLanguage::Vietnamese.display_label(), "Tiếng Việt");
        assert_eq!(UiLanguage::English.as_str(), "en");
        assert_eq!(UiLanguage::English.display_label(), "English");
        assert_eq!(UiLanguage::Vietnamese.to_string(), "vi");
        assert_eq!(UiLanguage::English.to_string(), "en");

        assert_eq!("vi".parse::<UiLanguage>().unwrap(), UiLanguage::Vietnamese);
        assert_eq!(
            "Vietnamese".parse::<UiLanguage>().unwrap(),
            UiLanguage::Vietnamese
        );
        assert_eq!("en".parse::<UiLanguage>().unwrap(), UiLanguage::English);
        assert_eq!(
            "  ENGLISH ".parse::<UiLanguage>().unwrap(),
            UiLanguage::English
        );
        assert!("fr".parse::<UiLanguage>().is_err());

        // 3. Legacy settings.json without ui_language or update_repo_slug defaults cleanly
        let legacy_json = r#"{
            "schema_version": 1,
            "settings": {
                "autostart_enabled": true,
                "ui_theme": "dark"
            }
        }"#;
        let parsed: PersistedConfig =
            serde_json::from_str(legacy_json).expect("legacy settings.json must deserialize");
        assert!(parsed.settings.autostart_enabled);
        assert_eq!(parsed.settings.ui_language, UiLanguage::Vietnamese);
        assert_eq!(parsed.settings.update_repo_slug, DEFAULT_UPDATE_REPO_SLUG);
        assert!(parsed.settings.auto_check_updates);
        assert!(!parsed.settings.taskbar.experimental_tap_enabled);
        assert!(!parsed.settings.taskbar.tap_kill_switch_tripped);

        // 4. Round-trip with explicit language, update_repo_slug & auto_check_updates
        let mut cfg = PersistedConfig::default();
        cfg.settings.ui_language = UiLanguage::English;
        cfg.settings.update_repo_slug = "sora-aura/sora-aura".to_string();
        cfg.settings.auto_check_updates = false;
        let encoded = serde_json::to_string(&cfg).unwrap();
        let decoded: PersistedConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.settings.ui_language, UiLanguage::English);
        assert_eq!(decoded.settings.update_repo_slug, "sora-aura/sora-aura");
        assert!(!decoded.settings.auto_check_updates);

        // 5. UpdateCheckResult serde round-trip & defaults
        let res = UpdateCheckResult {
            status: UpdateCheckStatus::UpdateAvailable,
            current_version: "1.0.0".to_string(),
            latest_version: Some("1.1.0".to_string()),
            release_name: Some("Sora Aura v1.1.0".to_string()),
            release_notes: Some("Bản cập nhật mới".to_string()),
            html_url: Some("https://github.com/sora-aura/sora-aura/releases/tag/v1.1.0".to_string()),
            published_at: Some("2026-12-20T00:00:00Z".to_string()),
            message: "Update available".to_string(),
        };
        let res_json = serde_json::to_string(&res).unwrap();
        let res_decoded: UpdateCheckResult = serde_json::from_str(&res_json).unwrap();
        assert_eq!(res_decoded, res);

        let empty_res: UpdateCheckResult = serde_json::from_str("{}").unwrap();
        assert_eq!(empty_res.status, UpdateCheckStatus::UpToDate);

        // 6. TaskbarSettings heals enabled+Normal trap and respects TAP kill-switch
        let mut trapped = TaskbarSettings {
            enabled: true,
            desktop: TaskbarRuleAppearance::new(TaskbarStyle::Normal, [45, 183, 242, 0], false),
            rules: TaskbarDynamicRules {
                on_maximized: Some(TaskbarRuleAppearance::new(
                    TaskbarStyle::Normal,
                    [45, 183, 242, 0],
                    false,
                )),
                ..TaskbarDynamicRules::default()
            },
            ..TaskbarSettings::default()
        };
        assert!(trapped.heal_enabled_normal_trap());
        assert_eq!(trapped.desktop.style, TaskbarStyle::Clear);
        assert!(trapped.rules.on_maximized.is_none());
        assert!(!trapped.experimental_tap_enabled);

        let mut act = TaskbarSettings::default();
        assert!(act.rules.on_maximized.is_none());
        act.activate(true);
        assert!(act.enabled);
        assert_eq!(act.desktop.style, TaskbarStyle::Clear);
        assert!(act.experimental_tap_enabled);

        // Kill-switch prevents auto-enabling TAP
        let mut killed = TaskbarSettings {
            tap_kill_switch_tripped: true,
            ..TaskbarSettings::default()
        };
        killed.activate(true);
        assert!(killed.enabled);
        assert!(!killed.experimental_tap_enabled);
    }
}
