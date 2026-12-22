//! Core `DaemonEngine`: per-monitor state machine (`Active`, `Paused`, `StoppedFreeMemory`),
//! complete 21-variant IPC dispatcher, playlist scheduler (`Timer`, `TimeOfDay`, `Login`, `OnPause`),
//! frame pacing with `0 FPS` idle sleep, and headless mock hooks for automated verification.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::Timelike;
use rwe_core::config::{AppPaths, load_config, save_config_atomic};
use rwe_core::db::LibraryDb;
use rwe_core::ipc::{
    ImportMode, IpcEnvelope, IpcRequest, IpcResponse, MonitorTarget, PROTOCOL_VERSION,
    PlaybackCommand, PlaylistAction,
};
use rwe_core::model::{
    ActivePlaylistState, AppRule, AppSettings, CompatStatus, DaemonTelemetry, DesktopMediaAction,
    DesktopTimerAction, DesktopWidgetKind, DesktopWidgetsRuntimeStatus, DesktopWidgetsSettings,
    DisplayProfile, GpuPreference, HotkeyAction, HotkeyBinding, LayoutMode, MonitorAssignment,
    MonitorIdMode, MonitorInfo, MonitorRuntimeState, MonitorTelemetry, PauseAction, PauseReason,
    PerformanceRules, PersistedConfig, PlaybackOverride, Playlist, PlaylistEntry,
    PlaylistOrderMode, PlaylistTriggerMode, ProcessSummary, SystemMetricsSnapshot,
    TaskbarRuntimeStatus, TaskbarSettings, TaskbarWidgetSettings, Wallpaper, WallpaperProperty,
};
use rwe_core::project_json::scan_import_path;
use rwe_core::thumb_cache::ThumbCache;
use rwe_core::utc_now_rfc3339;
use rwe_renderer::{
    FrameContext, MonitorBackend, RenderOutcome, RendererError, create_backend,
    query_process_adapter_vram_bytes,
};
use rwe_win_desktop::{
    DesktopHost, MonitorPauseDecision, PhysicalRect, SurfaceHandle, WinHttpWeatherProvider,
    compute_span_uv_rects, toggle_desktop_icons,
};

use crate::taskbar_widget::WidgetAction;
use crate::telemetry::TelemetryCollector;
use crate::tray::TrayAction;

const MAX_DEVICE_LOST_RETRIES: u32 = 5;
const MAX_IDLE_SLEEP: Duration = Duration::from_millis(500);

/// Parameters passed to [`BackendFactory::create`] when instantiating a renderer backend.
pub struct BackendCreateParams<'a> {
    pub wallpaper: &'a Wallpaper,
    pub surface: SurfaceHandle,
    pub monitor: &'a MonitorInfo,
    pub override_cfg: &'a PlaybackOverride,
    pub properties: &'a [WallpaperProperty],
    pub settings: &'a AppSettings,
}

/// Trait abstracting renderer backend creation so `DaemonEngine` works seamlessly with both
/// `rwe_renderer::create_backend` (live) and [`MockBackendFactory`] (tests / `--headless`).
pub trait BackendFactory: Send {
    fn create(
        &mut self,
        params: BackendCreateParams<'_>,
    ) -> Result<Box<dyn MonitorBackend>, RendererError>;

    /// Total estimated VRAM currently occupied across active backends (bytes).
    fn query_vram_bytes(&self) -> u64 {
        0
    }
}

/// Platform side-effect hooks cleanly separating pure `DaemonEngine` logic from Win32 OS calls.
pub trait SystemHooks: Send {
    fn enumerate_monitors(&mut self, id_mode: MonitorIdMode) -> Vec<MonitorInfo>;
    fn list_running_processes(&mut self) -> Vec<ProcessSummary>;
    fn spawn_ui(&mut self) -> Result<(), String>;
    fn apply_autostart(&mut self, enabled: bool) -> Result<(), String>;
    fn sync_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> Vec<String>;
    fn identify_monitors(&mut self, monitors: &[MonitorInfo]);
    fn accent_and_night_light(&mut self) -> ([f32; 4], f32) {
        ([0.176, 0.831, 0.749, 1.0], 0.0)
    }
    fn cursor_norm_for_monitor(&mut self, _monitor: &MonitorInfo) -> [f32; 2] {
        [0.5, 0.5]
    }
}

/// Per-monitor occlusion/power pause decision fed into [`DaemonEngine::apply_pause_decisions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseDecision {
    pub action: PauseAction,
    pub reason: PauseReason,
    pub triggering_process: Option<String>,
    pub target_profile_id: Option<String>,
}

impl Default for PauseDecision {
    fn default() -> Self {
        Self {
            action: PauseAction::KeepRunning,
            reason: PauseReason::None,
            triggering_process: None,
            target_profile_id: None,
        }
    }
}

impl From<&MonitorPauseDecision> for PauseDecision {
    fn from(d: &MonitorPauseDecision) -> Self {
        Self {
            action: d.action,
            reason: d.reason,
            triggering_process: d.triggering_process.clone(),
            target_profile_id: d.load_profile_id.clone(),
        }
    }
}

/// Production [`BackendFactory`] backed by [`rwe_renderer::create_backend`].
#[derive(Debug, Default)]
pub struct RealBackendFactory {
    last_gpu_pref: GpuPreference,
}

impl RealBackendFactory {
    pub fn new(gpu_pref: GpuPreference) -> Self {
        Self {
            last_gpu_pref: gpu_pref,
        }
    }
}

impl BackendFactory for RealBackendFactory {
    fn create(
        &mut self,
        params: BackendCreateParams<'_>,
    ) -> Result<Box<dyn MonitorBackend>, RendererError> {
        self.last_gpu_pref = params.settings.gpu_preference;
        create_backend(
            params.surface.hwnd,
            params.monitor.width.max(1),
            params.monitor.height.max(1),
            params.wallpaper,
            params.override_cfg,
            params.properties,
            params.settings.gpu_preference,
        )
    }

    fn query_vram_bytes(&self) -> u64 {
        query_process_adapter_vram_bytes(self.last_gpu_pref)
    }
}

/// Runtime state for a single attached display monitor.
struct MonitorSlot {
    info: MonitorInfo,
    surface: Option<SurfaceHandle>,
    wallpaper_id: Option<String>,
    wallpaper_title: Option<String>,
    backend: Option<Box<dyn MonitorBackend>>,
    backend_label: String,
    state: MonitorRuntimeState,
    pause_reason: PauseReason,
    triggering_process: Option<String>,
    monitor_muted: bool,
    rule_muted: bool,
    last_error: Option<String>,
    fps_tracker: crate::telemetry::FpsTracker,
    idle_no_redraw: bool,
    device_lost_retries: u32,
    next_retry_at: Option<Instant>,
}

impl MonitorSlot {
    fn new(info: MonitorInfo) -> Self {
        Self {
            info,
            surface: None,
            wallpaper_id: None,
            wallpaper_title: None,
            backend: None,
            backend_label: "Idle".to_string(),
            state: MonitorRuntimeState::Idle,
            pause_reason: PauseReason::None,
            triggering_process: None,
            monitor_muted: false,
            rule_muted: false,
            last_error: None,
            fps_tracker: crate::telemetry::FpsTracker::default(),
            idle_no_redraw: true,
            device_lost_retries: 0,
            next_retry_at: None,
        }
    }

    fn effective_muted(&self, global_muted: bool, global_audio_enabled: bool) -> bool {
        !global_audio_enabled || global_muted || self.monitor_muted || self.rule_muted
    }

    fn stop_and_free_backend(&mut self) {
        if let Some(backend) = self.backend.take() {
            backend.stop_and_free_memory();
        }
        self.fps_tracker.reset();
        self.idle_no_redraw = true;
    }

    fn snapshot_telemetry(&mut self, now: Instant, global_muted: bool, global_audio_enabled: bool) -> MonitorTelemetry {
        let fps = if self.state == MonitorRuntimeState::Active && !self.idle_no_redraw {
            self.fps_tracker.current_fps(now)
        } else {
            0.0
        };
        MonitorTelemetry {
            monitor_key: self.info.monitor_key.clone(),
            friendly_name: self.info.friendly_name.clone(),
            wallpaper_id: self.wallpaper_id.clone(),
            wallpaper_title: self.wallpaper_title.clone(),
            backend_label: self.backend_label.clone(),
            state: self.state,
            pause_reason: self.pause_reason,
            triggering_process: self.triggering_process.clone(),
            fps,
            muted: self.effective_muted(global_muted, global_audio_enabled),
            last_error: self.last_error.clone(),
        }
    }
}

/// Active playlist runtime state for a single monitor (`F05`).
#[derive(Debug, Clone)]
struct PlaylistRuntime {
    playlist: Playlist,
    current_index: usize,
    timer_paused: bool,
    elapsed_active: Duration,
    last_tick: Instant,
    last_tod_slot: Option<usize>,
    rng_state: u64,
}

impl PlaylistRuntime {
    fn new(playlist: Playlist, now: Instant, seed: u64) -> Self {
        Self {
            playlist,
            current_index: 0,
            timer_paused: false,
            elapsed_active: Duration::ZERO,
            last_tick: now,
            last_tod_slot: None,
            rng_state: seed.max(0x9E37_79B9_7F4A_7C15),
        }
    }

    fn next_rand_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        // Xorshift64* (deterministic, zero external crate dependencies).
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        let mixed = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (mixed as usize) % bound
    }

    fn choose_next_index(&mut self) -> Option<usize> {
        let len = self.playlist.entries.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(0);
        }
        let next = match self.playlist.order_mode {
            PlaylistOrderMode::Sequential => (self.current_index + 1) % len,
            PlaylistOrderMode::Random => {
                // Pick any index different from `current_index` so shuffle never stalls on the same item.
                let offset = 1 + self.next_rand_usize(len - 1);
                (self.current_index + offset) % len
            }
        };
        self.current_index = next;
        self.elapsed_active = Duration::ZERO;
        Some(next)
    }

    fn choose_prev_index(&mut self) -> Option<usize> {
        let len = self.playlist.entries.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(0);
        }
        let prev = if self.current_index == 0 {
            len - 1
        } else {
            self.current_index - 1
        };
        self.current_index = prev;
        self.elapsed_active = Duration::ZERO;
        Some(prev)
    }

    fn to_ipc_state(&self, monitor_key: &str) -> ActivePlaylistState {
        let interval = Duration::from_secs(u64::from(self.playlist.interval_seconds.max(10)));
        let next_switch_in_secs = if self.playlist.entries.len() < 2
            || self.timer_paused
            || self.playlist.trigger_mode != PlaylistTriggerMode::Timer
        {
            None
        } else {
            Some(interval.saturating_sub(self.elapsed_active).as_secs())
        };
        ActivePlaylistState {
            monitor_key: monitor_key.to_string(),
            playlist_id: Some(self.playlist.id.clone()),
            current_index: self.current_index,
            timer_paused: self.timer_paused,
            next_switch_in_secs,
        }
    }
}

/// Orchestrates database, settings, desktop surfaces, renderer backends, playlists, and IPC.
pub struct DaemonEngine<H: DesktopHost> {
    paths: AppPaths,
    db: LibraryDb,
    config: PersistedConfig,
    thumb_cache: ThumbCache,
    host: H,
    factory: Box<dyn BackendFactory>,
    hooks: Box<dyn SystemHooks>,
    telemetry: TelemetryCollector,
    started_at: Instant,
    last_frame_at: Instant,
    monitors: BTreeMap<String, MonitorSlot>,
    monitor_order: Vec<String>,
    playlists: BTreeMap<String, PlaylistRuntime>,
    cached_app_rules: Vec<AppRule>,
    active_rule_profile_id: Option<String>,
    global_paused: bool,
    shutdown_requested: bool,
    validate_file_existence: bool,
    taskbar_status: TaskbarRuntimeStatus,
    system_metrics: SystemMetricsSnapshot,
    taskbar_dirty: bool,
    desktop_widgets_status: DesktopWidgetsRuntimeStatus,
    audio_bands: [f32; 16],
    desktop_widgets_dirty: bool,
    widget_packages_dirty: bool,
    pending_timer_actions: Vec<DesktopTimerAction>,
    pending_media_actions: Vec<DesktopMediaAction>,
    pending_weather_refresh: bool,
}

impl<H: DesktopHost> DaemonEngine<H> {
    /// Initializes `DaemonEngine`, ensures data dirs, seeds bundled WGSL starter shaders,
    /// loads `settings.json`, enumerates monitors, and restores persisted assignments.
    pub fn new(
        paths: AppPaths,
        host: H,
        factory: Box<dyn BackendFactory>,
        hooks: Box<dyn SystemHooks>,
    ) -> Result<Self, String> {
        paths
            .ensure_dirs()
            .map_err(|e| format!("failed to initialize app data directories: {e}"))?;

        let mut db = LibraryDb::open(paths.library_db_path())
            .map_err(|e| format!("failed to open library.db: {e}"))?;

        let _ = db
            .ensure_bundled_wallpapers(&paths.bundled_shaders_dir())
            .map_err(|e| format!("failed to seed bundled starter shaders: {e}"))?;

        let mut config = load_config(&paths.settings_path()).unwrap_or_else(|err| {
            tracing::warn!(error = %err, "failed to load settings.json; falling back to defaults");
            PersistedConfig::default()
        });
        if config.settings.taskbar.heal_enabled_normal_trap() {
            let _ = save_config_atomic(&paths.settings_path(), &config);
        }

        let thumb_max_bytes = u64::from(config.settings.thumbnail_cache_max_mb.max(16)) * 1024 * 1024;
        let thumb_cache = ThumbCache::new(paths.thumbs_dir(), thumb_max_bytes);

        let cached_app_rules = db.list_enabled_app_rules().unwrap_or_default();
        let now = Instant::now();

        let mut engine = Self {
            paths,
            db,
            config,
            thumb_cache,
            host,
            factory,
            hooks,
            telemetry: TelemetryCollector::new(),
            started_at: now,
            last_frame_at: now,
            monitors: BTreeMap::new(),
            monitor_order: Vec::new(),
            playlists: BTreeMap::new(),
            cached_app_rules,
            active_rule_profile_id: None,
            global_paused: false,
            shutdown_requested: false,
            validate_file_existence: true,
            taskbar_status: TaskbarRuntimeStatus::default(),
            system_metrics: SystemMetricsSnapshot::default(),
            taskbar_dirty: true,
            desktop_widgets_status: DesktopWidgetsRuntimeStatus::default(),
            audio_bands: [0.0; 16],
            desktop_widgets_dirty: true,
            widget_packages_dirty: false,
            pending_timer_actions: Vec::new(),
            pending_media_actions: Vec::new(),
            pending_weather_refresh: false,
        };

        engine.refresh_monitors();
        engine.restore_persisted_assignments(now);
        Ok(engine)
    }

    pub fn is_shutdown_requested(&self) -> bool {
        self.shutdown_requested
    }

    pub fn is_global_paused(&self) -> bool {
        self.global_paused
    }

    pub fn config(&self) -> &PersistedConfig {
        &self.config
    }

    pub fn performance_rules(&self) -> &PerformanceRules {
        &self.config.performance
    }

    pub fn taskbar_settings(&self) -> &TaskbarSettings {
        &self.config.settings.taskbar
    }

    pub fn taskbar_widget_settings(&self) -> &TaskbarWidgetSettings {
        &self.config.settings.taskbar_widget
    }

    pub fn set_taskbar_status(&mut self, status: TaskbarRuntimeStatus) {
        self.taskbar_status = status;
    }

    pub fn set_system_metrics(&mut self, metrics: SystemMetricsSnapshot) {
        self.system_metrics = metrics;
    }

    pub fn take_taskbar_dirty(&mut self) -> bool {
        let dirty = self.taskbar_dirty;
        self.taskbar_dirty = false;
        dirty
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.paths.base_dir().join("cache")
    }

    pub fn widgets_dir(&self) -> PathBuf {
        self.paths.widgets_dir()
    }

    pub fn take_widget_packages_dirty(&mut self) -> bool {
        let dirty = self.widget_packages_dirty;
        self.widget_packages_dirty = false;
        dirty
    }

    pub fn desktop_widgets_settings(&self) -> &DesktopWidgetsSettings {
        &self.config.settings.desktop_widgets
    }

    pub fn set_desktop_widgets_status(&mut self, status: DesktopWidgetsRuntimeStatus) {
        self.desktop_widgets_status = status;
    }

    pub fn set_audio_bands(&mut self, bands: [f32; 16]) {
        self.audio_bands = bands;
    }

    pub fn take_desktop_widgets_dirty(&mut self) -> bool {
        let dirty = self.desktop_widgets_dirty;
        self.desktop_widgets_dirty = false;
        dirty
    }

    pub fn take_pending_timer_actions(&mut self) -> Vec<DesktopTimerAction> {
        std::mem::take(&mut self.pending_timer_actions)
    }

    pub fn take_pending_media_actions(&mut self) -> Vec<DesktopMediaAction> {
        std::mem::take(&mut self.pending_media_actions)
    }

    pub fn take_pending_weather_refresh(&mut self) -> bool {
        let pending = self.pending_weather_refresh;
        self.pending_weather_refresh = false;
        pending
    }

    /// Persists a completed user drag-and-drop position atomically to `settings.json`.
    pub fn commit_desktop_widget_position(
        &mut self,
        kind: DesktopWidgetKind,
        monitor_key: Option<String>,
        x_px: i32,
        y_px: i32,
    ) {
        let inst = self.config.settings.desktop_widgets.instance_mut(kind);
        inst.monitor_key = monitor_key;
        inst.x_px = x_px.clamp(-16_384, 16_384);
        inst.y_px = y_px.clamp(-16_384, 16_384);
        self.persist_config();
    }

    /// Returns `true` if at least one monitor is actively rendering an animated shader/video.
    pub fn has_any_active_shader(&self) -> bool {
        self.monitors.values().any(|s| {
            s.state == MonitorRuntimeState::Active && !s.idle_no_redraw && s.backend.is_some()
        })
    }

    pub fn enabled_app_rules(&self) -> &[AppRule] {
        &self.cached_app_rules
    }

    pub fn db(&self) -> &LibraryDb {
        &self.db
    }

    #[cfg(test)]
    pub fn db_mut(&mut self) -> &mut LibraryDb {
        &mut self.db
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn has_active_playlist(&self) -> bool {
        !self.playlists.is_empty()
    }

    pub fn connected_monitors(&self) -> Vec<MonitorInfo> {
        self.monitor_order
            .iter()
            .filter_map(|k| self.monitors.get(k).map(|s| s.info.clone()))
            .collect()
    }

    /// Re-enumerates connected displays, updates changed surface rectangles, removes disconnected
    /// monitors, and attaches persisted assignments to newly discovered monitors.
    pub fn refresh_monitors(&mut self) {
        let fresh = self
            .hooks
            .enumerate_monitors(self.config.settings.monitor_id_mode);
        let fresh_keys: Vec<String> = fresh.iter().map(|m| m.monitor_key.clone()).collect();

        // Remove disconnected monitors cleanly.
        let stale_keys: Vec<String> = self
            .monitors
            .keys()
            .filter(|k| !fresh_keys.contains(k))
            .cloned()
            .collect();
        for stale in stale_keys {
            if let Some(mut slot) = self.monitors.remove(&stale) {
                slot.stop_and_free_backend();
                if let Some(surf) = slot.surface.take() {
                    let _ = self.host.destroy_surface(surf);
                }
            }
            self.playlists.remove(&stale);
        }

        // Insert or update active monitors.
        self.monitor_order.clear();
        for mon in fresh {
            let key = mon.monitor_key.clone();
            self.monitor_order.push(key.clone());
            if let Some(slot) = self.monitors.get_mut(&key) {
                let rect_changed = slot.info.x != mon.x
                    || slot.info.y != mon.y
                    || slot.info.width != mon.width
                    || slot.info.height != mon.height;
                slot.info = mon.clone();
                if rect_changed {
                    if let Some(surf) = slot.surface {
                        let _ = self
                            .host
                            .update_surface_rect(surf, PhysicalRect::from(&mon));
                    }
                    if let Some(backend) = slot.backend.as_mut() {
                        let _ = backend.resize(mon.width, mon.height);
                        slot.idle_no_redraw = false;
                    }
                }
            } else {
                let mut slot = MonitorSlot::new(mon);
                if let Some(saved) = self.config.assignments.get(&key) {
                    slot.monitor_muted = saved.muted;
                }
                self.monitors.insert(key, slot);
            }
        }
    }

    /// Restores saved monitor assignments and activates `Login`-triggered playlists on startup.
    fn restore_persisted_assignments(&mut self, now: Instant) {
        let saved: Vec<(String, MonitorAssignment)> = self
            .config
            .assignments
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        for (mon_key, assignment) in saved {
            if !self.monitors.contains_key(&mon_key) {
                continue;
            }
            if let Some(slot) = self.monitors.get_mut(&mon_key) {
                slot.monitor_muted = assignment.muted;
            }
            if let Some(pl_id) = assignment.playlist_id
                && let Ok(Some(pl)) = self.db.get_playlist(&pl_id) {
                    let trigger = pl.trigger_mode;
                    let mut rt = PlaylistRuntime::new(pl, now, self.make_seed(&mon_key));
                    if trigger == PlaylistTriggerMode::Login && rt.playlist.entries.len() >= 2 {
                        let _ = rt.choose_next_index();
                    }
                    let wp_to_apply = self.pick_valid_playlist_wallpaper(&mut rt, true);
                    self.playlists.insert(mon_key.clone(), rt);
                    if let Some(wp_id) = wp_to_apply {
                        let _ = self.apply_wallpaper_to_monitor(&mon_key, &wp_id);
                        continue;
                    }
                }
            if let Some(wp_id) = assignment.wallpaper_id
                && let Err(err) = self.apply_wallpaper_to_monitor(&mon_key, &wp_id) {
                    tracing::warn!(monitor = %mon_key, wallpaper_id = %wp_id, error = %err, "failed to restore saved wallpaper");
                }
        }
    }

    /// Handles a single framed [`IpcEnvelope<IpcRequest>`] and returns the corresponding response envelope.
    pub fn handle_envelope(&mut self, env: IpcEnvelope<IpcRequest>) -> IpcEnvelope<IpcResponse> {
        let response = self.handle_request(env.payload);
        IpcEnvelope::new(env.request_id, response)
    }

    /// Dispatches all 21 `IpcRequest` variants from `rwe_core::ipc`.
    pub fn handle_request(&mut self, req: IpcRequest) -> IpcResponse {
        match req {
            IpcRequest::Ping => IpcResponse::Pong {
                daemon_pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                protocol_version: PROTOCOL_VERSION,
            },
            IpcRequest::GetTelemetry => IpcResponse::Telemetry(self.build_telemetry(Instant::now())),
            IpcRequest::GetState => IpcResponse::State {
                monitors: self.connected_monitors(),
                layout_mode: self.config.layout_mode,
                assignments: self.config.assignments.clone(),
                settings: self.config.settings.clone(),
                rules: self.config.performance.clone(),
            },
            IpcRequest::ApplyWallpaper {
                target,
                wallpaper_id,
                layout_mode,
            } => self.handle_apply_wallpaper(target, &wallpaper_id, layout_mode),
            IpcRequest::ClearMonitor { target } => self.handle_clear_monitor(target),
            IpcRequest::UpdatePlaybackOverride {
                wallpaper_id,
                override_cfg,
                persist,
            } => self.handle_update_playback_override(&wallpaper_id, override_cfg, persist),
            IpcRequest::UpdateWallpaperProperty {
                wallpaper_id,
                prop_key,
                value,
                persist,
            } => self.handle_update_wallpaper_property(&wallpaper_id, &prop_key, value, persist),
            IpcRequest::SetGlobalPlayback { command } => self.handle_global_playback(command),
            IpcRequest::IdentifyMonitors => {
                let mons = self.connected_monitors();
                self.hooks.identify_monitors(&mons);
                IpcResponse::Ok
            }
            IpcRequest::SaveDisplayProfile { name } => self.handle_save_display_profile(&name),
            IpcRequest::ApplyDisplayProfile { profile_id } => {
                self.handle_apply_display_profile(&profile_id)
            }
            IpcRequest::ImportMedia { paths, mode } => self.handle_import_media(&paths, mode),
            IpcRequest::PlaylistControl {
                monitor_key,
                action,
            } => self.handle_playlist_control(&monitor_key, action, Instant::now()),
            IpcRequest::UpdatePerformanceRules { rules } => {
                self.config.performance = rules.clamped();
                self.persist_config();
                IpcResponse::Ok
            }
            IpcRequest::UpsertAppRule { rule } => match self.db.upsert_app_rule(&rule) {
                Ok(()) => {
                    self.cached_app_rules = self.db.list_enabled_app_rules().unwrap_or_default();
                    IpcResponse::Ok
                }
                Err(err) => err_resp("db_error", err.to_string()),
            },
            IpcRequest::DeleteAppRule { rule_id } => match self.db.delete_app_rule(&rule_id) {
                Ok(_) => {
                    self.cached_app_rules = self.db.list_enabled_app_rules().unwrap_or_default();
                    IpcResponse::Ok
                }
                Err(err) => err_resp("db_error", err.to_string()),
            },
            IpcRequest::ListRunningProcesses => {
                IpcResponse::RunningProcesses(self.hooks.list_running_processes())
            }
            IpcRequest::UpdateSettings { settings, hotkeys } => {
                self.handle_update_settings(settings, hotkeys)
            }
            IpcRequest::UpdateTaskbar { taskbar, widget } => {
                if let Some(tb) = taskbar {
                    let mut cleaned = tb.clamped();
                    let _ = cleaned.heal_enabled_normal_trap();
                    self.config.settings.taskbar = cleaned;
                }
                if let Some(w) = widget {
                    self.config.settings.taskbar_widget = w.clamped();
                }
                self.taskbar_dirty = true;
                self.persist_config();
                IpcResponse::Ok
            }
            IpcRequest::UpdateDesktopWidgets { config } => {
                self.config.settings.desktop_widgets = config.clamped();
                self.desktop_widgets_dirty = true;
                self.persist_config();
                IpcResponse::Ok
            }
            IpcRequest::SearchWeatherCity { query } => {
                let provider = WinHttpWeatherProvider::new(self.cache_dir());
                match provider.search_cities(&query) {
                    Ok(results) => IpcResponse::WeatherCities { results },
                    Err(err) => err_resp("weather_search_failed", err),
                }
            }
            IpcRequest::RefreshWeatherNow => {
                self.pending_weather_refresh = true;
                IpcResponse::Ok
            }
            IpcRequest::TimerControl { action } => {
                if let DesktopTimerAction::SetCountdownSecs(secs) = action {
                    self.config.settings.desktop_widgets.timer.countdown_secs =
                        secs.clamp(10, 86_400);
                    self.persist_config();
                } else if let DesktopTimerAction::SetMode(mode) = action {
                    self.config.settings.desktop_widgets.timer.mode = mode;
                    self.persist_config();
                }
                self.pending_timer_actions.push(action);
                self.desktop_widgets_dirty = true;
                IpcResponse::Ok
            }
            IpcRequest::MediaControl { action } => {
                self.pending_media_actions.push(action);
                IpcResponse::Ok
            }
            IpcRequest::ResetDesktopWidgetLayout => {
                self.config
                    .settings
                    .desktop_widgets
                    .apply_preset("reset_positions");
                self.desktop_widgets_dirty = true;
                self.persist_config();
                IpcResponse::Ok
            }
            IpcRequest::ListWidgetPackages => {
                let builtin = crate::desktop_widgets::hot_reload::discover_builtin_widgets_dirs();
                let reg = crate::desktop_widgets::hot_reload::WidgetPackageRegistry::new(
                    self.paths.widgets_dir(),
                    builtin,
                );
                IpcResponse::WidgetPackages(reg.summaries())
            }
            IpcRequest::InstallWidgetPackage { path, force } => {
                match rwe_core::widget_pkg::install_package(&path, &self.paths.widgets_dir(), force) {
                    Ok(result) => {
                        self.widget_packages_dirty = true;
                        self.desktop_widgets_dirty = true;
                        IpcResponse::WidgetPackageInstalled(result)
                    }
                    Err(err) => err_resp("widget_package_install_failed", err.to_string()),
                }
            }
            IpcRequest::UninstallWidgetPackage { package_id } => {
                match rwe_core::widget_pkg::uninstall_package(&self.paths.widgets_dir(), &package_id) {
                    Ok(()) => {
                        self.widget_packages_dirty = true;
                        self.desktop_widgets_dirty = true;
                        IpcResponse::Ok
                    }
                    Err(err) => err_resp("widget_package_uninstall_failed", err.to_string()),
                }
            }
            IpcRequest::ReloadWidgetPackages => {
                self.widget_packages_dirty = true;
                self.desktop_widgets_dirty = true;
                IpcResponse::Ok
            }
            IpcRequest::CheckForUpdates { repo_slug } => {
                let slug = repo_slug
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| self.config.settings.update_repo_slug.clone());
                let res =
                    rwe_win_desktop::check_github_latest_release(&slug, rwe_core::APP_VERSION);
                IpcResponse::UpdateInfo(res)
            }
            IpcRequest::ReloadDesktopAttachment => self.handle_reload_desktop_attachment(),
            IpcRequest::OpenUi => match self.hooks.spawn_ui() {
                Ok(()) => IpcResponse::Ok,
                Err(err) => err_resp("open_ui_failed", err),
            },
            IpcRequest::ShutdownDaemon => {
                self.shutdown_requested = true;
                IpcResponse::Ok
            }
        }
    }

    /// Applies an action emitted by the S08 System Tray menu or icon double-click.
    pub fn handle_tray_action(&mut self, action: TrayAction) {
        match action {
            TrayAction::OpenLibrary | TrayAction::OpenSettings => {
                let _ = self.handle_request(IpcRequest::OpenUi);
            }
            TrayAction::TogglePause => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::TogglePause,
                });
            }
            TrayAction::ToggleMute => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::ToggleMute,
                });
            }
            TrayAction::NextWallpaper => {
                let target_mon = self
                    .playlists
                    .keys()
                    .next()
                    .cloned()
                    .unwrap_or_else(|| "primary".to_string());
                let _ = self.handle_request(IpcRequest::PlaylistControl {
                    monitor_key: target_mon,
                    action: PlaylistAction::Next,
                });
            }
            TrayAction::ToggleLockWidgets => {
                let mut cfg = self.config.settings.desktop_widgets.clone();
                cfg.layout_locked = !cfg.layout_locked;
                let _ = self.handle_request(IpcRequest::UpdateDesktopWidgets { config: cfg });
            }
            TrayAction::ToggleTaskbarEnabled => {
                let mut tb = self.config.settings.taskbar.clone();
                if tb.enabled {
                    tb.enabled = false;
                } else {
                    tb.activate(true);
                }
                let _ = self.handle_request(IpcRequest::UpdateTaskbar {
                    taskbar: Some(tb.clamped()),
                    widget: None,
                });
            }
            TrayAction::SetTaskbarStyle(style) => {
                let mut tb = self.config.settings.taskbar.clone();
                if style == rwe_core::TaskbarStyle::Normal {
                    tb.enabled = false;
                } else {
                    let was_enabled = tb.enabled;
                    tb.desktop.style = style;
                    match style {
                        rwe_core::TaskbarStyle::Clear => tb.desktop.color_rgba[3] = 0,
                        rwe_core::TaskbarStyle::Acrylic if tb.desktop.color_rgba[3] < 24 => {
                            tb.desktop.color_rgba[3] = 160;
                        }
                        rwe_core::TaskbarStyle::Blur if tb.desktop.color_rgba[3] == 0 => {
                            tb.desktop.color_rgba[3] = 128;
                        }
                        rwe_core::TaskbarStyle::Opaque if tb.desktop.color_rgba[3] < 180 => {
                            tb.desktop.color_rgba[3] = 235;
                        }
                        _ => {}
                    }
                    tb.activate(!was_enabled);
                }
                let _ = self.handle_request(IpcRequest::UpdateTaskbar {
                    taskbar: Some(tb.clamped()),
                    widget: None,
                });
            }
            TrayAction::RestoreStockTaskbar => {
                let mut tb = self.config.settings.taskbar.clone();
                tb.enabled = false;
                let _ = self.handle_request(IpcRequest::UpdateTaskbar {
                    taskbar: Some(tb.clamped()),
                    widget: None,
                });
            }
            TrayAction::ApplyWidgetPreset(preset_name) => {
                let mut cfg = self.config.settings.desktop_widgets.clone();
                if cfg.apply_preset(preset_name) {
                    let _ = self.handle_request(IpcRequest::UpdateDesktopWidgets { config: cfg });
                }
            }
            TrayAction::TurnAllWidgetsOff => {
                let mut cfg = self.config.settings.desktop_widgets.clone();
                for inst in &mut cfg.instances {
                    inst.enabled = false;
                }
                let _ = self.handle_request(IpcRequest::UpdateDesktopWidgets { config: cfg });
            }
            TrayAction::SetFpsCap(fps) => {
                let mut rules = self.config.performance.clone();
                rules.fps_cap = fps.clamp(10, 120);
                let _ = self.handle_request(IpcRequest::UpdatePerformanceRules { rules });
            }
            TrayAction::SetLanguage(lang) => {
                let mut settings = self.config.settings.clone();
                settings.ui_language = lang;
                let _ = self.handle_request(IpcRequest::UpdateSettings {
                    settings,
                    hotkeys: None,
                });
            }
            TrayAction::ReloadDesktopAttachment => {
                let _ = self.handle_request(IpcRequest::ReloadDesktopAttachment);
            }
            TrayAction::Quit => {
                self.shutdown_requested = true;
            }
        }
    }

    /// Records an Explorer restart for the experimental TAP kill-switch.
    /// Returns `true` if the kill-switch tripped and disabled TAP.
    pub fn on_explorer_restarted_check_tap_kill_switch(&mut self) -> bool {
        if !self.config.settings.taskbar.experimental_tap_enabled {
            return false;
        }
        let now_unix = chrono::Utc::now().timestamp();
        let tripped = rwe_win_desktop::record_explorer_crash_and_check_kill_switch(
            &mut self.config.settings.taskbar.tap_explorer_crash_timestamps,
            now_unix,
        );
        if tripped {
            self.config.settings.taskbar.experimental_tap_enabled = false;
            self.config.settings.taskbar.tap_kill_switch_tripped = true;
            tracing::warn!(
                "Experimental Win11 XAML TAP kill-switch tripped (>=2 Explorer restarts in 10 min); disabling TAP and restoring stock taskbar"
            );
        }
        let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
        tripped
    }

    /// Applies an interactive click action emitted by [`crate::taskbar_widget::TaskbarWidgetOverlay`].
    pub fn handle_widget_action(&mut self, action: WidgetAction) {
        match action {
            WidgetAction::TogglePause => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::TogglePause,
                });
            }
            WidgetAction::ToggleMute => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::ToggleMute,
                });
            }
            WidgetAction::NextWallpaper => {
                self.handle_tray_action(TrayAction::NextWallpaper);
            }
            WidgetAction::OpenUi => {
                let _ = self.handle_request(IpcRequest::OpenUi);
            }
        }
    }

    /// Applies per-monitor occlusion/power pause decisions (`Active`, `Paused`, `StoppedFreeMemory`).
    ///
    /// When `PauseAction::StopFreeMemory` is triggered, the monitor's renderer backend is explicitly
    /// dropped via `backend.stop_and_free_memory()` to free GPU/decoder RAM & VRAM immediately.
    pub fn apply_pause_decisions(
        &mut self,
        decisions: &HashMap<String, PauseDecision>,
        now: Instant,
    ) {
        // Check if any per-app rule requested loading a Display Profile.
        if let Some(profile_id) = decisions.values().find_map(|d| {
            if d.action == PauseAction::LoadProfile {
                d.target_profile_id.clone()
            } else {
                None
            }
        }) {
            if self.active_rule_profile_id.as_deref() != Some(profile_id.as_str()) {
                let resp = self.handle_apply_display_profile(&profile_id);
                if !matches!(resp, IpcResponse::Error { .. }) {
                    self.active_rule_profile_id = Some(profile_id);
                }
            }
        } else {
            self.active_rule_profile_id = None;
        }

        let keys: Vec<String> = self.monitor_order.clone();
        for key in keys {
            let decision = if self.global_paused {
                PauseDecision {
                    action: PauseAction::Pause,
                    reason: PauseReason::Manual,
                    triggering_process: None,
                    target_profile_id: None,
                }
            } else {
                decisions.get(&key).cloned().unwrap_or_default()
            };

            let Some(slot) = self.monitors.get(&key) else {
                continue;
            };
            if slot.wallpaper_id.is_none() {
                continue;
            }
            let prev_state = slot.state;
            let wp_id_opt = slot.wallpaper_id.clone();

            match decision.action {
                PauseAction::StopFreeMemory => {
                    let mut surface_to_destroy = None;
                    if let Some(slot) = self.monitors.get_mut(&key) {
                        slot.stop_and_free_backend();
                        surface_to_destroy = slot.surface.take();
                        slot.state = MonitorRuntimeState::StoppedFreeMemory;
                        slot.pause_reason = decision.reason;
                        slot.triggering_process = decision.triggering_process;
                        slot.rule_muted = true;
                        slot.backend_label = "Stopped (Freed)".to_string();
                    }
                    if let Some(surf) = surface_to_destroy {
                        let _ = self.host.destroy_surface(surf);
                    }
                }
                PauseAction::Pause => {
                    let needs_rebuild = self
                        .monitors
                        .get(&key)
                        .is_some_and(|s| s.backend.is_none() && s.wallpaper_id.is_some());
                    if needs_rebuild {
                        if let Some(slot) = self.monitors.get_mut(&key) {
                            slot.rule_muted = false;
                        }
                        if let Some(wp_id) = wp_id_opt.as_deref() {
                            let _ = self.apply_wallpaper_to_monitor(&key, wp_id);
                        }
                    }
                    if let Some(slot) = self.monitors.get_mut(&key) {
                        if let Some(backend) = slot.backend.as_mut() {
                            let _ = backend.set_paused(true);
                        }
                        slot.state = MonitorRuntimeState::Paused;
                        slot.pause_reason = decision.reason;
                        slot.triggering_process = decision.triggering_process;
                        slot.fps_tracker.reset();
                        slot.idle_no_redraw = true;
                    }
                }
                PauseAction::Mute => {
                    let needs_rebuild = self
                        .monitors
                        .get(&key)
                        .is_some_and(|s| s.backend.is_none() && s.wallpaper_id.is_some());
                    if needs_rebuild
                        && let Some(wp_id) = wp_id_opt.as_deref() {
                            let _ = self.apply_wallpaper_to_monitor(&key, wp_id);
                        }
                    if let Some(slot) = self.monitors.get_mut(&key) {
                        slot.rule_muted = true;
                        slot.pause_reason = decision.reason;
                        slot.triggering_process = decision.triggering_process;
                        if let Some(backend) = slot.backend.as_mut() {
                            let _ = backend.set_paused(false);
                        }
                        slot.state = MonitorRuntimeState::Active;
                        slot.idle_no_redraw = false;
                    }
                    self.sync_monitor_effective_override(&key);
                }
                PauseAction::KeepRunning | PauseAction::LoadProfile => {
                    let was_paused_or_stopped = matches!(
                        prev_state,
                        MonitorRuntimeState::Paused | MonitorRuntimeState::StoppedFreeMemory
                    );
                    let needs_rebuild = self
                        .monitors
                        .get(&key)
                        .is_some_and(|s| s.backend.is_none() && s.wallpaper_id.is_some());

                    if let Some(slot) = self.monitors.get_mut(&key) {
                        slot.rule_muted = false;
                        slot.pause_reason = PauseReason::None;
                        slot.triggering_process = None;
                    }

                    // If resuming from pause/stop and an `OnPause` playlist is active, advance now!
                    if was_paused_or_stopped
                        && self
                            .playlists
                            .get(&key)
                            .is_some_and(|p| p.playlist.trigger_mode == PlaylistTriggerMode::OnPause)
                    {
                        let _ = self.handle_playlist_control(&key, PlaylistAction::Next, now);
                    } else {
                        if needs_rebuild {
                            if let Some(wp_id) = wp_id_opt.as_deref() {
                                let _ = self.apply_wallpaper_to_monitor(&key, wp_id);
                            }
                        } else if let Some(slot) = self.monitors.get_mut(&key) {
                            if let Some(backend) = slot.backend.as_mut() {
                                let _ = backend.set_paused(false);
                            }
                            slot.state = MonitorRuntimeState::Active;
                            slot.idle_no_redraw = false;
                        }
                        self.sync_monitor_effective_override(&key);
                    }
                }
            }

            if let Some(slot) = self.monitors.get(&key)
                && slot.state != prev_state
            {
                tracing::info!(
                    monitor_key = %key,
                    prev_state = ?prev_state,
                    new_state = ?slot.state,
                    reason = ?slot.pause_reason,
                    triggering_process = ?slot.triggering_process,
                    "monitor runtime state transitioned"
                );
            }
        }
    }

    /// Advances active playlist timers and `TimeOfDay` schedules (`F05`).
    pub fn tick_playlists(&mut self, now: Instant) {
        let local = chrono::Local::now();
        let current_minutes = (local.hour() * 60 + local.minute()) as u16;
        self.tick_playlists_with_local_minutes(now, current_minutes);
    }

    /// Deterministic testable entrypoint for advancing playlist timers & `TimeOfDay` schedules.
    pub fn tick_playlists_with_local_minutes(&mut self, now: Instant, current_minutes: u16) {
        let keys: Vec<String> = self.playlists.keys().cloned().collect();
        for mon_key in keys {
            let is_fullscreen_paused = self.monitors.get(&mon_key).is_some_and(|slot| {
                slot.pause_reason == PauseReason::OtherAppFullscreen
                    && matches!(
                        slot.state,
                        MonitorRuntimeState::Paused | MonitorRuntimeState::StoppedFreeMemory
                    )
            });

            let mut advance_to_wp: Option<String> = None;

            if let Some(rt) = self.playlists.get_mut(&mon_key) {
                let dt = now.saturating_duration_since(rt.last_tick);
                rt.last_tick = now;

                if rt.playlist.entries.len() < 2 {
                    continue;
                }

                match rt.playlist.trigger_mode {
                    PlaylistTriggerMode::Timer => {
                        let frozen = rt.timer_paused
                            || (rt.playlist.pause_timer_on_fullscreen && is_fullscreen_paused);
                        if !frozen {
                            rt.elapsed_active += dt;
                            let interval =
                                Duration::from_secs(u64::from(rt.playlist.interval_seconds.max(10)));
                            if rt.elapsed_active >= interval {
                                rt.elapsed_active = Duration::ZERO;
                                let _ = rt.choose_next_index();
                                advance_to_wp = Some(String::new());
                            }
                        }
                    }
                    PlaylistTriggerMode::TimeOfDay => {
                        if !rt.timer_paused
                            && let Some(slot_idx) =
                                resolve_time_of_day_slot(&rt.playlist.entries, current_minutes)
                                && rt.last_tod_slot != Some(slot_idx) {
                                    rt.last_tod_slot = Some(slot_idx);
                                    rt.current_index = slot_idx;
                                    advance_to_wp = Some(String::new());
                                }
                    }
                    PlaylistTriggerMode::Login | PlaylistTriggerMode::OnPause => {}
                }
            }

            if advance_to_wp.is_some()
                && let Some(mut rt) = self.playlists.remove(&mon_key) {
                    let wp_id = self.pick_valid_playlist_wallpaper(&mut rt, true);
                    self.playlists.insert(mon_key.clone(), rt);
                    if let Some(wp_id) = wp_id {
                        let _ = self.apply_wallpaper_to_monitor(&mon_key, &wp_id);
                    }
                }
        }
    }

    /// Ticks active renderer backends honoring the global FPS cap and returns the optimal sleep
    /// duration before the next frame or playlist deadline (`0 FPS` sleep when idle/paused!).
    pub fn tick_frame(&mut self, now: Instant) -> Duration {
        let fps_cap = self.config.performance.fps_cap.clamp(10, 144);
        let frame_interval = Duration::from_secs_f64(1.0 / f64::from(fps_cap));

        // Check any monitors scheduled for bounded `DeviceLost` backoff recovery.
        let retry_keys: Vec<(String, String)> = self
            .monitors
            .iter()
            .filter_map(|(k, slot)| {
                if let (Some(retry_at), Some(wp_id)) = (slot.next_retry_at, slot.wallpaper_id.as_ref())
                    && now >= retry_at {
                        return Some((k.clone(), wp_id.clone()));
                    }
                None
            })
            .collect();
        for (k, wp_id) in retry_keys {
            if let Some(slot) = self.monitors.get_mut(&k) {
                slot.next_retry_at = None;
            }
            let _ = self.apply_wallpaper_to_monitor(&k, &wp_id);
        }

        // Advance playlist schedules on each wake.
        self.tick_playlists(now);

        let has_active_redraw = self
            .monitors
            .values()
            .any(|s| s.state == MonitorRuntimeState::Active && !s.idle_no_redraw && s.backend.is_some());

        if !has_active_redraw {
            return self.compute_idle_sleep_duration(now);
        }

        let since_last = now.saturating_duration_since(self.last_frame_at);
        if since_last < frame_interval {
            return frame_interval - since_last;
        }

        let delta_sec = since_last.as_secs_f32().clamp(0.0001, 0.25);
        let now_sec = now.saturating_duration_since(self.started_at).as_secs_f64();
        self.last_frame_at = now;

        let span_uvs = if self.config.layout_mode == LayoutMode::Span {
            compute_span_uv_rects(&self.connected_monitors())
        } else {
            HashMap::new()
        };
        let (accent_rgba, night_light_factor) = self.hooks.accent_and_night_light();

        let keys: Vec<String> = self.monitor_order.clone();
        let mut any_still_animating = false;

        for key in keys {
            let Some(slot) = self.monitors.get_mut(&key) else {
                continue;
            };
            if slot.state != MonitorRuntimeState::Active || slot.idle_no_redraw {
                continue;
            }
            let uv_rect = span_uvs
                .get(&key)
                .copied()
                .unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let mouse_norm = self.hooks.cursor_norm_for_monitor(&slot.info);

            let ctx = FrameContext {
                now_sec,
                delta_sec,
                viewport_px: [slot.info.width.max(1), slot.info.height.max(1)],
                uv_rect,
                mouse_norm,
                accent_rgba,
                night_light_factor,
                audio_bands: self.audio_bands,
            };

            let outcome = match slot.backend.as_mut() {
                Some(backend) => backend.tick_and_present(&ctx),
                None => continue,
            };

            match outcome {
                Ok(RenderOutcome::Presented) => {
                    slot.fps_tracker.record_frame(now);
                    slot.device_lost_retries = 0;
                    slot.last_error = None;
                    any_still_animating = true;
                }
                Ok(RenderOutcome::Skipped) => {
                    any_still_animating = true;
                }
                Ok(RenderOutcome::IdleNoRedraw) => {
                    slot.idle_no_redraw = true;
                    slot.fps_tracker.reset();
                }
                Ok(RenderOutcome::DeviceLost) | Err(RendererError::DeviceLost(_)) => {
                    slot.stop_and_free_backend();
                    if slot.device_lost_retries < MAX_DEVICE_LOST_RETRIES {
                        let shift = slot.device_lost_retries.min(3);
                        let backoff_ms = 250u64 << shift; // 250ms -> 500ms -> 1s -> 2s
                        slot.device_lost_retries += 1;
                        slot.next_retry_at = Some(now + Duration::from_millis(backoff_ms));
                        slot.last_error = Some(format!(
                            "GPU device lost; retrying rebuild ({}/{MAX_DEVICE_LOST_RETRIES})",
                            slot.device_lost_retries
                        ));
                        tracing::warn!(
                            monitor = %key,
                            attempt = slot.device_lost_retries,
                            backoff_ms,
                            "DXGI device lost; scheduled backend rebuild"
                        );
                    } else {
                        slot.state = MonitorRuntimeState::Error;
                        slot.last_error = Some(
                            "GPU device lost repeatedly (max 5 retries exceeded). Use 'Reload Desktop Attachment' to recover."
                                .to_string(),
                        );
                    }
                }
                Err(err) => {
                    tracing::error!(monitor = %key, error = %err, "renderer backend frame error");
                    slot.state = MonitorRuntimeState::Error;
                    slot.last_error = Some(err.to_string());
                    slot.fps_tracker.reset();
                    slot.idle_no_redraw = true;
                }
            }
        }

        if any_still_animating {
            frame_interval
        } else {
            self.compute_idle_sleep_duration(now)
        }
    }

    /// Applies an action emitted by a registered global hotkey (`WM_HOTKEY`).
    pub fn handle_hotkey_action(&mut self, action: HotkeyAction, target_id: Option<&str>) {
        match action {
            HotkeyAction::TogglePause => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::TogglePause,
                });
            }
            HotkeyAction::ToggleMute => {
                let _ = self.handle_request(IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::ToggleMute,
                });
            }
            HotkeyAction::NextWallpaper => {
                self.handle_tray_action(TrayAction::NextWallpaper);
            }
            HotkeyAction::ToggleDesktopIcons => {
                if let Err(err) = toggle_desktop_icons() {
                    tracing::warn!(error = %err, "toggle_desktop_icons failed");
                }
            }
            HotkeyAction::LoadProfile => {
                if let Some(pid) = target_id {
                    let _ = self.handle_request(IpcRequest::ApplyDisplayProfile {
                        profile_id: pid.to_string(),
                    });
                }
            }
        }
    }

    /// Returns `true` if at least one monitor currently has an actively playing wallpaper.
    #[allow(dead_code)]
    pub fn has_any_active_monitor(&self) -> bool {
        self.monitors
            .values()
            .any(|s| s.wallpaper_id.is_some() && s.state == MonitorRuntimeState::Active)
    }

    /// Returns `true` if at least one monitor has a wallpaper assigned (even if currently
    /// `Paused` or `StoppedFreeMemory`), ensuring the 1s occlusion reconciler stays alive
    /// to auto-resume monitors after blocking apps close or minimize.
    pub fn has_any_assigned_monitor(&self) -> bool {
        self.monitors.values().any(|s| s.wallpaper_id.is_some())
    }

    /// Builds a complete live [`DaemonTelemetry`] snapshot.
    pub fn build_telemetry(&mut self, now: Instant) -> DaemonTelemetry {
        let global_muted = self.config.settings.global_muted;
        let global_audio_enabled = self.config.settings.global_audio_enabled;
        let mut backend_vram_sum: u64 = 0;
        let mut any_backend_alive = false;
        let monitors: Vec<MonitorTelemetry> = self
            .monitor_order
            .iter()
            .filter_map(|k| {
                self.monitors.get_mut(k).map(|s| {
                    if let Some(b) = s.backend.as_ref() {
                        any_backend_alive = true;
                        backend_vram_sum = backend_vram_sum.saturating_add(b.vram_usage_bytes());
                    }
                    s.snapshot_telemetry(now, global_muted, global_audio_enabled)
                })
            })
            .collect();

        let vram_bytes = if backend_vram_sum > 0 {
            backend_vram_sum
        } else if any_backend_alive {
            self.factory.query_vram_bytes()
        } else {
            0
        };
        let strategy = self.host.attach_strategy().as_str().to_string();

        let mut snap = self.telemetry.build_snapshot(
            vram_bytes,
            0.0,
            self.global_paused,
            global_muted,
            strategy,
            monitors,
        );
        snap.taskbar_status = self.taskbar_status.clone();
        snap.system_metrics = self.system_metrics;
        snap.desktop_widgets_status = self.desktop_widgets_status.clone();
        snap
    }

    /// Releases all renderer backends and detaches all desktop surfaces prior to daemon exit.
    pub fn shutdown_and_cleanup(&mut self) {
        for slot in self.monitors.values_mut() {
            slot.stop_and_free_backend();
            if let Some(surf) = slot.surface.take() {
                let _ = self.host.destroy_surface(surf);
            }
        }
        let _ = self.host.detach_all();
    }

    // ========================================================================
    // IPC Request Implementations
    // ========================================================================

    fn resolve_wallpaper_record(
        &self,
        id_or_slug: &str,
    ) -> Result<Option<Wallpaper>, rwe_core::CoreError> {
        if let Some(wp) = self.db.get_wallpaper(id_or_slug)? {
            return Ok(Some(wp));
        }
        if let Some(spec) = rwe_core::BundledShaderSpec::find(id_or_slug) {
            return self.db.get_wallpaper(spec.id);
        }
        Ok(None)
    }

    fn handle_apply_wallpaper(
        &mut self,
        target: MonitorTarget,
        wallpaper_id: &str,
        layout_mode: Option<LayoutMode>,
    ) -> IpcResponse {
        let wp = match self.resolve_wallpaper_record(wallpaper_id) {
            Ok(Some(w)) => w,
            Ok(None) => return err_resp("not_found", format!("wallpaper `{wallpaper_id}` not found")),
            Err(err) => return err_resp("db_error", err.to_string()),
        };

        if wp.compat_status == CompatStatus::Unsupported {
            return err_resp(
                "unsupported_wallpaper",
                wp.compat_note
                    .unwrap_or_else(|| "wallpaper format is unsupported".into()),
            );
        }

        if let Some(mode) = layout_mode {
            self.config.layout_mode = mode;
        }

        // In Span or Clone mode, applying a wallpaper applies across all connected displays.
        let effective_target = match self.config.layout_mode {
            LayoutMode::Span | LayoutMode::Clone => MonitorTarget::All,
            LayoutMode::PerDisplay => target,
        };

        let target_keys = self.resolve_monitor_target(&effective_target);
        if target_keys.is_empty() {
            return err_resp("no_monitors", "no connected monitors match target");
        }

        let mut applied_monitors = Vec::new();
        let mut warnings = Vec::new();

        for key in &target_keys {
            // Manual apply clears any active playlist on that monitor.
            self.playlists.remove(key);
            match self.apply_wallpaper_to_monitor(key, &wp.id) {
                Ok(()) => {
                    applied_monitors.push(key.clone());
                    let entry = self
                        .config
                        .assignments
                        .entry(key.clone())
                        .or_insert_with(|| MonitorAssignment {
                            monitor_key: key.clone(),
                            ..Default::default()
                        });
                    entry.wallpaper_id = Some(wp.id.clone());
                    entry.playlist_id = None;
                }
                Err(err) => {
                    warnings.push(format!("{key}: {err}"));
                }
            }
        }

        if applied_monitors.is_empty() && !warnings.is_empty() {
            return err_resp("apply_failed", warnings.join("; "));
        }

        let now_str = utc_now_rfc3339();
        let _ = self.db.mark_last_used(&wp.id, &now_str);
        self.config.settings.record_recent_wallpaper(&wp.id);
        self.persist_config();

        IpcResponse::Applied {
            applied_monitors,
            warnings,
        }
    }

    fn handle_clear_monitor(&mut self, target: MonitorTarget) -> IpcResponse {
        let keys = self.resolve_monitor_target(&target);
        for key in keys {
            self.playlists.remove(&key);
            if let Some(slot) = self.monitors.get_mut(&key) {
                slot.stop_and_free_backend();
                if let Some(surf) = slot.surface.take() {
                    let _ = self.host.destroy_surface(surf);
                }
                slot.wallpaper_id = None;
                slot.wallpaper_title = None;
                slot.backend_label = "Idle".to_string();
                slot.state = MonitorRuntimeState::Idle;
                slot.pause_reason = PauseReason::None;
                slot.triggering_process = None;
                slot.last_error = None;
            }
            if let Some(assign) = self.config.assignments.get_mut(&key) {
                assign.wallpaper_id = None;
                assign.playlist_id = None;
            }
        }
        self.persist_config();
        IpcResponse::Ok
    }

    fn handle_update_playback_override(
        &mut self,
        wallpaper_id: &str,
        override_cfg: PlaybackOverride,
        persist: bool,
    ) -> IpcResponse {
        let mut clamped = override_cfg.clamped();
        clamped.wallpaper_id = wallpaper_id.to_string();
        clamped.updated_at = utc_now_rfc3339();

        if persist
            && let Err(err) = self.db.upsert_playback_override(&clamped) {
                return err_resp("db_error", err.to_string());
            }

        let global_muted = self.config.settings.global_muted;
        let global_audio = self.config.settings.global_audio_enabled;

        for slot in self.monitors.values_mut() {
            if slot.wallpaper_id.as_deref() == Some(wallpaper_id) {
                let mut effective = clamped.clone();
                if slot.effective_muted(global_muted, global_audio) {
                    effective.muted = true;
                }
                if let Some(backend) = slot.backend.as_mut() {
                    if let Err(err) = backend.apply_playback_override(&effective) {
                        slot.last_error = Some(err.to_string());
                    } else if slot.state == MonitorRuntimeState::Active {
                        // Force redraw on static image or paused color-grading change.
                        slot.idle_no_redraw = false;
                    }
                }
            }
        }

        IpcResponse::Ok
    }

    fn handle_update_wallpaper_property(
        &mut self,
        wallpaper_id: &str,
        prop_key: &str,
        value: serde_json::Value,
        persist: bool,
    ) -> IpcResponse {
        if persist
            && let Err(err) = self
                .db
                .update_property_value(wallpaper_id, prop_key, &value)
            {
                return err_resp("db_error", err.to_string());
            }

        for slot in self.monitors.values_mut() {
            if slot.wallpaper_id.as_deref() == Some(wallpaper_id)
                && let Some(backend) = slot.backend.as_mut() {
                    if let Err(err) = backend.apply_property(prop_key, &value) {
                        slot.last_error = Some(err.to_string());
                    } else if slot.state == MonitorRuntimeState::Active {
                        slot.idle_no_redraw = false;
                    }
                }
        }

        IpcResponse::Ok
    }

    fn handle_global_playback(&mut self, command: PlaybackCommand) -> IpcResponse {
        match command {
            PlaybackCommand::Pause => self.global_paused = true,
            PlaybackCommand::Resume => self.global_paused = false,
            PlaybackCommand::TogglePause => self.global_paused = !self.global_paused,
            PlaybackCommand::Mute => {
                self.config.settings.global_muted = true;
                self.persist_config();
            }
            PlaybackCommand::Unmute => {
                self.config.settings.global_muted = false;
                self.persist_config();
            }
            PlaybackCommand::ToggleMute => {
                self.config.settings.global_muted = !self.config.settings.global_muted;
                self.persist_config();
            }
        }

        let keys: Vec<String> = self.monitor_order.clone();
        for key in keys {
            if let Some(slot) = self.monitors.get_mut(&key)
                && slot.wallpaper_id.is_some() {
                    if self.global_paused {
                        if let Some(backend) = slot.backend.as_mut() {
                            let _ = backend.set_paused(true);
                        }
                        slot.state = MonitorRuntimeState::Paused;
                        slot.pause_reason = PauseReason::Manual;
                        slot.fps_tracker.reset();
                        slot.idle_no_redraw = true;
                    } else if slot.pause_reason == PauseReason::Manual {
                        slot.pause_reason = PauseReason::None;
                        if let Some(backend) = slot.backend.as_mut() {
                            let _ = backend.set_paused(false);
                            slot.state = MonitorRuntimeState::Active;
                            slot.idle_no_redraw = false;
                        }
                    }
                }
            self.sync_monitor_effective_override(&key);
        }

        IpcResponse::PlaybackState {
            is_paused: self.global_paused,
            is_muted: self.config.settings.global_muted,
        }
    }

    fn handle_save_display_profile(&mut self, name: &str) -> IpcResponse {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return err_resp("invalid_input", "display profile name cannot be empty");
        }

        let now = utc_now_rfc3339();
        let existing = self
            .db
            .get_display_profile_by_name(trimmed)
            .ok()
            .flatten();
        let (id, created_at) = match existing {
            Some(p) => (p.id, p.created_at),
            None => (uuid::Uuid::new_v4().to_string(), now.clone()),
        };

        let profile = DisplayProfile {
            id: id.clone(),
            name: trimmed.to_string(),
            layout_mode: self.config.layout_mode,
            assignments: self.config.assignments.clone(),
            created_at,
            updated_at: now,
        };

        match self.db.upsert_display_profile(&profile) {
            Ok(()) => IpcResponse::ProfileSaved { profile_id: id },
            Err(err) => err_resp("db_error", err.to_string()),
        }
    }

    fn handle_apply_display_profile(&mut self, profile_id_or_name: &str) -> IpcResponse {
        let profile = match self.db.get_display_profile(profile_id_or_name) {
            Ok(Some(p)) => p,
            Ok(None) => match self.db.get_display_profile_by_name(profile_id_or_name) {
                Ok(Some(p)) => p,
                Ok(None) => {
                    return err_resp(
                        "not_found",
                        format!("display profile `{profile_id_or_name}` not found"),
                    );
                }
                Err(err) => return err_resp("db_error", err.to_string()),
            },
            Err(err) => return err_resp("db_error", err.to_string()),
        };

        self.config.layout_mode = profile.layout_mode;
        self.config.assignments = profile.assignments.clone();

        let mut applied_monitors = Vec::new();
        let mut warnings = Vec::new();
        let now = Instant::now();

        for (mon_key, assign) in &profile.assignments {
            if !self.monitors.contains_key(mon_key) {
                warnings.push(format!("monitor `{mon_key}` is not currently connected"));
                continue;
            }
            if let Some(slot) = self.monitors.get_mut(mon_key) {
                slot.monitor_muted = assign.muted;
            }
            if let Some(pl_id) = &assign.playlist_id {
                let resp = self.handle_playlist_control(
                    mon_key,
                    PlaylistAction::Activate {
                        playlist_id: pl_id.clone(),
                    },
                    now,
                );
                if let IpcResponse::Error { message, .. } = resp {
                    warnings.push(format!("{mon_key}: {message}"));
                } else {
                    applied_monitors.push(mon_key.clone());
                }
            } else if let Some(wp_id) = &assign.wallpaper_id {
                self.playlists.remove(mon_key);
                match self.apply_wallpaper_to_monitor(mon_key, wp_id) {
                    Ok(()) => applied_monitors.push(mon_key.clone()),
                    Err(err) => warnings.push(format!("{mon_key}: {err}")),
                }
            } else {
                let _ = self.handle_clear_monitor(MonitorTarget::Monitor(mon_key.clone()));
            }
        }

        self.persist_config();

        IpcResponse::Applied {
            applied_monitors,
            warnings,
        }
    }

    fn handle_import_media(&mut self, paths: &[PathBuf], mode: ImportMode) -> IpcResponse {
        let mut imported = Vec::new();
        let mut skipped = Vec::new();
        let mut errors = Vec::new();

        for input_path in paths {
            let effective_path = match mode {
                ImportMode::Link => input_path.clone(),
                ImportMode::Copy => match copy_import_target(input_path, &self.paths.library_media_dir()) {
                    Ok(copied) => copied,
                    Err(err) => {
                        errors.push(format!("{}: {err}", input_path.display()));
                        continue;
                    }
                },
            };

            let scanned = match scan_import_path(&effective_path) {
                Ok(items) => items,
                Err(err) => {
                    errors.push(format!("{}: {err}", effective_path.display()));
                    continue;
                }
            };

            for item in scanned {
                match self.db.get_wallpaper_by_source_path(&item.wallpaper.source_path) {
                    Ok(Some(_)) => {
                        skipped.push(item.wallpaper.source_path.clone());
                        continue;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        errors.push(format!("{}: {err}", item.wallpaper.source_path));
                        continue;
                    }
                }

                if let Err(err) = self.db.upsert_wallpaper(&item.wallpaper) {
                    errors.push(format!("{}: {err}", item.wallpaper.title));
                    continue;
                }
                if !item.properties.is_empty() {
                    let _ = self
                        .db
                        .replace_wallpaper_properties(&item.wallpaper.id, &item.properties);
                }
                let _ = self.db.upsert_playback_override(&item.playback_override);
                imported.push(item.wallpaper);
            }
        }

        let _ = self.thumb_cache.evict_to_budget();

        IpcResponse::ImportResult {
            imported,
            skipped,
            errors,
        }
    }

    fn handle_playlist_control(
        &mut self,
        monitor_key: &str,
        action: PlaylistAction,
        now: Instant,
    ) -> IpcResponse {
        let resolved_key = match self.resolve_single_monitor_key(monitor_key) {
            Some(k) => k,
            None => {
                return err_resp(
                    "monitor_not_found",
                    format!("no connected monitor matches `{monitor_key}`"),
                );
            }
        };

        match action {
            PlaylistAction::Activate { playlist_id } => {
                let pl = match self
                    .db
                    .get_playlist(&playlist_id)
                    .ok()
                    .flatten()
                    .or_else(|| self.db.get_playlist_by_name(&playlist_id).ok().flatten())
                {
                    Some(p) => p,
                    None => {
                        return err_resp(
                            "playlist_not_found",
                            format!("playlist `{playlist_id}` not found"),
                        );
                    }
                };
                let mut rt = PlaylistRuntime::new(pl, now, self.make_seed(&resolved_key));
                if rt.playlist.trigger_mode == PlaylistTriggerMode::TimeOfDay {
                    let local = chrono::Local::now();
                    let mins = (local.hour() * 60 + local.minute()) as u16;
                    if let Some(slot_idx) = resolve_time_of_day_slot(&rt.playlist.entries, mins) {
                        rt.current_index = slot_idx;
                        rt.last_tod_slot = Some(slot_idx);
                    }
                }
                let wp_opt = self.pick_valid_playlist_wallpaper(&mut rt, true);
                let state = rt.to_ipc_state(&resolved_key);
                let pl_real_id = rt.playlist.id.clone();
                self.playlists.insert(resolved_key.clone(), rt);

                let assign = self
                    .config
                    .assignments
                    .entry(resolved_key.clone())
                    .or_insert_with(|| MonitorAssignment {
                        monitor_key: resolved_key.clone(),
                        ..Default::default()
                    });
                assign.playlist_id = Some(pl_real_id);

                if let Some(wp_id) = wp_opt {
                    assign.wallpaper_id = Some(wp_id.clone());
                    if let Err(err) = self.apply_wallpaper_to_monitor(&resolved_key, &wp_id) {
                        return err_resp("apply_failed", err);
                    }
                }
                self.persist_config();
                IpcResponse::PlaylistState(state)
            }
            PlaylistAction::Deactivate => {
                self.playlists.remove(&resolved_key);
                if let Some(assign) = self.config.assignments.get_mut(&resolved_key) {
                    assign.playlist_id = None;
                }
                self.persist_config();
                IpcResponse::PlaylistState(ActivePlaylistState {
                    monitor_key: resolved_key,
                    playlist_id: None,
                    current_index: 0,
                    timer_paused: false,
                    next_switch_in_secs: None,
                })
            }
            PlaylistAction::Next => {
                let Some(mut rt) = self.playlists.remove(&resolved_key) else {
                    return err_resp(
                        "no_active_playlist",
                        format!("no active playlist on monitor `{resolved_key}`"),
                    );
                };
                let _ = rt.choose_next_index();
                let wp_opt = self.pick_valid_playlist_wallpaper(&mut rt, true);
                let state = rt.to_ipc_state(&resolved_key);
                self.playlists.insert(resolved_key.clone(), rt);

                if let Some(wp_id) = wp_opt {
                    if let Some(assign) = self.config.assignments.get_mut(&resolved_key) {
                        assign.wallpaper_id = Some(wp_id.clone());
                    }
                    let _ = self.apply_wallpaper_to_monitor(&resolved_key, &wp_id);
                    self.persist_config();
                }
                IpcResponse::PlaylistState(state)
            }
            PlaylistAction::Prev => {
                let Some(mut rt) = self.playlists.remove(&resolved_key) else {
                    return err_resp(
                        "no_active_playlist",
                        format!("no active playlist on monitor `{resolved_key}`"),
                    );
                };
                let _ = rt.choose_prev_index();
                let wp_opt = self.pick_valid_playlist_wallpaper(&mut rt, false);
                let state = rt.to_ipc_state(&resolved_key);
                self.playlists.insert(resolved_key.clone(), rt);

                if let Some(wp_id) = wp_opt {
                    if let Some(assign) = self.config.assignments.get_mut(&resolved_key) {
                        assign.wallpaper_id = Some(wp_id.clone());
                    }
                    let _ = self.apply_wallpaper_to_monitor(&resolved_key, &wp_id);
                    self.persist_config();
                }
                IpcResponse::PlaylistState(state)
            }
            PlaylistAction::PauseTimer => {
                let Some(rt) = self.playlists.get_mut(&resolved_key) else {
                    return err_resp("no_active_playlist", "no active playlist on monitor");
                };
                rt.timer_paused = true;
                IpcResponse::PlaylistState(rt.to_ipc_state(&resolved_key))
            }
            PlaylistAction::ResumeTimer => {
                let Some(rt) = self.playlists.get_mut(&resolved_key) else {
                    return err_resp("no_active_playlist", "no active playlist on monitor");
                };
                rt.timer_paused = false;
                rt.last_tick = now;
                IpcResponse::PlaylistState(rt.to_ipc_state(&resolved_key))
            }
            PlaylistAction::ToggleTimer => {
                let Some(rt) = self.playlists.get_mut(&resolved_key) else {
                    return err_resp("no_active_playlist", "no active playlist on monitor");
                };
                rt.timer_paused = !rt.timer_paused;
                rt.last_tick = now;
                IpcResponse::PlaylistState(rt.to_ipc_state(&resolved_key))
            }
            PlaylistAction::Reload { playlist_id } => {
                let Some(pl) = self.db.get_playlist(&playlist_id).ok().flatten() else {
                    return err_resp(
                        "playlist_not_found",
                        format!("playlist `{playlist_id}` not found"),
                    );
                };
                let state = if let Some(rt) = self.playlists.get_mut(&resolved_key) {
                    rt.playlist = pl;
                    if !rt.playlist.entries.is_empty() {
                        rt.current_index %= rt.playlist.entries.len();
                    } else {
                        rt.current_index = 0;
                    }
                    rt.to_ipc_state(&resolved_key)
                } else {
                    let rt = PlaylistRuntime::new(pl, now, self.make_seed(&resolved_key));
                    let st = rt.to_ipc_state(&resolved_key);
                    self.playlists.insert(resolved_key.clone(), rt);
                    st
                };
                IpcResponse::PlaylistState(state)
            }
        }
    }

    fn handle_update_settings(
        &mut self,
        mut settings: AppSettings,
        hotkeys: Option<Vec<HotkeyBinding>>,
    ) -> IpcResponse {
        settings.taskbar = settings.taskbar.clamped();
        settings.taskbar_widget = settings.taskbar_widget.clamped();
        settings.update_repo_slug = rwe_core::normalize_repo_slug(&settings.update_repo_slug)
            .unwrap_or_else(|| settings.update_repo_slug.trim().to_string());
        let autostart_changed = settings.autostart_enabled != self.config.settings.autostart_enabled;
        let id_mode_changed = settings.monitor_id_mode != self.config.settings.monitor_id_mode;
        let audio_changed = settings.global_muted != self.config.settings.global_muted
            || settings.global_audio_enabled != self.config.settings.global_audio_enabled;
        let taskbar_changed = settings.taskbar != self.config.settings.taskbar
            || settings.taskbar_widget != self.config.settings.taskbar_widget;

        self.config.settings = settings;
        if taskbar_changed {
            self.taskbar_dirty = true;
        }
        let new_cache_bytes =
            u64::from(self.config.settings.thumbnail_cache_max_mb.max(16)) * 1024 * 1024;
        self.thumb_cache.set_max_bytes(new_cache_bytes);
        let _ = self.thumb_cache.evict_to_budget();

        if autostart_changed
            && let Err(err) = self
                .hooks
                .apply_autostart(self.config.settings.autostart_enabled)
            {
                tracing::warn!(error = %err, "failed to update HKCU autostart entry");
            }

        if id_mode_changed {
            self.refresh_monitors();
        }

        if audio_changed {
            let keys: Vec<String> = self.monitor_order.clone();
            for key in keys {
                self.sync_monitor_effective_override(&key);
            }
        }

        let mut hotkey_conflicts = Vec::new();
        if let Some(bindings) = hotkeys {
            for b in &bindings {
                let _ = self.db.upsert_hotkey(b);
            }
            hotkey_conflicts = self.hooks.sync_hotkeys(&bindings);
        }

        self.persist_config();
        IpcResponse::SettingsUpdated { hotkey_conflicts }
    }

    fn handle_reload_desktop_attachment(&mut self) -> IpcResponse {
        let _ = self.host.verify_and_heal_zorder();

        // Full clean detach -> re-enumerate -> re-create surfaces & active backends.
        let active_wps: Vec<(String, String, bool)> = self
            .monitors
            .iter()
            .filter_map(|(k, s)| {
                s.wallpaper_id.as_ref().map(|wp| {
                    (
                        k.clone(),
                        wp.clone(),
                        s.state == MonitorRuntimeState::StoppedFreeMemory,
                    )
                })
            })
            .collect();

        for slot in self.monitors.values_mut() {
            slot.stop_and_free_backend();
            slot.surface = None;
        }
        let _ = self.host.detach_all();
        self.refresh_monitors();

        let mut attached = 0usize;
        for (mon_key, wp_id, was_stopped) in active_wps {
            if was_stopped {
                if let Some(slot) = self.monitors.get_mut(&mon_key) {
                    slot.wallpaper_id = Some(wp_id);
                    slot.state = MonitorRuntimeState::StoppedFreeMemory;
                }
                continue;
            }
            if self.apply_wallpaper_to_monitor(&mon_key, &wp_id).is_ok() {
                attached += 1;
            }
        }

        IpcResponse::Reloaded {
            strategy_used: self.host.attach_strategy().as_str().to_string(),
            monitors_attached: attached,
        }
    }

    // ========================================================================
    // Internal Monitor / Backend Helpers
    // ========================================================================

    fn apply_wallpaper_to_monitor(
        &mut self,
        monitor_key: &str,
        wallpaper_id: &str,
    ) -> Result<(), String> {
        let wp = self
            .db
            .get_wallpaper(wallpaper_id)
            .map_err(|e| format!("db error: {e}"))?
            .ok_or_else(|| format!("wallpaper `{wallpaper_id}` not found"))?;

        if wp.compat_status == CompatStatus::Unsupported {
            return Err(wp
                .compat_note
                .unwrap_or_else(|| "unsupported wallpaper format".into()));
        }

        if self.validate_file_existence && !Path::new(&wp.entry_file).is_file() {
            let _ = self.db.set_missing(&wp.id, true);
            return Err(format!("entry file is missing on disk: {}", wp.entry_file));
        }

        let mut override_cfg = self
            .db
            .get_or_default_playback_override(&wp.id)
            .unwrap_or_else(|_| PlaybackOverride::default_for(&wp.id));
        let properties = self
            .db
            .get_wallpaper_properties(&wp.id)
            .unwrap_or_default();

        let mon_info = self
            .monitors
            .get(monitor_key)
            .ok_or_else(|| format!("monitor `{monitor_key}` not connected"))?
            .info
            .clone();

        // Free any previous backend BEFORE creating a new one to keep peak RAM/VRAM bounded!
        let existing_surface = {
            let slot = self.monitors.get_mut(monitor_key).unwrap();
            slot.stop_and_free_backend();
            if slot.effective_muted(
                self.config.settings.global_muted,
                self.config.settings.global_audio_enabled,
            ) {
                override_cfg.muted = true;
            }
            slot.surface
        };

        let surface = match existing_surface {
            Some(surf) => {
                let _ = self
                    .host
                    .update_surface_rect(surf, PhysicalRect::from(&mon_info));
                surf
            }
            None => self
                .host
                .create_monitor_surface(monitor_key, PhysicalRect::from(&mon_info))
                .map_err(|e| format!("failed to attach desktop surface: {e}"))?,
        };

        let mut backend = self
            .factory
            .create(BackendCreateParams {
                wallpaper: &wp,
                surface,
                monitor: &mon_info,
                override_cfg: &override_cfg,
                properties: &properties,
                settings: &self.config.settings,
            })
            .map_err(|e| format!("renderer backend init failed: {e}"))?;

        let _ = backend.apply_playback_override(&override_cfg);
        for prop in &properties {
            let _ = backend.apply_property(&prop.prop_key, &prop.current_value);
        }

        let backend_label = backend.backend_label().to_string();
        let slot = self.monitors.get_mut(monitor_key).unwrap();
        slot.surface = Some(surface);
        slot.wallpaper_id = Some(wp.id);
        slot.wallpaper_title = Some(wp.title);
        slot.backend_label = backend_label;
        slot.last_error = None;
        slot.device_lost_retries = 0;
        slot.next_retry_at = None;

        if self.global_paused {
            let _ = backend.set_paused(true);
            slot.state = MonitorRuntimeState::Paused;
            slot.pause_reason = PauseReason::Manual;
            slot.idle_no_redraw = true;
        } else {
            let _ = backend.set_paused(false);
            slot.state = MonitorRuntimeState::Active;
            slot.pause_reason = PauseReason::None;
            slot.idle_no_redraw = false;
        }
        slot.backend = Some(backend);
        Ok(())
    }

    fn sync_monitor_effective_override(&mut self, monitor_key: &str) {
        let Some(slot) = self.monitors.get(monitor_key) else {
            return;
        };
        let Some(wp_id) = slot.wallpaper_id.clone() else {
            return;
        };
        let effective_muted = slot.effective_muted(
            self.config.settings.global_muted,
            self.config.settings.global_audio_enabled,
        );
        let mut ov = self
            .db
            .get_or_default_playback_override(&wp_id)
            .unwrap_or_else(|_| PlaybackOverride::default_for(&wp_id));
        if effective_muted {
            ov.muted = true;
        }
        if let Some(slot) = self.monitors.get_mut(monitor_key)
            && let Some(backend) = slot.backend.as_mut() {
                let _ = backend.apply_playback_override(&ov);
            }
    }

    fn pick_valid_playlist_wallpaper(
        &self,
        rt: &mut PlaylistRuntime,
        forward: bool,
    ) -> Option<String> {
        let len = rt.playlist.entries.len();
        if len == 0 {
            return None;
        }
        for attempt in 0..len {
            let idx = if attempt == 0 {
                rt.current_index % len
            } else if forward {
                (rt.current_index + attempt) % len
            } else {
                (rt.current_index + len - (attempt % len)) % len
            };
            let wp_id = &rt.playlist.entries[idx].wallpaper_id;
            if let Ok(Some(wp)) = self.db.get_wallpaper(wp_id) {
                let file_ok = !self.validate_file_existence || Path::new(&wp.entry_file).is_file();
                if !wp.is_missing && wp.compat_status != CompatStatus::Unsupported && file_ok {
                    rt.current_index = idx;
                    return Some(wp.id);
                }
                tracing::warn!(
                    playlist = %rt.playlist.name,
                    wallpaper_id = %wp.id,
                    "skipping missing or unsupported wallpaper in playlist"
                );
            }
        }
        None
    }

    fn resolve_monitor_target(&self, target: &MonitorTarget) -> Vec<String> {
        match target {
            MonitorTarget::All => self.monitor_order.clone(),
            MonitorTarget::Primary => self
                .monitor_order
                .iter()
                .find(|k| self.monitors.get(*k).is_some_and(|s| s.info.is_primary))
                .or_else(|| self.monitor_order.first())
                .cloned()
                .into_iter()
                .collect(),
            MonitorTarget::Monitor(key) => self
                .resolve_single_monitor_key(key)
                .into_iter()
                .collect(),
            MonitorTarget::Monitors(keys) => keys
                .iter()
                .filter_map(|k| self.resolve_single_monitor_key(k))
                .collect(),
        }
    }

    fn resolve_single_monitor_key(&self, key: &str) -> Option<String> {
        let trimmed = key.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("primary") {
            return self
                .monitor_order
                .iter()
                .find(|k| self.monitors.get(*k).is_some_and(|s| s.info.is_primary))
                .or_else(|| self.monitor_order.first())
                .cloned();
        }
        if self.monitors.contains_key(trimmed) {
            return Some(trimmed.to_string());
        }
        // Fallback: match by `layout_key` or case-insensitive `friendly_name`.
        self.monitor_order
            .iter()
            .find(|k| {
                self.monitors.get(*k).is_some_and(|s| {
                    s.info.layout_key == trimmed
                        || s.info.friendly_name.eq_ignore_ascii_case(trimmed)
                })
            })
            .cloned()
    }

    fn compute_idle_sleep_duration(&self, now: Instant) -> Duration {
        let mut sleep = MAX_IDLE_SLEEP;

        for slot in self.monitors.values() {
            if let Some(retry_at) = slot.next_retry_at {
                let rem = retry_at.saturating_duration_since(now);
                sleep = sleep.min(rem.max(Duration::from_millis(10)));
            }
        }

        for rt in self.playlists.values() {
            if rt.playlist.entries.len() < 2 || rt.timer_paused {
                continue;
            }
            if rt.playlist.trigger_mode == PlaylistTriggerMode::Timer {
                let interval = Duration::from_secs(u64::from(rt.playlist.interval_seconds.max(10)));
                let rem = interval.saturating_sub(rt.elapsed_active);
                sleep = sleep.min(rem.max(Duration::from_millis(50)));
            }
        }

        sleep
    }

    fn persist_config(&self) {
        if let Err(err) = save_config_atomic(&self.paths.settings_path(), &self.config) {
            tracing::warn!(error = %err, "failed to atomically persist settings.json");
        }
    }

    fn make_seed(&self, monitor_key: &str) -> u64 {
        let mut h = 0xCBF2_9CE4_8422_2325u64;
        for b in monitor_key.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h ^ (self.started_at.elapsed().as_nanos() as u64)
    }
}

// ============================================================================
// Pure Helpers: Time-of-Day Resolution & Import Copy
// ============================================================================

/// Resolves the active `TimeOfDay` playlist entry index for `current_minutes` (`0..1440`),
/// wrapping cleanly across midnight (`23:00` stays active at `02:00` until the first morning slot).
pub fn resolve_time_of_day_slot(entries: &[PlaylistEntry], current_minutes: u16) -> Option<usize> {
    let mut best_before_or_eq: Option<(u16, usize)> = None;
    let mut latest_overall: Option<(u16, usize)> = None;

    for (idx, entry) in entries.iter().enumerate() {
        let Some(hhmm) = entry.schedule_time_hhmm.as_deref() else {
            continue;
        };
        let Some(mins) = parse_hhmm_minutes(hhmm) else {
            continue;
        };

        if mins <= current_minutes {
            match best_before_or_eq {
                Some((prev_m, _)) if prev_m > mins => {}
                _ => best_before_or_eq = Some((mins, idx)),
            }
        }
        match latest_overall {
            Some((prev_m, _)) if prev_m > mins => {}
            _ => latest_overall = Some((mins, idx)),
        }
    }

    best_before_or_eq
        .or(latest_overall)
        .map(|(_, idx)| idx)
}

fn parse_hhmm_minutes(raw: &str) -> Option<u16> {
    let (h_str, m_str) = raw.trim().split_once(':')?;
    let h: u16 = h_str.parse().ok()?;
    let m: u16 = m_str.parse().ok()?;
    if h < 24 && m < 60 {
        Some(h * 60 + m)
    } else {
        None
    }
}

fn copy_import_target(src: &Path, dest_root: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_root)
        .map_err(|e| format!("failed to create library media dir: {e}"))?;
    let name = src
        .file_name()
        .ok_or_else(|| "source path has no file name".to_string())?;
    let target = dest_root.join(name);

    if src.is_file() {
        fs::copy(src, &target).map_err(|e| format!("failed to copy file: {e}"))?;
        Ok(target)
    } else if src.is_dir() {
        copy_dir_recursive(src, &target)?;
        Ok(target)
    } else {
        Err("source path does not exist".to_string())
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("mkdir failed: {e}"))?;
    for entry in fs::read_dir(src).map_err(|e| format!("read_dir failed: {e}"))? {
        let entry = entry.map_err(|e| format!("dir entry error: {e}"))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path).map_err(|e| format!("copy failed: {e}"))?;
        }
    }
    Ok(())
}

fn err_resp(code: &str, message: impl Into<String>) -> IpcResponse {
    IpcResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

// ============================================================================
// Headless & Test Mock Implementations (`MockBackendFactory`, `HeadlessSystemHooks`)
// ============================================================================

/// Shared observable counters for [`MockBackendFactory`] and [`MockMonitorBackend`].
#[derive(Debug, Default)]
pub struct MockBackendStats {
    pub created_count: AtomicU64,
    pub stopped_freed_count: AtomicU64,
    pub render_calls: AtomicU64,
    pub pause_true_calls: AtomicU64,
    pub pause_false_calls: AtomicU64,
    pub property_updates: AtomicU64,
    pub override_updates: AtomicU64,
}

/// Configurable mock [`MonitorBackend`] for `--headless` mode and automated tests.
pub struct MockMonitorBackend {
    label: &'static str,
    paused: bool,
    outcome_mode: RenderOutcome,
    stats: Arc<MockBackendStats>,
}

impl MonitorBackend for MockMonitorBackend {
    fn backend_label(&self) -> &'static str {
        self.label
    }

    fn resize(&mut self, _width: u32, _height: u32) -> Result<(), RendererError> {
        Ok(())
    }

    fn apply_playback_override(
        &mut self,
        _ov: &PlaybackOverride,
    ) -> Result<(), RendererError> {
        self.stats.override_updates.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn apply_property(
        &mut self,
        _key: &str,
        _value: &serde_json::Value,
    ) -> Result<(), RendererError> {
        self.stats.property_updates.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        if paused {
            self.stats.pause_true_calls.fetch_add(1, Ordering::SeqCst);
        } else {
            self.stats.pause_false_calls.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn tick_and_present(&mut self, _ctx: &FrameContext) -> Result<RenderOutcome, RendererError> {
        self.stats.render_calls.fetch_add(1, Ordering::SeqCst);
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }
        Ok(self.outcome_mode)
    }

    fn stop_and_free_memory(self: Box<Self>) {
        self.stats
            .stopped_freed_count
            .fetch_add(1, Ordering::SeqCst);
    }
}

/// Headless [`BackendFactory`] creating [`MockMonitorBackend`] instances.
pub struct MockBackendFactory {
    stats: Arc<MockBackendStats>,
    outcome_mode: RenderOutcome,
    simulated_vram_bytes: u64,
}

impl MockBackendFactory {
    pub fn new(stats: Arc<MockBackendStats>) -> Self {
        Self {
            stats,
            outcome_mode: RenderOutcome::Presented,
            simulated_vram_bytes: 16 * 1024 * 1024,
        }
    }

    #[cfg(test)]
    pub fn with_outcome(mut self, outcome: RenderOutcome) -> Self {
        self.outcome_mode = outcome;
        self
    }
}

impl BackendFactory for MockBackendFactory {
    fn create(
        &mut self,
        _params: BackendCreateParams<'_>,
    ) -> Result<Box<dyn MonitorBackend>, RendererError> {
        self.stats.created_count.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(MockMonitorBackend {
            label: "Mock Headless",
            paused: false,
            outcome_mode: self.outcome_mode,
            stats: Arc::clone(&self.stats),
        }))
    }

    fn query_vram_bytes(&self) -> u64 {
        let active = self
            .stats
            .created_count
            .load(Ordering::SeqCst)
            .saturating_sub(self.stats.stopped_freed_count.load(Ordering::SeqCst));
        active * self.simulated_vram_bytes
    }
}

/// Headless [`SystemHooks`] implementation for CI tests and `--headless` daemon execution.
pub struct HeadlessSystemHooks {
    pub monitors: Vec<MonitorInfo>,
    pub processes: Vec<ProcessSummary>,
    pub ui_spawn_count: Arc<AtomicU64>,
}

impl HeadlessSystemHooks {
    pub fn single_1080p() -> Self {
        Self {
            monitors: vec![MonitorInfo {
                monitor_key: "DISPLAY#MOCK-1".into(),
                layout_key: "layout-0-primary-1920x1080".into(),
                friendly_name: "Mock Primary 1080p".into(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                work_x: 0,
                work_y: 0,
                work_width: 1920,
                work_height: 1040,
                dpi_scale: 1.0,
                refresh_hz: 60,
                is_primary: true,
                adapter_luid: None,
            }],
            processes: vec![ProcessSummary {
                pid: 4242,
                process_name: "game.exe".into(),
                window_title: "Mock Game".into(),
                is_fullscreen: false,
                is_maximized: false,
            }],
            ui_spawn_count: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl SystemHooks for HeadlessSystemHooks {
    fn enumerate_monitors(&mut self, _id_mode: MonitorIdMode) -> Vec<MonitorInfo> {
        self.monitors.clone()
    }

    fn list_running_processes(&mut self) -> Vec<ProcessSummary> {
        self.processes.clone()
    }

    fn spawn_ui(&mut self) -> Result<(), String> {
        self.ui_spawn_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn apply_autostart(&mut self, _enabled: bool) -> Result<(), String> {
        Ok(())
    }

    fn sync_hotkeys(&mut self, _bindings: &[HotkeyBinding]) -> Vec<String> {
        Vec::new()
    }

    fn identify_monitors(&mut self, _monitors: &[MonitorInfo]) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipe_server::{PipeServerHandle, send_pipe_request};
    use rwe_core::BUNDLED_SHADERS;
    use rwe_win_desktop::MockDesktopHost;
    use std::thread;

    fn temp_app_paths() -> AppPaths {
        let dir = std::env::temp_dir().join(format!("rwe-daemon-test-{}", uuid::Uuid::new_v4()));
        AppPaths::from_base_dir(dir)
    }

    #[test]
    fn ipc_named_pipe_round_trip_apply_pause_stop_free_memory_and_telemetry() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let hooks = HeadlessSystemHooks::single_1080p();
        let ui_spawns = Arc::clone(&hooks.ui_spawn_count);

        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(Arc::clone(&stats))),
            Box::new(hooks),
        )
        .expect("engine should initialize");

        let pipe_name = format!(r"\\.\pipe\rwe-engine-test-{}", uuid::Uuid::new_v4());
        let (mut server, cmd_rx) =
            PipeServerHandle::start(&pipe_name, None).expect("pipe server should start");

        let client_pipe = pipe_name.clone();
        let wp_id = BUNDLED_SHADERS[0].id.to_string();
        let client_wp_id = wp_id.clone();

        let client_thread = thread::spawn(move || {
            // 1. Ping
            let ping = send_pipe_request(&client_pipe, 1, IpcRequest::Ping, 2_000).unwrap();
            assert!(matches!(ping.payload, IpcResponse::Pong { .. }));

            // 2. Apply bundled starter shader
            let applied = send_pipe_request(
                &client_pipe,
                2,
                IpcRequest::ApplyWallpaper {
                    target: MonitorTarget::Primary,
                    wallpaper_id: client_wp_id.clone(),
                    layout_mode: None,
                },
                2_000,
            )
            .unwrap();
            assert!(matches!(
                applied.payload,
                IpcResponse::Applied { ref applied_monitors, .. } if applied_monitors.len() == 1
            ));

            // 3. Global manual pause
            let paused = send_pipe_request(
                &client_pipe,
                3,
                IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::Pause,
                },
                2_000,
            )
            .unwrap();
            assert_eq!(
                paused.payload,
                IpcResponse::PlaybackState {
                    is_paused: true,
                    is_muted: false
                }
            );

            // 4. Resume + OpenUi + Telemetry
            let _ = send_pipe_request(
                &client_pipe,
                4,
                IpcRequest::SetGlobalPlayback {
                    command: PlaybackCommand::Resume,
                },
                2_000,
            )
            .unwrap();
            let _ = send_pipe_request(&client_pipe, 5, IpcRequest::OpenUi, 2_000).unwrap();
            let tel = send_pipe_request(&client_pipe, 6, IpcRequest::GetTelemetry, 2_000).unwrap();
            match tel.payload {
                IpcResponse::Telemetry(t) => {
                    assert!(t.private_ram_bytes > 0);
                    assert_eq!(t.monitors.len(), 1);
                    assert_eq!(t.monitors[0].wallpaper_id.as_deref(), Some(client_wp_id.as_str()));
                    assert_eq!(t.monitors[0].state, MonitorRuntimeState::Active);
                }
                other => panic!("unexpected telemetry response: {other:?}"),
            }

            // 5. Request shutdown
            let _ = send_pipe_request(&client_pipe, 7, IpcRequest::ShutdownDaemon, 2_000).unwrap();
        });

        while !engine.is_shutdown_requested() {
            if let Ok(cmd) = cmd_rx.recv_timeout(Duration::from_secs(3)) {
                let resp = engine.handle_envelope(cmd.envelope);
                let _ = cmd.reply_tx.send(resp);
            } else {
                panic!("timed out waiting for IPC command in engine test");
            }
        }
        client_thread.join().unwrap();
        server.shutdown();

        assert_eq!(ui_spawns.load(Ordering::SeqCst), 1);

        // Verify `StopFreeMemory` actually calls `backend.stop_and_free_memory()` and drops VRAM to 0!
        let mut decisions = HashMap::new();
        decisions.insert(
            "DISPLAY#MOCK-1".to_string(),
            PauseDecision {
                action: PauseAction::StopFreeMemory,
                reason: PauseReason::OtherAppFullscreen,
                triggering_process: Some("cs2.exe".into()),
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert_eq!(stats.stopped_freed_count.load(Ordering::SeqCst), 1);
        assert!(
            engine.host().surfaces().is_empty(),
            "StopFreeMemory must destroy the empty child HWND cleanly"
        );
        assert!(engine.has_any_assigned_monitor());
        assert!(!engine.has_any_active_monitor());
        let tel_after_stop = engine.build_telemetry(Instant::now());
        assert_eq!(tel_after_stop.vram_bytes, 0);
        assert_eq!(
            tel_after_stop.monitors[0].state,
            MonitorRuntimeState::StoppedFreeMemory
        );
        assert_eq!(
            tel_after_stop.monitors[0].pause_reason,
            PauseReason::OtherAppFullscreen
        );
        assert_eq!(
            tel_after_stop.monitors[0].triggering_process.as_deref(),
            Some("cs2.exe")
        );

        // Clearing occlusion seamlessly creates a fresh surface + fresh backend!
        decisions.clear();
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert_eq!(stats.created_count.load(Ordering::SeqCst), 2);
        assert_eq!(engine.host().surfaces().len(), 1);
        assert!(engine.has_any_active_monitor());
        let tel_resumed = engine.build_telemetry(Instant::now());
        assert_eq!(tel_resumed.monitors[0].state, MonitorRuntimeState::Active);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn playlist_scheduler_timer_fullscreen_pause_shuffle_and_time_of_day() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(Arc::clone(&stats))),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let pl_id = "pl-timer-1".to_string();
        let now_str = utc_now_rfc3339();
        let pl = Playlist {
            id: pl_id.clone(),
            name: "Starter Rotation".into(),
            trigger_mode: PlaylistTriggerMode::Timer,
            interval_seconds: 10,
            order_mode: PlaylistOrderMode::Sequential,
            transition_mode: rwe_core::TransitionMode::Fade,
            transition_ms: 500,
            pause_timer_on_fullscreen: true,
            update_windows_accent: false,
            entries: vec![
                PlaylistEntry {
                    playlist_id: pl_id.clone(),
                    sort_index: 0,
                    wallpaper_id: BUNDLED_SHADERS[0].id.into(),
                    schedule_time_hhmm: Some("08:00".into()),
                },
                PlaylistEntry {
                    playlist_id: pl_id.clone(),
                    sort_index: 1,
                    wallpaper_id: BUNDLED_SHADERS[1].id.into(),
                    schedule_time_hhmm: Some("18:00".into()),
                },
                PlaylistEntry {
                    playlist_id: pl_id.clone(),
                    sort_index: 2,
                    wallpaper_id: BUNDLED_SHADERS[2].id.into(),
                    schedule_time_hhmm: Some("23:00".into()),
                },
            ],
            created_at: now_str.clone(),
            updated_at: now_str,
        };
        engine.db_mut().upsert_playlist(&pl).unwrap();

        let t0 = Instant::now();
        let resp = engine.handle_playlist_control(
            "primary",
            PlaylistAction::Activate {
                playlist_id: pl_id.clone(),
            },
            t0,
        );
        assert!(matches!(resp, IpcResponse::PlaylistState(ref s) if s.current_index == 0));

        // While paused by fullscreen (with `pause_timer_on_fullscreen = true`), 15s passes -> should NOT switch!
        let mut fs_decisions = HashMap::new();
        fs_decisions.insert(
            "DISPLAY#MOCK-1".into(),
            PauseDecision {
                action: PauseAction::Pause,
                reason: PauseReason::OtherAppFullscreen,
                triggering_process: Some("eldenring.exe".into()),
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&fs_decisions, t0);
        let t1 = t0 + Duration::from_secs(15);
        engine.tick_playlists_with_local_minutes(t1, 12 * 60);
        assert_eq!(
            engine.monitors.get("DISPLAY#MOCK-1").unwrap().wallpaper_id.as_deref(),
            Some(BUNDLED_SHADERS[0].id)
        );

        // Resume from fullscreen, then advance 11s -> switches to entry #1!
        engine.apply_pause_decisions(&HashMap::new(), t1);
        let t2 = t1 + Duration::from_secs(11);
        engine.tick_playlists_with_local_minutes(t2, 12 * 60);
        assert_eq!(
            engine.monitors.get("DISPLAY#MOCK-1").unwrap().wallpaper_id.as_deref(),
            Some(BUNDLED_SHADERS[1].id)
        );

        // Verify midnight wrap for TimeOfDay slot resolution:
        // At 02:00 (120 mins), before 08:00, should pick 23:00 (index 2)!
        assert_eq!(resolve_time_of_day_slot(&pl.entries, 2 * 60), Some(2));
        assert_eq!(resolve_time_of_day_slot(&pl.entries, 8 * 60), Some(0));
        assert_eq!(resolve_time_of_day_slot(&pl.entries, 19 * 60), Some(1));

        // Verify Random order mode never stalls on same index when >= 2 entries.
        let mut rand_pl = pl.clone();
        rand_pl.order_mode = PlaylistOrderMode::Random;
        let mut rt = PlaylistRuntime::new(rand_pl, t2, 12345);
        for _ in 0..20 {
            let before = rt.current_index;
            let after = rt.choose_next_index().unwrap();
            assert_ne!(before, after, "random mode must advance to a different entry");
        }

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn idle_no_redraw_stops_spinning_and_returns_zero_fps() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(
                MockBackendFactory::new(Arc::clone(&stats))
                    .with_outcome(RenderOutcome::IdleNoRedraw),
            ),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[0].id.into(),
            layout_mode: None,
        });

        let t0 = Instant::now() + Duration::from_millis(50);
        let sleep1 = engine.tick_frame(t0);
        assert_eq!(stats.render_calls.load(Ordering::SeqCst), 1);
        assert!(sleep1 >= Duration::from_millis(100));

        // Subsequent ticks while `IdleNoRedraw` MUST NOT call `tick_and_present` (true 0 FPS!).
        let _ = engine.tick_frame(t0 + Duration::from_millis(100));
        let _ = engine.tick_frame(t0 + Duration::from_millis(200));
        assert_eq!(stats.render_calls.load(Ordering::SeqCst), 1);

        let tel = engine.build_telemetry(t0 + Duration::from_millis(200));
        assert_eq!(tel.monitors[0].fps, 0.0);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn skipped_outcome_keeps_animating_without_tripping_idle_no_redraw() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(
                MockBackendFactory::new(Arc::clone(&stats)).with_outcome(RenderOutcome::Skipped),
            ),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[0].id.into(),
            layout_mode: None,
        });

        let t0 = Instant::now() + Duration::from_millis(50);
        let sleep1 = engine.tick_frame(t0);
        assert_eq!(stats.render_calls.load(Ordering::SeqCst), 1);
        assert!(
            sleep1 < Duration::from_millis(100),
            "Skipped must schedule next frame tick rather than idle sleep; got {sleep1:?}"
        );
        assert!(
            engine.monitors.values().all(|s| !s.idle_no_redraw),
            "Skipped must never trip idle_no_redraw"
        );

        // Subsequent ticks MUST keep calling tick_and_present even when frames are skipped.
        let _ = engine.tick_frame(t0 + Duration::from_millis(50));
        let _ = engine.tick_frame(t0 + Duration::from_millis(100));
        assert_eq!(stats.render_calls.load(Ordering::SeqCst), 3);
        assert!(engine.monitors.values().all(|s| !s.idle_no_redraw));

        let tel = engine.build_telemetry(t0 + Duration::from_millis(100));
        assert_eq!(tel.monitors[0].fps, 0.0);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn display_profile_save_and_apply_by_name_restores_layout() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(Arc::clone(&stats))),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[0].id.into(),
            layout_mode: Some(LayoutMode::PerDisplay),
        });
        let saved = engine.handle_request(IpcRequest::SaveDisplayProfile {
            name: "Coding Desk".into(),
        });
        assert!(matches!(saved, IpcResponse::ProfileSaved { .. }));

        // Switch away to shader #2, then restore "Coding Desk" by name.
        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[2].id.into(),
            layout_mode: None,
        });
        let restored = engine.handle_request(IpcRequest::ApplyDisplayProfile {
            profile_id: "coding desk".into(),
        });
        assert!(matches!(
            restored,
            IpcResponse::Applied { ref applied_monitors, .. } if applied_monitors.len() == 1
        ));
        assert_eq!(
            engine.monitors.get("DISPLAY#MOCK-1").unwrap().wallpaper_id.as_deref(),
            Some(BUNDLED_SHADERS[0].id)
        );

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn span_uv_rects_handles_negative_virtual_coordinates() {
        let left = MonitorInfo {
            monitor_key: "LEFT".into(),
            layout_key: "l0".into(),
            friendly_name: "Left".into(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: -1920,
            work_y: 0,
            work_width: 1920,
            work_height: 1040,
            dpi_scale: 1.0,
            refresh_hz: 60,
            is_primary: false,
            adapter_luid: None,
        };
        let primary = MonitorInfo {
            monitor_key: "PRIMARY".into(),
            layout_key: "l1".into(),
            friendly_name: "Primary".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1040,
            dpi_scale: 1.0,
            refresh_hz: 144,
            is_primary: true,
            adapter_luid: None,
        };
        let uvs = compute_span_uv_rects(&[left, primary]);
        assert_eq!(uvs["LEFT"], [0.0, 0.0, 0.5, 1.0]);
        assert_eq!(uvs["PRIMARY"], [0.5, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn rwe_renderer_mock_backend_integrates_with_daemon_engine() {
        struct RweMockFactory {
            stop_flag: Arc<std::sync::atomic::AtomicBool>,
        }
        impl BackendFactory for RweMockFactory {
            fn create(
                &mut self,
                _params: BackendCreateParams<'_>,
            ) -> Result<Box<dyn MonitorBackend>, RendererError> {
                Ok(Box::new(
                    rwe_renderer::MockBackend::new("rwe-renderer Mock")
                        .with_vram_bytes(12 * 1024 * 1024)
                        .with_stop_flag(Arc::clone(&self.stop_flag)),
                ))
            }
        }

        let paths = temp_app_paths();
        let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(RweMockFactory {
                stop_flag: Arc::clone(&stop_flag),
            }),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[0].id.into(),
            layout_mode: None,
        });

        let tel_active = engine.build_telemetry(Instant::now());
        assert_eq!(tel_active.vram_bytes, 12 * 1024 * 1024);
        assert_eq!(tel_active.monitors[0].backend_label, "rwe-renderer Mock");

        let mut decisions = HashMap::new();
        decisions.insert(
            "DISPLAY#MOCK-1".into(),
            PauseDecision {
                action: PauseAction::StopFreeMemory,
                reason: PauseReason::SleepOrLock,
                triggering_process: None,
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert!(stop_flag.load(Ordering::SeqCst));
        assert_eq!(engine.build_telemetry(Instant::now()).vram_bytes, 0);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn update_taskbar_ipc_clamps_persists_marks_dirty_and_exposes_telemetry() {
        use rwe_core::{TaskbarArchitecture, TaskbarStyle, TaskbarWidgetAnchor};

        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(stats)),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.take_taskbar_dirty(); // clear initial boot dirty flag

        let tb = TaskbarSettings {
            enabled: true,
            desktop: rwe_core::TaskbarRuleAppearance {
                style: TaskbarStyle::Acrylic,
                color_rgba: [10, 14, 23, 0], // should clamp alpha to 1
                ..Default::default()
            },
            ..Default::default()
        };

        let widget = TaskbarWidgetSettings {
            enabled: true,
            anchor: TaskbarWidgetAnchor::Left,
            offset_x_px: -999, // should clamp to -600
            ..Default::default()
        };

        let resp = engine.handle_request(IpcRequest::UpdateTaskbar {
            taskbar: Some(tb),
            widget: Some(widget),
        });
        assert_eq!(resp, IpcResponse::Ok);
        assert!(engine.take_taskbar_dirty());
        assert_eq!(engine.taskbar_settings().desktop.color_rgba[3], 1);
        assert_eq!(engine.taskbar_widget_settings().offset_x_px, -600);

        engine.set_taskbar_status(TaskbarRuntimeStatus {
            architecture: TaskbarArchitecture::Xaml,
            active_style: TaskbarStyle::Acrylic,
            styled_taskbar_count: 1,
            tap_active: true,
            widget_visible: true,
            widget_hidden_reason: None,
            ..Default::default()
        });
        engine.set_system_metrics(SystemMetricsSnapshot {
            cpu_percent: 33.5,
            ram_percent: 61,
            ram_used_bytes: 8_000_000_000,
            ram_total_bytes: 16_000_000_000,
            net_down_bps: 128_000,
            net_up_bps: 32_000,
            battery_percent: Some(88),
            on_ac_power: true,
            ..Default::default()
        });

        let tel = engine.build_telemetry(Instant::now());
        assert_eq!(tel.taskbar_status.architecture, TaskbarArchitecture::Xaml);
        assert_eq!(tel.taskbar_status.active_style, TaskbarStyle::Acrylic);
        assert!(tel.taskbar_status.widget_visible);
        assert_eq!(tel.system_metrics.ram_percent, 61);
        assert_eq!(tel.system_metrics.net_down_bps, 128_000);

        // Verify persisted on disk
        let reloaded = load_config(&paths.settings_path()).unwrap();
        assert!(reloaded.settings.taskbar.enabled);
        assert_eq!(reloaded.settings.taskbar.desktop.color_rgba[3], 1);
        assert_eq!(reloaded.settings.taskbar_widget.offset_x_px, -600);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn pause_keeps_surface_alive_and_recovers_from_stopped_free_memory() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(Arc::clone(&stats))),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        let _ = engine.handle_request(IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Primary,
            wallpaper_id: BUNDLED_SHADERS[0].id.into(),
            layout_mode: None,
        });

        let mon_key = "DISPLAY#MOCK-1";
        let initial_surface = engine
            .monitors
            .get(mon_key)
            .unwrap()
            .surface
            .expect("surface must exist after apply");
        assert_eq!(stats.created_count.load(Ordering::SeqCst), 1);
        assert_eq!(stats.stopped_freed_count.load(Ordering::SeqCst), 0);
        assert_eq!(engine.host().surfaces().len(), 1);

        // 1. PauseAction::Pause must keep surface & backend alive (no destroy_surface) and freeze in place.
        let mut decisions = HashMap::new();
        decisions.insert(
            mon_key.to_string(),
            PauseDecision {
                action: PauseAction::Pause,
                reason: PauseReason::OtherAppFocused,
                triggering_process: Some("code.exe".into()),
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&decisions, Instant::now());

        assert_eq!(stats.created_count.load(Ordering::SeqCst), 1);
        assert_eq!(stats.stopped_freed_count.load(Ordering::SeqCst), 0);
        assert_eq!(engine.host().surfaces().len(), 1);
        let slot = engine.monitors.get(mon_key).unwrap();
        assert_eq!(slot.surface, Some(initial_surface));
        assert!(slot.backend.is_some());
        assert_eq!(slot.state, MonitorRuntimeState::Paused);
        assert_eq!(slot.pause_reason, PauseReason::OtherAppFocused);
        assert_eq!(slot.triggering_process.as_deref(), Some("code.exe"));
        assert!(slot.idle_no_redraw);

        // Resuming from Pause must resume in-place without rebuilding surface or backend.
        engine.apply_pause_decisions(&HashMap::new(), Instant::now());
        assert_eq!(stats.created_count.load(Ordering::SeqCst), 1);
        assert_eq!(stats.stopped_freed_count.load(Ordering::SeqCst), 0);
        assert_eq!(engine.host().surfaces().len(), 1);
        let slot = engine.monitors.get(mon_key).unwrap();
        assert_eq!(slot.surface, Some(initial_surface));
        assert!(slot.backend.is_some());
        assert_eq!(slot.state, MonitorRuntimeState::Active);
        assert!(!slot.idle_no_redraw);

        // 2. StopFreeMemory (e.g. Sleep/Lock) frees backend & destroys surface.
        decisions.insert(
            mon_key.to_string(),
            PauseDecision {
                action: PauseAction::StopFreeMemory,
                reason: PauseReason::SleepOrLock,
                triggering_process: None,
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert_eq!(stats.stopped_freed_count.load(Ordering::SeqCst), 1);
        assert!(engine.host().surfaces().is_empty());
        let slot = engine.monitors.get(mon_key).unwrap();
        assert!(slot.backend.is_none());
        assert!(slot.surface.is_none());
        assert_eq!(slot.state, MonitorRuntimeState::StoppedFreeMemory);

        // Transitioning StoppedFreeMemory -> Pause (e.g. unlock directly into a maximized app)
        // must rebuild the surface & backend and then pause in place rather than leaving backend == None.
        decisions.insert(
            mon_key.to_string(),
            PauseDecision {
                action: PauseAction::Pause,
                reason: PauseReason::OtherAppMaximized,
                triggering_process: Some("chrome.exe".into()),
                target_profile_id: None,
            },
        );
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert_eq!(stats.created_count.load(Ordering::SeqCst), 2);
        assert_eq!(engine.host().surfaces().len(), 1);
        let slot = engine.monitors.get(mon_key).unwrap();
        assert!(slot.backend.is_some());
        assert!(slot.surface.is_some());
        assert_eq!(slot.state, MonitorRuntimeState::Paused);
        assert_eq!(slot.pause_reason, PauseReason::OtherAppMaximized);
        assert_eq!(slot.triggering_process.as_deref(), Some("chrome.exe"));
        assert!(slot.idle_no_redraw);
        assert!(!slot.rule_muted);

        // Steady-state Pause tick must NOT rebuild again.
        engine.apply_pause_decisions(&decisions, Instant::now());
        assert_eq!(stats.created_count.load(Ordering::SeqCst), 2);
        assert_eq!(engine.host().surfaces().len(), 1);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }

    #[test]
    fn check_for_updates_ipc_and_language_settings_persist() {
        let paths = temp_app_paths();
        let stats = Arc::new(MockBackendStats::default());
        let mut engine = DaemonEngine::new(
            paths.clone(),
            MockDesktopHost::new(),
            Box::new(MockBackendFactory::new(Arc::clone(&stats))),
            Box::new(HeadlessSystemHooks::single_1080p()),
        )
        .unwrap();

        // Default update_repo_slug points to the official Sora Aura repository.
        assert_eq!(
            engine.config().settings.update_repo_slug,
            rwe_core::DEFAULT_UPDATE_REPO_SLUG
        );

        // Clearing update_repo_slug returns NotConfigured without any network request.
        let mut cleared = engine.config().settings.clone();
        cleared.update_repo_slug.clear();
        let _ = engine.handle_request(IpcRequest::UpdateSettings {
            settings: cleared,
            hotkeys: None,
        });
        match engine.handle_request(IpcRequest::CheckForUpdates { repo_slug: None }) {
            IpcResponse::UpdateInfo(res) => {
                assert_eq!(res.status, rwe_core::UpdateCheckStatus::NotConfigured);
                assert_eq!(res.current_version, rwe_core::APP_VERSION);
            }
            other => panic!("expected UpdateInfo, got {other:?}"),
        }

        // UpdateSettings persists ui_language and normalizes GitHub URL to owner/repo.
        let mut next_settings = engine.config().settings.clone();
        next_settings.ui_language = rwe_core::UiLanguage::English;
        next_settings.update_repo_slug = "https://github.com/sora-aura/sora-aura.git".to_string();
        let _ = engine.handle_request(IpcRequest::UpdateSettings {
            settings: next_settings,
            hotkeys: None,
        });

        let reloaded = load_config(&paths.settings_path()).unwrap();
        assert_eq!(reloaded.settings.ui_language, rwe_core::UiLanguage::English);
        assert_eq!(reloaded.settings.update_repo_slug, "sora-aura/sora-aura");

        // Fluent tray submenu actions apply live and persist cleanly.
        engine.handle_tray_action(TrayAction::SetTaskbarStyle(rwe_core::TaskbarStyle::Acrylic));
        assert!(engine.taskbar_settings().enabled);
        assert_eq!(engine.taskbar_settings().desktop.style, rwe_core::TaskbarStyle::Acrylic);

        engine.handle_tray_action(TrayAction::RestoreStockTaskbar);
        assert!(!engine.taskbar_settings().enabled);
        assert_eq!(engine.taskbar_settings().desktop.style, rwe_core::TaskbarStyle::Acrylic);

        engine.handle_tray_action(TrayAction::ToggleTaskbarEnabled);
        assert!(engine.taskbar_settings().enabled);
        assert_eq!(engine.taskbar_settings().desktop.style, rwe_core::TaskbarStyle::Acrylic);
        engine.handle_tray_action(TrayAction::RestoreStockTaskbar);

        engine.handle_tray_action(TrayAction::ApplyWidgetPreset("sora_classic"));
        assert!(engine.desktop_widgets_settings().instances.iter().any(|i| i.enabled));

        engine.handle_tray_action(TrayAction::TurnAllWidgetsOff);
        assert!(engine.desktop_widgets_settings().instances.iter().all(|i| !i.enabled));

        engine.handle_tray_action(TrayAction::SetFpsCap(60));
        assert_eq!(engine.config().performance.fps_cap, 60);

        engine.handle_tray_action(TrayAction::SetLanguage(rwe_core::UiLanguage::Vietnamese));
        assert_eq!(engine.config().settings.ui_language, rwe_core::UiLanguage::Vietnamese);

        engine.shutdown_and_cleanup();
        let _ = fs::remove_dir_all(paths.base_dir());
    }
}
