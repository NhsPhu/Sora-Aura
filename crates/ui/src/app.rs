//! Obsidian Studio 3-pane desktop shell (`eframe 0.38.0` `App::ui` + `App::logic`).
//! Zero FPS idle repaint, responsive breakpoints (`900px`–`1920px+`), tabular monospace
//! telemetry strip, collapsible `S02` monitor bar, docked/drawer `S03` inspector, and full
//! local SQLite + Named Pipe IPC synchronization.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{
    Align2, Area, CentralPanel, Color32, CornerRadius, Frame, Id, Key, Margin, Modifiers, Order,
    Panel, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rwe_core::ipc::{ImportMode, IpcRequest, MonitorTarget, PlaybackCommand};
use rwe_core::widget_pkg::{
    install_package, is_supported_archive_path, scan_installed_packages, uninstall_package,
};
use rwe_core::{
    APP_VERSION, ActivePlaylistState, AppPaths, AppRule, DaemonTelemetry, DisplayProfile,
    HotkeyBinding, LayoutMode, LibraryDb, LibraryQuery, MonitorAssignment, MonitorInfo,
    MonitorRuntimeState, PauseReason, PersistedConfig, PlaybackOverride, Playlist, ThumbCache,
    ThemeMode, UiLanguage, UpdateCheckResult, UpdateCheckStatus, Wallpaper, WallpaperKind,
    WallpaperProperty, WallpaperSortBy, load_config, normalize_repo_slug, save_config_atomic,
    scan_import_path, utc_now_rfc3339,
};

use crate::i18n::{
    UiText, format_apply_toast_i18n, pause_reason_label_i18n, sort_by_label_i18n, tr,
};
use crate::icons::{Icon, icon_for_kind, paint_icon};
use crate::ipc_client::{
    DaemonStatus, IpcClient, IpcEvent, LiveSliderThrottler, spawn_daemon_process,
};
use crate::logic::{
    InspectorPlacement, ResponsiveLayout, TOAST_DURATION_MS, filter_and_sort_wallpapers,
    format_count, format_mb, nav_index_for_digit_shortcut,
};
use crate::theme::{StudioTheme, ThemePalette, apply_theme, apply_win32_titlebar_theme, configure_fonts};
use crate::thumb_loader::ThumbnailManager;
use crate::views::import_modal::{ImportModalState, show_import_modal};
use crate::views::inspector::{InspectorUiState, show_inspector_panel};
use crate::views::library::show_library_view;
use crate::views::monitors::{MonitorsUiState, show_monitor_bar, show_monitors_view};
use crate::views::onboarding::{OnboardingState, show_onboarding_modal};
use crate::views::performance::{PerformanceUiState, show_performance_view};
use crate::views::playlists::{PlaylistsUiState, show_playlist_dock_bar, show_playlists_view};
use crate::views::settings::{SettingsUiState, show_settings_view};
use crate::views::taskbar::show_taskbar_view;
use crate::views::widgets::{
    WidgetPackageModalState, WidgetsUiState, show_widget_package_install_modal, show_widgets_view,
};
use crate::views::ViewAction;
use crate::widgets::{
    filter_chip, ghost_button, hairline_divider, icon_button, load_sora_aura_logo_texture,
    nav_rail_item, paint_sora_aura_logo, primary_button, secondary_button, status_pill,
    with_token_alpha,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavSection {
    Library,
    Monitors,
    Performance,
    Taskbar,
    Widgets,
    Playlists,
    Settings,
}

#[derive(Debug, Clone)]
struct ToastNotice {
    message: String,
    is_error: bool,
    expires_at: Instant,
}

pub struct StudioApp {
    studio: StudioTheme,
    palette: ThemePalette,
    applied_theme: ThemeMode,
    dwm_theme_synced_is_dark: Option<bool>,
    brand_logo: Option<TextureHandle>,

    paths: AppPaths,
    db: Option<LibraryDb>,
    config: PersistedConfig,
    ipc: IpcClient,
    thumbs: ThumbnailManager,
    throttler: LiveSliderThrottler,

    daemon_status: DaemonStatus,
    auto_start_daemon_attempted: bool,
    auto_reconnect_at: Option<Instant>,
    telemetry: DaemonTelemetry,
    monitors: Vec<MonitorInfo>,
    selected_monitor_key: String,

    wallpapers: Vec<Wallpaper>,
    all_tags: Vec<(String, usize)>,
    playlists: Vec<Playlist>,
    profiles: Vec<DisplayProfile>,
    app_rules: Vec<AppRule>,
    hotkeys: Vec<HotkeyBinding>,
    active_playlist: ActivePlaylistState,

    nav: NavSection,
    user_pinned_compact_rail: bool,
    query: LibraryQuery,
    search_text: String,
    focus_search_requested: bool,

    selected_wallpaper_id: Option<String>,
    inspector_open: bool,
    inspector_ui: InspectorUiState,
    inspector_override: PlaybackOverride,
    inspector_properties: Vec<WallpaperProperty>,

    monitors_ui: MonitorsUiState,
    performance_ui: PerformanceUiState,
    playlists_ui: PlaylistsUiState,
    settings_ui: SettingsUiState,
    widgets_ui: WidgetsUiState,
    widget_pkg_modal: WidgetPackageModalState,
    import_modal: ImportModalState,
    onboarding: OnboardingState,

    startup_update_check_sent: bool,
    last_update_check_was_auto: bool,
    update_banner_dismissed: bool,

    toast: Option<ToastNotice>,
}

impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>, studio: StudioTheme) -> Self {
        configure_fonts(&cc.egui_ctx);

        let paths = AppPaths::default_windows()
            .unwrap_or_else(|_| AppPaths::from_base_dir(std::env::temp_dir().join("SoraAura")));
        let _ = paths.ensure_dirs();

        let config = load_config(&paths.settings_path()).unwrap_or_default();
        let applied_theme = config.settings.ui_theme;
        let palette = apply_theme(&cc.egui_ctx, &studio, applied_theme);
        let brand_logo = load_sora_aura_logo_texture(&cc.egui_ctx);

        let mut db = match LibraryDb::open(paths.library_db_path()) {
            Ok(mut store) => {
                let _ = store.ensure_bundled_wallpapers(&paths.bundled_shaders_dir());
                Some(store)
            }
            Err(err) => {
                tracing::error!(?err, "failed to open local library.db; falling back to in-memory");
                LibraryDb::open_in_memory().ok()
            }
        };

        let wallpapers = db
            .as_ref()
            .and_then(|d| d.list_wallpapers(&LibraryQuery {
                include_unsupported: true,
                ..Default::default()
            }).ok())
            .unwrap_or_default();
        let all_tags = db
            .as_ref()
            .and_then(|d| d.list_all_tags().ok())
            .unwrap_or_default();
        let playlists = db
            .as_ref()
            .and_then(|d| d.list_playlists().ok())
            .unwrap_or_default();
        let profiles = db
            .as_ref()
            .and_then(|d| d.list_display_profiles().ok())
            .unwrap_or_default();
        let app_rules = db
            .as_ref()
            .and_then(|d| d.list_app_rules().ok())
            .unwrap_or_default();
        let hotkeys = db
            .as_ref()
            .and_then(|d| d.list_hotkeys().ok())
            .unwrap_or_default();

        let default_cap_mb = studio.tokens.gpu_budget.max_disk_cache_mb.max(32);
        let effective_mb = if config.settings.thumbnail_cache_max_mb == 0 {
            default_cap_mb
        } else {
            config.settings.thumbnail_cache_max_mb.max(32)
        };
        let thumb_budget = u64::from(effective_mb) * 1024 * 1024;
        let thumb_cache = ThumbCache::new(paths.thumbs_dir(), thumb_budget);
        let thumbs = ThumbnailManager::new(
            cc.egui_ctx.clone(),
            thumb_cache,
            cc.egui_ctx.pixels_per_point(),
            studio.tokens.gpu_budget,
        );

        let ipc = IpcClient::start(
            cc.egui_ctx.clone(),
            studio.tokens.motion.telemetry_poll_ms,
        );

        let monitors = detect_fallback_monitors();
        let selected_monitor_key = monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| monitors.first())
            .map(|m| m.monitor_key.clone())
            .unwrap_or_else(|| "primary".to_string());

        let selected_wallpaper_id = wallpapers.first().map(|w| w.id.clone());
        let (inspector_override, inspector_properties) =
            load_inspector_data(db.as_mut(), selected_wallpaper_id.as_deref());

        let onboarding = OnboardingState {
            open: !config.settings.onboarding_completed,
            autostart: config.settings.autostart_enabled,
            ..Default::default()
        };

        let widgets_ui = WidgetsUiState {
            installed_packages: scan_installed_packages(&paths.widgets_dir())
                .into_iter()
                .map(|p| p.summary())
                .collect(),
            ..Default::default()
        };

        Self {
            studio,
            palette,
            applied_theme,
            dwm_theme_synced_is_dark: None,
            brand_logo,
            paths,
            db,
            config,
            ipc,
            thumbs,
            throttler: LiveSliderThrottler::new(),
            daemon_status: DaemonStatus::Connecting,
            auto_start_daemon_attempted: false,
            auto_reconnect_at: None,
            telemetry: DaemonTelemetry::default(),
            monitors,
            selected_monitor_key,
            wallpapers,
            all_tags,
            playlists,
            profiles,
            app_rules,
            hotkeys,
            active_playlist: ActivePlaylistState::default(),
            nav: NavSection::Library,
            user_pinned_compact_rail: false,
            query: LibraryQuery::default(),
            search_text: String::new(),
            focus_search_requested: false,
            selected_wallpaper_id,
            inspector_open: true,
            inspector_ui: InspectorUiState::default(),
            inspector_override,
            inspector_properties,
            monitors_ui: MonitorsUiState::default(),
            performance_ui: PerformanceUiState::default(),
            playlists_ui: PlaylistsUiState::default(),
            settings_ui: SettingsUiState::default(),
            widgets_ui,
            widget_pkg_modal: WidgetPackageModalState::default(),
            import_modal: ImportModalState::default(),
            onboarding,
            startup_update_check_sent: false,
            last_update_check_was_auto: false,
            update_banner_dismissed: false,
            toast: None,
        }
    }

    fn reload_library_from_db(&mut self) {
        let Some(ref db) = self.db else {
            return;
        };
        if let Ok(list) = db.list_wallpapers(&LibraryQuery {
            include_unsupported: true,
            ..Default::default()
        }) {
            self.wallpapers = list;
        }
        if let Ok(tags) = db.list_all_tags() {
            self.all_tags = tags;
        }
        if let Ok(pls) = db.list_playlists() {
            self.playlists = pls;
        }
        if let Ok(profs) = db.list_display_profiles() {
            self.profiles = profs;
        }
        if let Ok(rules) = db.list_app_rules() {
            self.app_rules = rules;
        }
        if let Ok(hks) = db.list_hotkeys() {
            self.hotkeys = hks;
        }
        if let Some(ref sel) = self.selected_wallpaper_id
            && !self.wallpapers.iter().any(|w| &w.id == sel) {
                self.selected_wallpaper_id = self.wallpapers.first().map(|w| w.id.clone());
            }
        let (ov, props) = load_inspector_data(self.db.as_mut(), self.selected_wallpaper_id.as_deref());
        self.inspector_override = ov;
        self.inspector_properties = props;
    }

    fn push_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastNotice {
            message: message.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_millis(TOAST_DURATION_MS),
        });
    }

    fn refresh_offline_widget_packages(&mut self) {
        self.widgets_ui.installed_packages = scan_installed_packages(&self.paths.widgets_dir())
            .into_iter()
            .map(|p| p.summary())
            .collect();
    }

    fn process_widget_package_actions(&mut self) {
        let lang = self.config.settings.ui_language;
        let t = UiText::for_lang(lang);

        if let Some(path) = self.widgets_ui.pending_inspect_package.take() {
            self.widget_pkg_modal.inspect_path(path);
        }

        if self.widgets_ui.pending_reload_packages {
            self.widgets_ui.pending_reload_packages = false;
            if self.daemon_status.is_online() {
                self.ipc.reload_widget_packages();
                self.ipc.list_widget_packages();
            } else {
                self.refresh_offline_widget_packages();
            }
            self.push_toast(t.dw_pkg_toast_reloaded, false);
        }

        if let Some(package_id) = self.widgets_ui.pending_uninstall_package.take() {
            if self.daemon_status.is_online() {
                self.ipc.uninstall_widget_package(package_id.clone());
                self.ipc.list_widget_packages();
                self.push_toast(
                    format!("{}: {package_id}", t.dw_pkg_toast_uninstalled),
                    false,
                );
            } else {
                match uninstall_package(&self.paths.widgets_dir(), &package_id) {
                    Ok(()) => {
                        self.refresh_offline_widget_packages();
                        self.push_toast(
                            format!("{}: {package_id}", t.dw_pkg_toast_uninstalled),
                            false,
                        );
                    }
                    Err(err) => {
                        self.push_toast(format!("{err}"), true);
                    }
                }
            }
        }

        if self.widget_pkg_modal.confirm_install {
            self.widget_pkg_modal.confirm_install = false;
            let force = self.widget_pkg_modal.force_overwrite;
            if let Some(path) = self.widget_pkg_modal.source_path.clone() {
                self.widget_pkg_modal.close();
                if self.daemon_status.is_online() {
                    let abs_path = std::fs::canonicalize(&path).unwrap_or(path);
                    self.ipc.install_widget_package(abs_path, force);
                } else {
                    match install_package(&path, &self.paths.widgets_dir(), force) {
                        Ok(res) => {
                            self.refresh_offline_widget_packages();
                            let pkg_name = match lang {
                                UiLanguage::Vietnamese => &res.package.name_vi,
                                UiLanguage::English => &res.package.name_en,
                            };
                            self.push_toast(
                                format!(
                                    "{}: {} ({})",
                                    t.dw_pkg_toast_installed, pkg_name, res.package.id
                                ),
                                false,
                            );
                        }
                        Err(err) => {
                            self.push_toast(format!("{err}"), true);
                        }
                    }
                }
            } else {
                self.widget_pkg_modal.close();
            }
        }
    }

    fn monitor_target_label(&self, target: &MonitorTarget) -> String {
        match target {
            MonitorTarget::Monitor(k) => self
                .monitors
                .iter()
                .enumerate()
                .find(|(_, m)| &m.monitor_key == k)
                .map(|(idx, _)| format!("Monitor #{}", idx + 1))
                .unwrap_or_else(|| "Monitor #1".to_string()),
            MonitorTarget::Primary => self
                .monitors
                .iter()
                .enumerate()
                .find(|(_, m)| m.is_primary)
                .map(|(idx, _)| format!("Monitor #{}", idx + 1))
                .unwrap_or_else(|| "Monitor #1".to_string()),
            MonitorTarget::All => "All Displays".to_string(),
            MonitorTarget::Monitors(keys) => format_count(keys.len(), "display", "displays"),
        }
    }

    fn sync_dwm_titlebar(&mut self, frame: &eframe::Frame) {
        if self.dwm_theme_synced_is_dark == Some(self.palette.is_dark) {
            return;
        }
        if let Ok(handle) = frame.window_handle()
            && let RawWindowHandle::Win32(win32) = handle.as_raw() {
                apply_win32_titlebar_theme(win32.hwnd.get(), &self.palette);
                self.dwm_theme_synced_is_dark = Some(self.palette.is_dark);
            }
    }

    fn handle_ipc_events(&mut self, ctx: &egui::Context) {
        for event in self.ipc.drain_events() {
            match event {
                IpcEvent::StatusChanged(status) => {
                    let was_online = self.daemon_status.is_online();
                    let now_online = status.is_online();
                    if matches!(status, DaemonStatus::Offline { .. })
                        && !self.auto_start_daemon_attempted
                    {
                        self.auto_start_daemon_attempted = true;
                        #[cfg(not(test))]
                        {
                            match spawn_daemon_process() {
                                Ok(pid) => {
                                    tracing::info!(
                                        daemon_pid = pid,
                                        "auto-launched sibling SoraAuraDaemon.exe on UI startup"
                                    );
                                    self.daemon_status = DaemonStatus::Connecting;
                                    self.auto_reconnect_at =
                                        Some(Instant::now() + Duration::from_millis(450));
                                    continue;
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        error = %err,
                                        "auto-launch of sibling SoraAuraDaemon.exe failed; staying in offline browse mode"
                                    );
                                }
                            }
                        }
                    }
                    self.daemon_status = status;
                    if now_online {
                        self.auto_reconnect_at = None;
                    }
                    if !was_online && now_online {
                        let t = UiText::for_lang(self.config.settings.ui_language);
                        self.push_toast(t.toast_connected, false);
                        self.reload_library_from_db();
                    }
                }
                IpcEvent::Telemetry(tel) => {
                    self.telemetry = tel;
                }
                IpcEvent::State {
                    monitors,
                    layout_mode,
                    assignments,
                    settings,
                    rules,
                } => {
                    if !monitors.is_empty() {
                        self.monitors = monitors;
                        if !self
                            .monitors
                            .iter()
                            .any(|m| m.monitor_key == self.selected_monitor_key)
                        {
                            self.selected_monitor_key = self
                                .monitors
                                .iter()
                                .find(|m| m.is_primary)
                                .or_else(|| self.monitors.first())
                                .map(|m| m.monitor_key.clone())
                                .unwrap_or_default();
                        }
                    }
                    self.config.layout_mode = layout_mode;
                    self.config.assignments = assignments;
                    self.config.performance = rules;
                    if settings.ui_theme != self.applied_theme {
                        self.applied_theme = settings.ui_theme;
                        self.palette = apply_theme(ctx, &self.studio, self.applied_theme);
                        self.dwm_theme_synced_is_dark = None;
                    }
                    self.config.settings = settings;
                    if !self.startup_update_check_sent && self.daemon_status.is_online() {
                        self.startup_update_check_sent = true;
                        if self.config.settings.auto_check_updates {
                            let slug_raw = self.config.settings.update_repo_slug.trim().to_string();
                            let normalized =
                                normalize_repo_slug(&slug_raw).unwrap_or(slug_raw);
                            if !normalized.is_empty() {
                                self.last_update_check_was_auto = true;
                                self.settings_ui.update_checking = true;
                                self.ipc.send(IpcRequest::CheckForUpdates {
                                    repo_slug: Some(normalized),
                                });
                            }
                        }
                    }
                }
                IpcEvent::Applied {
                    applied_monitors,
                    warnings,
                } => {
                    tracing::debug!(
                        count = applied_monitors.len(),
                        "daemon confirmed wallpaper apply"
                    );
                    if !warnings.is_empty() {
                        self.push_toast(warnings.join("; "), true);
                    }
                    self.ipc.send(IpcRequest::GetState);
                }
                IpcEvent::PlaybackState {
                    is_paused,
                    is_muted,
                } => {
                    self.telemetry.global_paused = is_paused;
                    self.telemetry.global_muted = is_muted;
                    self.config.settings.global_muted = is_muted;
                }
                IpcEvent::ProfileSaved { profile_id } => {
                    tracing::info!(%profile_id, "daemon saved display profile");
                    self.reload_library_from_db();
                    let lang = self.config.settings.ui_language;
                    self.push_toast(tr(lang, "Đã lưu hồ sơ hiển thị", "Display profile saved"), false);
                }
                IpcEvent::ImportResult {
                    imported,
                    skipped,
                    errors,
                } => {
                    self.reload_library_from_db();
                    if let Some(first) = imported.first() {
                        self.selected_wallpaper_id = Some(first.id.clone());
                        let (ov, props) = load_inspector_data(
                            self.db.as_mut(),
                            self.selected_wallpaper_id.as_deref(),
                        );
                        self.inspector_override = ov;
                        self.inspector_properties = props;
                    }
                    let msg = match self.config.settings.ui_language {
                        UiLanguage::Vietnamese => format!(
                            "Đã nhập {} hình nền ({} bỏ qua, {} lỗi)",
                            imported.len(),
                            skipped.len(),
                            errors.len()
                        ),
                        UiLanguage::English => format!(
                            "Imported {} ({} skipped, {})",
                            format_count(imported.len(), "wallpaper", "wallpapers"),
                            skipped.len(),
                            format_count(errors.len(), "error", "errors")
                        ),
                    };
                    self.push_toast(msg, !errors.is_empty());
                }
                IpcEvent::PlaylistState(state) => {
                    self.active_playlist = state;
                }
                IpcEvent::RunningProcesses(procs) => {
                    self.performance_ui.running_processes = procs;
                }
                IpcEvent::SettingsUpdated { hotkey_conflicts } => {
                    self.settings_ui.hotkey_conflicts = hotkey_conflicts;
                    if !self.settings_ui.hotkey_conflicts.is_empty() {
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(
                                lang,
                                "Phát hiện xung đột phím tắt — xem trong Cài đặt",
                                "Hotkey conflict detected — see Settings",
                            ),
                            true,
                        );
                    }
                }
                IpcEvent::Reloaded {
                    strategy_used,
                    monitors_attached,
                } => {
                    let msg = match self.config.settings.ui_language {
                        UiLanguage::Vietnamese => format!(
                            "Đã gắn lại màn hình nền ({strategy_used}, {monitors_attached} màn hình)"
                        ),
                        UiLanguage::English => format!(
                            "Desktop reattached ({strategy_used}, {})",
                            format_count(monitors_attached, "display", "displays")
                        ),
                    };
                    self.push_toast(msg, false);
                }
                IpcEvent::WeatherCities(results) => {
                    self.widgets_ui.weather_searching = false;
                    if results.is_empty() {
                        let lang = self.config.settings.ui_language;
                        self.widgets_ui.weather_search_error = Some(
                            tr(
                                lang,
                                "Không tìm thấy thành phố phù hợp.",
                                "No matching cities found.",
                            )
                            .to_string(),
                        );
                    } else {
                        self.widgets_ui.weather_search_error = None;
                    }
                    self.widgets_ui.weather_search_results = results;
                }
                IpcEvent::UpdateInfo(info) => {
                    self.settings_ui.update_checking = false;
                    let was_auto = std::mem::take(&mut self.last_update_check_was_auto);
                    let t = UiText::for_lang(self.config.settings.ui_language);
                    match info.status {
                        UpdateCheckStatus::UpdateAvailable => {
                            let latest = info.latest_version.as_deref().unwrap_or("");
                            self.update_banner_dismissed = false;
                            self.push_toast(
                                format!("{}: v{latest}", t.set_update_available),
                                false,
                            );
                            self.settings_ui.update_result = Some(info);
                        }
                        UpdateCheckStatus::UpToDate => {
                            if !was_auto {
                                self.push_toast(t.set_up_to_date, false);
                            }
                            self.settings_ui.update_result = Some(info);
                        }
                        UpdateCheckStatus::NotConfigured => {
                            if !was_auto {
                                self.push_toast(t.set_update_not_configured, false);
                                self.settings_ui.update_result = Some(info);
                            }
                        }
                        UpdateCheckStatus::Error => {
                            if !was_auto {
                                self.push_toast(
                                    format!("{}: {}", t.set_update_error, info.message),
                                    true,
                                );
                                self.settings_ui.update_result = Some(info);
                            }
                        }
                    }
                }
                IpcEvent::WidgetPackages(packages) => {
                    self.widgets_ui.installed_packages = packages;
                }
                IpcEvent::WidgetPackageInstalled(res) => {
                    let t = UiText::for_lang(self.config.settings.ui_language);
                    let pkg_name = match self.config.settings.ui_language {
                        UiLanguage::Vietnamese => &res.package.name_vi,
                        UiLanguage::English => &res.package.name_en,
                    };
                    self.push_toast(
                        format!("{}: {} ({})", t.dw_pkg_toast_installed, pkg_name, res.package.id),
                        false,
                    );
                    self.ipc.list_widget_packages();
                }
                IpcEvent::DaemonError { code, message } => {
                    self.widgets_ui.weather_searching = false;
                    self.settings_ui.update_checking = false;
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        match lang {
                            UiLanguage::Vietnamese => format!("Lỗi Daemon [{code}]: {message}"),
                            UiLanguage::English => format!("Daemon error [{code}]: {message}"),
                        },
                        true,
                    );
                }
                IpcEvent::CommandAck => {}
            }
        }
    }

    fn flush_debounced_sliders(&mut self) {
        let (ov_commit, prop_commits, taskbar_commit) =
            self.throttler.flush_debounced(Instant::now());
        if let Some((_, ov, req)) = ov_commit {
            if let Some(ref db) = self.db {
                let _ = db.upsert_playback_override(&ov);
            }
            if self.daemon_status.is_online() {
                self.ipc.send(req);
            }
        }
        for (wp_id, prop_key, val, req) in prop_commits {
            if let Some(ref db) = self.db {
                let _ = db.update_property_value(&wp_id, &prop_key, &val);
            }
            if self.daemon_status.is_online() {
                self.ipc.send(req);
            }
        }
        if let Some((tb_opt, w_opt, req)) = taskbar_commit {
            if let Some(tb) = tb_opt {
                self.config.settings.taskbar = tb.clamped();
            }
            if let Some(w) = w_opt {
                self.config.settings.taskbar_widget = w.clamped();
            }
            let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
            if self.daemon_status.is_online() {
                self.ipc.send(req);
            }
        }
        if let Some((dw_cfg, req)) = self
            .throttler
            .flush_debounced_desktop_widgets(Instant::now())
        {
            self.config.settings.desktop_widgets = dw_cfg.clamped();
            let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
            if self.daemon_status.is_online() {
                self.ipc.send(req);
            }
        }
    }

    fn execute_actions(&mut self, ctx: &egui::Context, actions: Vec<ViewAction>) {
        let now = Instant::now();
        for action in actions {
            match action {
                ViewAction::SelectMonitor(key) => {
                    self.selected_monitor_key = key;
                }
                ViewAction::SetLayoutMode(mode) => {
                    self.config.layout_mode = mode;
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if let Some(wp_id) = self.selected_wallpaper_id.clone()
                        && self.daemon_status.is_online() {
                            let target = match mode {
                                LayoutMode::PerDisplay => {
                                    MonitorTarget::Monitor(self.selected_monitor_key.clone())
                                }
                                LayoutMode::Span | LayoutMode::Clone => MonitorTarget::All,
                            };
                            self.ipc.send(IpcRequest::ApplyWallpaper {
                                target,
                                wallpaper_id: wp_id,
                                layout_mode: Some(mode),
                            });
                        }
                }
                ViewAction::IdentifyMonitors => {
                    let lang = self.config.settings.ui_language;
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::IdentifyMonitors);
                        self.push_toast(
                            tr(
                                lang,
                                "Đang hiển thị số nhận diện màn hình",
                                "Showing monitor identification badges",
                            ),
                            false,
                        );
                    } else {
                        self.push_toast(
                            tr(
                                lang,
                                "Hãy khởi động Daemon để hiện số nhận diện màn hình",
                                "Start daemon to display on-screen monitor badges",
                            ),
                            true,
                        );
                    }
                }
                ViewAction::SaveDisplayProfile(name) => {
                    let lang = self.config.settings.ui_language;
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::SaveDisplayProfile { name });
                    } else if let Some(ref db) = self.db {
                        let ts = utc_now_rfc3339();
                        let profile = DisplayProfile {
                            id: uuid::Uuid::new_v4().to_string(),
                            name,
                            layout_mode: self.config.layout_mode,
                            assignments: self.config.assignments.clone(),
                            created_at: ts.clone(),
                            updated_at: ts,
                        };
                        match db.upsert_display_profile(&profile) {
                            Ok(()) => {
                                self.reload_library_from_db();
                                self.push_toast(
                                    tr(
                                        lang,
                                        "Đã lưu hồ sơ hiển thị cục bộ",
                                        "Display profile saved locally",
                                    ),
                                    false,
                                );
                            }
                            Err(e) => self.push_toast(
                                match lang {
                                    UiLanguage::Vietnamese => format!("Lưu hồ sơ thất bại: {e}"),
                                    UiLanguage::English => format!("Save profile failed: {e}"),
                                },
                                true,
                            ),
                        }
                    }
                }
                ViewAction::ApplyDisplayProfile(profile_id) => {
                    let lang = self.config.settings.ui_language;
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ApplyDisplayProfile { profile_id });
                    } else if let Some(prof) = self.profiles.iter().find(|p| p.id == profile_id).cloned() {
                        self.config.layout_mode = prof.layout_mode;
                        self.config.assignments = prof.assignments;
                        let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                        self.push_toast(
                            match lang {
                                UiLanguage::Vietnamese => format!(
                                    "Đã áp dụng hồ sơ '{}' cục bộ (Daemon đang tắt)",
                                    prof.name
                                ),
                                UiLanguage::English => format!(
                                    "Applied profile '{}' locally (daemon offline)",
                                    prof.name
                                ),
                            },
                            false,
                        );
                    }
                }
                ViewAction::DeleteDisplayProfile(profile_id) => {
                    if let Some(ref db) = self.db {
                        let _ = db.delete_display_profile(&profile_id);
                        self.reload_library_from_db();
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(lang, "Đã xóa hồ sơ hiển thị", "Display profile deleted"),
                            false,
                        );
                    }
                }
                ViewAction::SelectWallpaper(id) => {
                    self.selected_wallpaper_id = Some(id.clone());
                    self.inspector_open = true;
                    let (ov, props) = load_inspector_data(self.db.as_mut(), Some(&id));
                    self.inspector_override = ov;
                    self.inspector_properties = props;
                }
                ViewAction::CloseInspector => {
                    self.inspector_open = false;
                }
                ViewAction::ApplyWallpaper {
                    target,
                    wallpaper_id,
                    layout_mode,
                } => {
                    if let Some(ref db) = self.db {
                        let _ = db.mark_last_used(&wallpaper_id, &utc_now_rfc3339());
                    }
                    self.config.settings.record_recent_wallpaper(&wallpaper_id);
                    if let Some(lm) = layout_mode {
                        self.config.layout_mode = lm;
                    }
                    match &target {
                        MonitorTarget::Monitor(k) => {
                            let entry = self
                                .config
                                .assignments
                                .entry(k.clone())
                                .or_insert_with(|| MonitorAssignment {
                                    monitor_key: k.clone(),
                                    ..Default::default()
                                });
                            entry.wallpaper_id = Some(wallpaper_id.clone());
                        }
                        MonitorTarget::All | MonitorTarget::Primary => {
                            for m in &self.monitors {
                                if matches!(target, MonitorTarget::Primary) && !m.is_primary {
                                    continue;
                                }
                                let entry = self
                                    .config
                                    .assignments
                                    .entry(m.monitor_key.clone())
                                    .or_insert_with(|| MonitorAssignment {
                                        monitor_key: m.monitor_key.clone(),
                                        ..Default::default()
                                    });
                                entry.wallpaper_id = Some(wallpaper_id.clone());
                            }
                        }
                        MonitorTarget::Monitors(keys) => {
                            for k in keys {
                                let entry = self
                                    .config
                                    .assignments
                                    .entry(k.clone())
                                    .or_insert_with(|| MonitorAssignment {
                                        monitor_key: k.clone(),
                                        ..Default::default()
                                    });
                                entry.wallpaper_id = Some(wallpaper_id.clone());
                            }
                        }
                    }
                    let wp_title = self
                        .wallpapers
                        .iter()
                        .find(|w| w.id == wallpaper_id)
                        .map(|w| w.title.clone())
                        .unwrap_or_else(|| "Wallpaper".to_string());
                    let target_lbl = self.monitor_target_label(&target);
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    let lang = self.config.settings.ui_language;
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ApplyWallpaper {
                            target,
                            wallpaper_id,
                            layout_mode,
                        });
                        self.push_toast(
                            format_apply_toast_i18n(&wp_title, &target_lbl, lang),
                            false,
                        );
                    } else {
                        self.push_toast(
                            match lang {
                                UiLanguage::Vietnamese => format!(
                                    "Đã lưu {wp_title} cho {target_lbl} — bấm 'Khởi động Daemon' để hiển thị"
                                ),
                                UiLanguage::English => format!(
                                    "Saved {wp_title} for {target_lbl} — click 'Start Daemon' to render"
                                ),
                            },
                            false,
                        );
                    }
                }
                ViewAction::ClearMonitor(target) => {
                    match &target {
                        MonitorTarget::Monitor(k) => {
                            if let Some(a) = self.config.assignments.get_mut(k) {
                                a.wallpaper_id = None;
                                a.playlist_id = None;
                            }
                        }
                        MonitorTarget::All => {
                            for a in self.config.assignments.values_mut() {
                                a.wallpaper_id = None;
                                a.playlist_id = None;
                            }
                        }
                        MonitorTarget::Primary => {
                            if let Some(m) = self.monitors.iter().find(|m| m.is_primary)
                                && let Some(a) = self.config.assignments.get_mut(&m.monitor_key) {
                                    a.wallpaper_id = None;
                                }
                        }
                        MonitorTarget::Monitors(keys) => {
                            for k in keys {
                                if let Some(a) = self.config.assignments.get_mut(k) {
                                    a.wallpaper_id = None;
                                }
                            }
                        }
                    }
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ClearMonitor { target });
                    }
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(lang, "Đã xóa hình nền khỏi màn hình", "Cleared monitor wallpaper"),
                        false,
                    );
                }
                ViewAction::ToggleFavorite(id) => {
                    let lang = self.config.settings.ui_language;
                    let mut toast_msg = None;
                    if let Some(wp) = self.wallpapers.iter_mut().find(|w| w.id == id) {
                        wp.is_favorite = !wp.is_favorite;
                        if let Some(ref db) = self.db {
                            let _ = db.set_favorite(&id, wp.is_favorite);
                        }
                        toast_msg = Some(match (lang, wp.is_favorite) {
                            (UiLanguage::Vietnamese, true) => {
                                format!("Đã thêm {} vào Yêu thích", wp.title)
                            }
                            (UiLanguage::Vietnamese, false) => {
                                format!("Đã bỏ {} khỏi Yêu thích", wp.title)
                            }
                            (UiLanguage::English, true) => {
                                format!("Added {} to Favorites", wp.title)
                            }
                            (UiLanguage::English, false) => {
                                format!("Removed {} from Favorites", wp.title)
                            }
                        });
                    }
                    if let Some(msg) = toast_msg {
                        self.push_toast(msg, false);
                    }
                }
                ViewAction::DeleteWallpaper(id) => {
                    if let Some(ref db) = self.db {
                        let _ = db.delete_wallpaper(&id);
                    }
                    self.thumbs.invalidate(&id);
                    self.reload_library_from_db();
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(
                            lang,
                            "Đã xóa hình nền khỏi thư viện",
                            "Removed wallpaper from library",
                        ),
                        false,
                    );
                }
                ViewAction::RelocateWallpaper {
                    wallpaper_id,
                    new_path,
                } => {
                    if let Some(ref mut db) = self.db
                        && let Ok(Some(mut wp)) = db.get_wallpaper(&wallpaper_id) {
                            let p_str = new_path.to_string_lossy().into_owned();
                            wp.entry_file = p_str.clone();
                            wp.source_path = p_str;
                            wp.is_missing = false;
                            wp.updated_at = utc_now_rfc3339();
                            let _ = db.upsert_wallpaper(&wp);
                            self.thumbs.invalidate(&wallpaper_id);
                            self.reload_library_from_db();
                            let lang = self.config.settings.ui_language;
                            self.push_toast(
                                tr(lang, "Đã cập nhật đường dẫn tệp hình nền", "Wallpaper file relocated"),
                                false,
                            );
                        }
                }
                ViewAction::ResetLibraryFilters => {
                    self.search_text.clear();
                    self.query = LibraryQuery::default();
                    let msg =
                        UiText::for_lang(self.config.settings.ui_language).toast_filters_cleared;
                    self.push_toast(msg, false);
                }
                ViewAction::LoadBundledShaders => {
                    let lang = self.config.settings.ui_language;
                    if let Some(ref mut db) = self.db {
                        match db.ensure_bundled_wallpapers(&self.paths.bundled_shaders_dir()) {
                            Ok(seeded) => {
                                self.reload_library_from_db();
                                self.push_toast(
                                    match lang {
                                        UiLanguage::Vietnamese => format!(
                                            "Đã nạp {} WGSL shader có sẵn",
                                            seeded.len()
                                        ),
                                        UiLanguage::English => format!(
                                            "Loaded {}",
                                            format_count(
                                                seeded.len(),
                                                "built-in WGSL shader",
                                                "built-in WGSL shaders"
                                            )
                                        ),
                                    },
                                    false,
                                );
                            }
                            Err(e) => self.push_toast(
                                match lang {
                                    UiLanguage::Vietnamese => format!("Nạp shader thất bại: {e}"),
                                    UiLanguage::English => format!("Failed to load shaders: {e}"),
                                },
                                true,
                            ),
                        }
                    }
                }
                ViewAction::OpenImportModal => {
                    self.import_modal.open = true;
                }
                ViewAction::UpdatePlaybackOverride {
                    wallpaper_id,
                    override_cfg,
                    release_commit,
                } => {
                    if let Some(live_req) =
                        self.throttler
                            .on_override_changed(&wallpaper_id, override_cfg, now)
                        && self.daemon_status.is_online() {
                            self.ipc.send(live_req);
                        }
                    if release_commit
                        && let Some((_, ov, commit_req)) = self.throttler.commit_override_now() {
                            if let Some(ref db) = self.db {
                                let _ = db.upsert_playback_override(&ov);
                            }
                            if self.daemon_status.is_online() {
                                self.ipc.send(commit_req);
                            }
                        }
                }
                ViewAction::UpdateWallpaperProperty {
                    wallpaper_id,
                    prop_key,
                    value,
                    release_commit,
                } => {
                    if let Some(live_req) =
                        self.throttler
                            .on_property_changed(&wallpaper_id, &prop_key, value, now)
                        && self.daemon_status.is_online() {
                            self.ipc.send(live_req);
                        }
                    if release_commit
                        && let Some((wp_id, pk, val, commit_req)) =
                            self.throttler.commit_property_now(&wallpaper_id, &prop_key)
                        {
                            if let Some(ref db) = self.db {
                                let _ = db.update_property_value(&wp_id, &pk, &val);
                            }
                            if self.daemon_status.is_online() {
                                self.ipc.send(commit_req);
                            }
                        }
                }
                ViewAction::ResetWallpaperDefaults(wallpaper_id) => {
                    let default_ov = PlaybackOverride::default_for(&wallpaper_id);
                    if let Some(ref db) = self.db {
                        let _ = db.upsert_playback_override(&default_ov);
                        let _ = db.reset_wallpaper_properties(&wallpaper_id);
                    }
                    self.inspector_override = default_ov.clone();
                    if let Some(ref db) = self.db
                        && let Ok(props) = db.get_wallpaper_properties(&wallpaper_id) {
                            self.inspector_properties = props;
                        }
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::UpdatePlaybackOverride {
                            wallpaper_id: wallpaper_id.clone(),
                            override_cfg: default_ov,
                            persist: true,
                        });
                        for prop in &self.inspector_properties {
                            self.ipc.send(IpcRequest::UpdateWallpaperProperty {
                                wallpaper_id: wallpaper_id.clone(),
                                prop_key: prop.prop_key.clone(),
                                value: prop.current_value.clone(),
                                persist: true,
                            });
                        }
                    }
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(
                            lang,
                            "Đã khôi phục thông số hình nền về mặc định",
                            "Reset wallpaper overrides & properties to defaults",
                        ),
                        false,
                    );
                }
                ViewAction::UpdatePerformanceRules(rules) => {
                    self.config.performance = rules.clone();
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::UpdatePerformanceRules { rules });
                    }
                }
                ViewAction::UpsertAppRule(rule) => {
                    if let Some(ref db) = self.db
                        && let Err(e) = db.upsert_app_rule(&rule) {
                            let lang = self.config.settings.ui_language;
                            self.push_toast(
                                match lang {
                                    UiLanguage::Vietnamese => format!("Lưu quy tắc ứng dụng thất bại: {e}"),
                                    UiLanguage::English => format!("Failed to save app rule: {e}"),
                                },
                                true,
                            );
                            continue;
                        }
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::UpsertAppRule { rule });
                    }
                    self.reload_library_from_db();
                }
                ViewAction::DeleteAppRule(rule_id) => {
                    self.performance_ui.last_deleted_rule =
                        self.app_rules.iter().find(|r| r.id == rule_id).cloned();
                    if let Some(ref db) = self.db {
                        let _ = db.delete_app_rule(&rule_id);
                    }
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::DeleteAppRule { rule_id });
                    }
                    self.reload_library_from_db();
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(
                            lang,
                            "Đã xóa quy tắc ứng dụng (có thể Hoàn tác)",
                            "App rule removed (Undo available)",
                        ),
                        false,
                    );
                }
                ViewAction::UndoDeleteAppRule => {
                    if let Some(rule) = self.performance_ui.last_deleted_rule.take() {
                        if let Some(ref db) = self.db {
                            let _ = db.upsert_app_rule(&rule);
                        }
                        if self.daemon_status.is_online() {
                            self.ipc.send(IpcRequest::UpsertAppRule { rule });
                        }
                        self.reload_library_from_db();
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(lang, "Đã khôi phục quy tắc ứng dụng", "Restored deleted app rule"),
                            false,
                        );
                    }
                }
                ViewAction::FetchRunningProcesses => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ListRunningProcesses);
                    } else {
                        self.performance_ui.running_processes = enumerate_local_running_windows();
                    }
                }
                ViewAction::UpsertPlaylist(pl) => {
                    let pl_id = pl.id.clone();
                    if let Some(ref mut db) = self.db
                        && let Err(e) = db.upsert_playlist(&pl) {
                            let lang = self.config.settings.ui_language;
                            self.push_toast(
                                match lang {
                                    UiLanguage::Vietnamese => format!("Lưu danh sách phát thất bại: {e}"),
                                    UiLanguage::English => format!("Failed to save playlist: {e}"),
                                },
                                true,
                            );
                            continue;
                        }
                    self.reload_library_from_db();
                    if self.daemon_status.is_online()
                        && self.active_playlist.playlist_id.as_deref() == Some(pl_id.as_str())
                    {
                        self.ipc.send(IpcRequest::PlaylistControl {
                            monitor_key: self.active_playlist.monitor_key.clone(),
                            action: rwe_core::ipc::PlaylistAction::Reload { playlist_id: pl_id },
                        });
                    }
                }
                ViewAction::DeletePlaylist(pl_id) => {
                    if let Some(ref db) = self.db {
                        let _ = db.delete_playlist(&pl_id);
                    }
                    if self.active_playlist.playlist_id.as_deref() == Some(pl_id.as_str()) {
                        self.active_playlist.playlist_id = None;
                    }
                    self.reload_library_from_db();
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(lang, "Đã xóa danh sách phát", "Playlist deleted"),
                        false,
                    );
                }
                ViewAction::PlaylistControl {
                    monitor_key,
                    action,
                } => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::PlaylistControl {
                            monitor_key,
                            action,
                        });
                    } else {
                        match action {
                            rwe_core::ipc::PlaylistAction::Activate { playlist_id } => {
                                self.active_playlist = ActivePlaylistState {
                                    monitor_key,
                                    playlist_id: Some(playlist_id),
                                    current_index: 0,
                                    timer_paused: false,
                                    next_switch_in_secs: Some(900),
                                };
                            }
                            rwe_core::ipc::PlaylistAction::Deactivate => {
                                self.active_playlist.playlist_id = None;
                            }
                            rwe_core::ipc::PlaylistAction::ToggleTimer => {
                                self.active_playlist.timer_paused =
                                    !self.active_playlist.timer_paused;
                            }
                            _ => {}
                        }
                    }
                }
                ViewAction::UpdateSettings { settings, hotkeys } => {
                    if settings.ui_theme != self.applied_theme {
                        self.applied_theme = settings.ui_theme;
                        self.palette = apply_theme(ctx, &self.studio, self.applied_theme);
                        self.dwm_theme_synced_is_dark = None;
                    }
                    self.config.settings = settings.clone();
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if let Some(ref hks) = hotkeys
                        && let Some(ref db) = self.db {
                            if let Ok(existing) = db.list_hotkeys() {
                                for old in existing {
                                    if !hks.iter().any(|h| h.id == old.id) {
                                        let _ = db.delete_hotkey(&old.id);
                                    }
                                }
                            }
                            for hk in hks {
                                let _ = db.upsert_hotkey(hk);
                            }
                        }
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::UpdateSettings { settings, hotkeys });
                    }
                }
                ViewAction::UpdateTaskbar {
                    taskbar,
                    widget,
                    toast,
                    throttled,
                    release_commit,
                } => {
                    let taskbar = taskbar.map(rwe_core::TaskbarSettings::clamped);
                    let widget = widget.map(rwe_core::TaskbarWidgetSettings::clamped);
                    if let Some(ref tb) = taskbar {
                        self.config.settings.taskbar = tb.clone();
                    }
                    if let Some(ref w) = widget {
                        self.config.settings.taskbar_widget = w.clone();
                    }
                    if throttled {
                        if let Some(live_req) = self.throttler.on_taskbar_slider_changed(
                            taskbar,
                            widget,
                            now,
                        ) && self.daemon_status.is_online()
                        {
                            self.ipc.send(live_req);
                        }
                        if release_commit
                            && let Some((tb_opt, w_opt, commit_req)) =
                                self.throttler.commit_taskbar_now()
                        {
                            if let Some(tb) = tb_opt {
                                self.config.settings.taskbar = tb.clamped();
                            }
                            if let Some(w) = w_opt {
                                self.config.settings.taskbar_widget = w.clamped();
                            }
                            let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                            if self.daemon_status.is_online() {
                                self.ipc.send(commit_req);
                            }
                        }
                    } else {
                        self.throttler.clear_pending_taskbar();
                        let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                        if self.daemon_status.is_online() {
                            self.ipc.send(IpcRequest::UpdateTaskbar { taskbar, widget });
                            self.ipc.send(IpcRequest::GetTelemetry);
                        }
                    }
                    if let Some(msg) = toast {
                        self.push_toast(msg, false);
                    }
                }
                ViewAction::UpdateDesktopWidgets {
                    config,
                    toast,
                    throttled,
                    release_commit,
                } => {
                    let config = config.clamped();
                    self.config.settings.desktop_widgets = config.clone();
                    if throttled {
                        if let Some(live_req) = self
                            .throttler
                            .on_desktop_widgets_slider_changed(config, now)
                            && self.daemon_status.is_online()
                        {
                            self.ipc.send(live_req);
                        }
                        if release_commit
                            && let Some((dw_cfg, commit_req)) =
                                self.throttler.commit_desktop_widgets_now()
                        {
                            self.config.settings.desktop_widgets = dw_cfg.clamped();
                            let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                            if self.daemon_status.is_online() {
                                self.ipc.send(commit_req);
                            }
                        }
                    } else {
                        self.throttler.clear_pending_desktop_widgets();
                        let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                        if self.daemon_status.is_online() {
                            self.ipc.send(IpcRequest::UpdateDesktopWidgets { config });
                            self.ipc.send(IpcRequest::GetTelemetry);
                        }
                    }
                    if let Some(msg) = toast {
                        self.push_toast(msg, false);
                    }
                }
                ViewAction::SearchWeatherCity(query) => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::SearchWeatherCity { query });
                    } else {
                        let lang = self.config.settings.ui_language;
                        self.widgets_ui.weather_searching = false;
                        self.widgets_ui.weather_search_error = Some(
                            tr(
                                lang,
                                "Hãy khởi động SoraAuraDaemon để tìm thành phố qua Open-Meteo.",
                                "Start SoraAuraDaemon to search cities via Open-Meteo.",
                            )
                            .to_string(),
                        );
                    }
                }
                ViewAction::RefreshWeatherNow => {
                    let lang = self.config.settings.ui_language;
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::RefreshWeatherNow);
                        self.ipc.send(IpcRequest::GetTelemetry);
                        self.push_toast(
                            tr(lang, "Đang làm mới dữ liệu thời tiết...", "Refreshing weather data..."),
                            false,
                        );
                    } else {
                        self.push_toast(
                            tr(
                                lang,
                                "Daemon đang tắt — khởi động Daemon để làm mới thời tiết",
                                "Daemon is offline — start daemon to refresh weather",
                            ),
                            true,
                        );
                    }
                }
                ViewAction::TimerControl(action) => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::TimerControl { action });
                        self.ipc.send(IpcRequest::GetTelemetry);
                    } else {
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(
                                lang,
                                "Daemon đang tắt — khởi động Daemon để điều khiển hẹn giờ",
                                "Daemon is offline — start daemon to control timer",
                            ),
                            true,
                        );
                    }
                }
                ViewAction::MediaControl(action) => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::MediaControl { action });
                        self.ipc.send(IpcRequest::GetTelemetry);
                    } else {
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(
                                lang,
                                "Daemon đang tắt — khởi động Daemon để điều khiển phát nhạc",
                                "Daemon is offline — start daemon for media controls",
                            ),
                            true,
                        );
                    }
                }
                ViewAction::ResetDesktopWidgetLayout => {
                    let _ = self
                        .config
                        .settings
                        .desktop_widgets
                        .apply_preset("reset_positions");
                    self.throttler.clear_pending_desktop_widgets();
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ResetDesktopWidgetLayout);
                        self.ipc.send(IpcRequest::GetTelemetry);
                    }
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(
                            lang,
                            "Đã đặt lại vị trí các tiện ích màn hình",
                            "Reset desktop widget positions",
                        ),
                        false,
                    );
                }
                ViewAction::ClearThumbCache => {
                    let lang = self.config.settings.ui_language;
                    match self.thumbs.clear_all() {
                        Ok(freed) => self.push_toast(
                            match lang {
                                UiLanguage::Vietnamese => format!(
                                    "Đã xóa bộ nhớ đệm ảnh thu nhỏ (giải phóng {})",
                                    format_mb(freed)
                                ),
                                UiLanguage::English => {
                                    format!("Cleared thumbnail cache ({} freed)", format_mb(freed))
                                }
                            },
                            false,
                        ),
                        Err(e) => self.push_toast(
                            match lang {
                                UiLanguage::Vietnamese => format!("Xóa bộ nhớ đệm thất bại: {e}"),
                                UiLanguage::English => format!("Failed to clear cache: {e}"),
                            },
                            true,
                        ),
                    }
                }
                ViewAction::ReloadDesktopAttachment => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ReloadDesktopAttachment);
                    } else {
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(
                                lang,
                                "Daemon đang tắt — hãy bấm Khởi động Daemon trước",
                                "Daemon is offline — click Start Daemon first",
                            ),
                            true,
                        );
                    }
                }
                ViewAction::OpenLogsFolder => {
                    let logs_dir = self.paths.logs_dir();
                    let _ = std::fs::create_dir_all(&logs_dir);
                    let _ = std::process::Command::new("explorer").arg(&logs_dir).spawn();
                }
                ViewAction::ReopenOnboarding => {
                    self.onboarding.step = 0;
                    self.onboarding.open = true;
                }
                ViewAction::CheckForUpdates => {
                    let t = UiText::for_lang(self.config.settings.ui_language);
                    self.last_update_check_was_auto = false;
                    self.update_banner_dismissed = false;
                    let slug_raw = self.config.settings.update_repo_slug.trim().to_string();
                    let normalized = normalize_repo_slug(&slug_raw).unwrap_or(slug_raw.clone());
                    if normalized != self.config.settings.update_repo_slug {
                        self.config.settings.update_repo_slug = normalized.clone();
                        let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    }
                    if self.daemon_status.is_online() {
                        self.settings_ui.update_checking = true;
                        self.ipc.send(IpcRequest::CheckForUpdates {
                            repo_slug: Some(normalized),
                        });
                        self.push_toast(t.toast_checking_updates, false);
                    } else {
                        self.settings_ui.update_checking = false;
                        self.settings_ui.update_result = Some(UpdateCheckResult {
                            status: UpdateCheckStatus::Error,
                            current_version: APP_VERSION.to_string(),
                            message: t.toast_daemon_offline_updates.to_string(),
                            ..Default::default()
                        });
                        self.push_toast(t.toast_daemon_offline_updates, true);
                    }
                }
                ViewAction::OpenUrl(url) => {
                    if url.starts_with("https://") || url.starts_with("http://") {
                        ctx.open_url(egui::OpenUrl::new_tab(url));
                    }
                }
                ViewAction::ExecuteImport { paths, mode } => {
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::ImportMedia { paths, mode });
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            tr(lang, "Đang nhập phương tiện qua Daemon...", "Importing media via daemon..."),
                            false,
                        );
                    } else {
                        self.import_locally_offline(paths, mode);
                    }
                }
                ViewAction::CompleteOnboarding {
                    rules,
                    starter_wallpaper_id,
                    autostart,
                } => {
                    self.config.performance = rules.clone();
                    self.config.settings.autostart_enabled = autostart;
                    self.config.settings.onboarding_completed = true;
                    let _ = save_config_atomic(&self.paths.settings_path(), &self.config);
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::UpdatePerformanceRules { rules });
                        self.ipc.send(IpcRequest::UpdateSettings {
                            settings: self.config.settings.clone(),
                            hotkeys: None,
                        });
                        if let Some(wp_id) = starter_wallpaper_id {
                            self.ipc.send(IpcRequest::ApplyWallpaper {
                                target: MonitorTarget::Primary,
                                wallpaper_id: wp_id,
                                layout_mode: Some(self.config.layout_mode),
                            });
                        }
                    }
                    let lang = self.config.settings.ui_language;
                    self.push_toast(
                        tr(lang, "Hoàn tất thiết lập Sora Aura", "Sora Aura setup complete"),
                        false,
                    );
                }
                ViewAction::GlobalPlayback(command) => {
                    let t = UiText::for_lang(self.config.settings.ui_language);
                    let msg = match command {
                        PlaybackCommand::TogglePause => {
                            if self.telemetry.global_paused {
                                t.toast_resumed_all
                            } else {
                                t.toast_paused_all
                            }
                        }
                        PlaybackCommand::Pause => t.toast_paused_all,
                        PlaybackCommand::Resume => t.toast_resumed_all,
                        PlaybackCommand::ToggleMute => {
                            if self.telemetry.global_muted {
                                t.toast_unmuted_all
                            } else {
                                t.toast_muted_all
                            }
                        }
                        PlaybackCommand::Mute => t.toast_muted_all,
                        PlaybackCommand::Unmute => t.toast_unmuted_all,
                    };
                    if self.daemon_status.is_online() {
                        self.ipc.send(IpcRequest::SetGlobalPlayback { command });
                    } else {
                        match command {
                            PlaybackCommand::TogglePause => {
                                self.telemetry.global_paused = !self.telemetry.global_paused;
                            }
                            PlaybackCommand::Pause => {
                                self.telemetry.global_paused = true;
                            }
                            PlaybackCommand::Resume => {
                                self.telemetry.global_paused = false;
                            }
                            PlaybackCommand::ToggleMute => {
                                self.telemetry.global_muted = !self.telemetry.global_muted;
                            }
                            PlaybackCommand::Mute => {
                                self.telemetry.global_muted = true;
                            }
                            PlaybackCommand::Unmute => {
                                self.telemetry.global_muted = false;
                            }
                        }
                    }
                    self.push_toast(msg, false);
                }
                ViewAction::StartDaemon => match spawn_daemon_process() {
                    Ok(pid) => {
                        let lang = self.config.settings.ui_language;
                        self.push_toast(
                            match lang {
                                UiLanguage::Vietnamese => {
                                    format!("Đã khởi động SoraAuraDaemon (PID {pid})")
                                }
                                UiLanguage::English => {
                                    format!("Launched SoraAuraDaemon (PID {pid})")
                                }
                            },
                            false,
                        );
                        self.daemon_status = DaemonStatus::Connecting;
                        self.ipc.reconnect();
                    }
                    Err(err) => {
                        self.push_toast(err, true);
                    }
                },
                ViewAction::ReconnectDaemon => {
                    self.daemon_status = DaemonStatus::Connecting;
                    self.ipc.reconnect();
                }
            }
        }
    }

    fn import_locally_offline(&mut self, paths: Vec<PathBuf>, mode: ImportMode) {
        let Some(ref mut db) = self.db else {
            return;
        };
        let mut imported_count = 0usize;
        let mut skipped_count = 0usize;
        let mut first_id: Option<String> = None;

        for path in paths {
            let Ok(items) = scan_import_path(&path) else {
                skipped_count += 1;
                continue;
            };
            for mut item in items {
                if item.wallpaper.compat_status == rwe_core::CompatStatus::Unsupported {
                    skipped_count += 1;
                    continue;
                }
                if mode == ImportMode::Copy
                    && let Some(file_name) = PathBuf::from(&item.wallpaper.entry_file).file_name() {
                        let dst_dir = self.paths.library_media_dir().join(&item.wallpaper.id);
                        if std::fs::create_dir_all(&dst_dir).is_ok() {
                            let dst_file = dst_dir.join(file_name);
                            if std::fs::copy(&item.wallpaper.entry_file, &dst_file).is_ok() {
                                let s = dst_file.to_string_lossy().into_owned();
                                item.wallpaper.entry_file = s.clone();
                                item.wallpaper.source_path = s;
                            }
                        }
                    }
                if db.upsert_wallpaper(&item.wallpaper).is_ok() {
                    let _ = db.replace_wallpaper_properties(&item.wallpaper.id, &item.properties);
                    let _ = db.upsert_playback_override(&item.playback_override);
                    if first_id.is_none() {
                        first_id = Some(item.wallpaper.id.clone());
                    }
                    imported_count += 1;
                } else {
                    skipped_count += 1;
                }
            }
        }

        self.reload_library_from_db();
        if let Some(id) = first_id {
            self.selected_wallpaper_id = Some(id);
            let (ov, props) =
                load_inspector_data(self.db.as_mut(), self.selected_wallpaper_id.as_deref());
            self.inspector_override = ov;
            self.inspector_properties = props;
        }
        let lang = self.config.settings.ui_language;
        self.push_toast(
            match lang {
                UiLanguage::Vietnamese => format!(
                    "Đã nhập {imported_count} hình nền cục bộ ({skipped_count} bỏ qua)"
                ),
                UiLanguage::English => format!(
                    "Imported {} locally ({skipped_count} skipped)",
                    format_count(imported_count, "wallpaper", "wallpapers")
                ),
            },
            false,
        );
    }

    fn render_top_toolbar(&mut self, ui: &mut Ui, actions: &mut Vec<ViewAction>) {
        let p = self.palette;
        let studio = &self.studio;
        let lang = self.config.settings.ui_language;
        let t = UiText::for_lang(lang);
        let mut cleared_search = false;

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            // Pill-shaped frosted search well (Ctrl+F) with Search icon & crisp focus border
            let search_w = (ui.available_width() * 0.24).clamp(158.0, 268.0);
            let search_id = ui.make_persistent_id("toolbar_search_input");
            let search_focused = ui.memory(|m| m.has_focus(search_id));
            let pill_stroke = if search_focused {
                Stroke::new(1.5, p.accent_sky)
            } else {
                Stroke::new(studio.hairline(), p.border_card)
            };
            let mut search_resp = None;
            Frame::new()
                .fill(p.surface_elevated)
                .stroke(pill_stroke)
                .corner_radius(studio.radius_pill())
                .inner_margin(Margin::symmetric(10, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let ic_rect = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover()).0;
                        paint_icon(
                            ui.painter(),
                            ic_rect,
                            Icon::Search,
                            if search_focused { p.accent_cyan } else { p.text_muted },
                        );
                        let resp = ui
                            .add(
                                egui::TextEdit::singleline(&mut self.search_text)
                                    .id(search_id)
                                    .frame(Frame::NONE)
                                    .desired_width((search_w - 30.0).max(110.0))
                                    .hint_text(t.search_placeholder),
                            )
                            .accessible_name(t.search_a11y);
                        search_resp = Some(resp);
                    });
                });
            if let Some(resp) = search_resp {
                if self.focus_search_requested {
                    resp.request_focus();
                    self.focus_search_requested = false;
                }
                if !self.search_text.is_empty()
                    && icon_button(ui, &p, studio, Icon::Close, false, 28.0, t.clear_search_tip)
                        .clicked()
                {
                    self.search_text.clear();
                    resp.request_focus();
                    cleared_search = true;
                }
            }
            let trimmed = self.search_text.trim().to_string();
            self.query.search = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };

            // Type Filter Pills: All, Video, Shader, Animated, Image
            for (kind_opt, label, icon) in [
                (None, t.filter_all, None),
                (
                    Some(WallpaperKind::Video),
                    t.filter_video,
                    Some(icon_for_kind(WallpaperKind::Video)),
                ),
                (
                    Some(WallpaperKind::WgslShader),
                    t.filter_shader,
                    Some(icon_for_kind(WallpaperKind::WgslShader)),
                ),
                (
                    Some(WallpaperKind::AnimatedImage),
                    t.filter_animated,
                    Some(icon_for_kind(WallpaperKind::AnimatedImage)),
                ),
                (
                    Some(WallpaperKind::StaticImage),
                    t.filter_image,
                    Some(icon_for_kind(WallpaperKind::StaticImage)),
                ),
            ] {
                if filter_chip(ui, &p, studio, label, icon, self.query.kind == kind_opt)
                    .accessible_name(format!("Filter: {label}"))
                    .clicked()
                {
                    self.query.kind = kind_opt;
                    self.nav = NavSection::Library;
                }
            }

            // Favorites toggle
            if icon_button(
                ui,
                &p,
                studio,
                if self.query.favorites_only {
                    Icon::StarFilled
                } else {
                    Icon::Star
                },
                self.query.favorites_only,
                28.0,
                t.filter_favorites_tip,
            )
            .clicked()
            {
                self.query.favorites_only = !self.query.favorites_only;
                self.nav = NavSection::Library;
            }

            // Sort selector
            egui::ComboBox::from_id_salt("toolbar_sort_combo")
                .width(126.0)
                .selected_text(sort_by_label_i18n(self.query.sort_by, lang))
                .show_ui(ui, |ui| {
                    for sort in [
                        WallpaperSortBy::RecentlyUsed,
                        WallpaperSortBy::TitleAsc,
                        WallpaperSortBy::TitleDesc,
                        WallpaperSortBy::Newest,
                        WallpaperSortBy::Oldest,
                        WallpaperSortBy::FileSizeDesc,
                    ] {
                        ui.selectable_value(
                            &mut self.query.sort_by,
                            sort,
                            sort_by_label_i18n(sort, lang),
                        );
                    }
                })
                .response
                .accessible_name(t.sort_a11y);

            // Right side: + Import CTA, Global Pause/Mute pills
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(ui, &p, studio, t.btn_import, Some(Icon::Plus)).clicked() {
                    actions.push(ViewAction::OpenImportModal);
                }

                let is_muted = self.telemetry.global_muted;
                if icon_button(
                    ui,
                    &p,
                    studio,
                    if is_muted {
                        Icon::VolumeMuted
                    } else {
                        Icon::VolumeOn
                    },
                    is_muted,
                    28.0,
                    if is_muted {
                        t.unmute_all_tip
                    } else {
                        t.mute_all_tip
                    },
                )
                .clicked()
                {
                    actions.push(ViewAction::GlobalPlayback(PlaybackCommand::ToggleMute));
                }

                let is_paused = self.telemetry.global_paused;
                let pb_lbl = if is_paused {
                    t.playback_paused
                } else {
                    t.playback_playing
                };
                if filter_chip(
                    ui,
                    &p,
                    studio,
                    pb_lbl,
                    Some(if is_paused { Icon::Play } else { Icon::Pause }),
                    is_paused,
                )
                .accessible_name(format!("Playback: {pb_lbl}"))
                .clicked()
                {
                    actions.push(ViewAction::GlobalPlayback(PlaybackCommand::TogglePause));
                }
            });
        });

        if cleared_search {
            self.push_toast(t.toast_search_cleared, false);
        }
    }

    fn render_nav_rail(
        &mut self,
        ui: &mut Ui,
        layout: ResponsiveLayout,
        actions: &mut Vec<ViewAction>,
    ) {
        let p = self.palette;
        let studio = &self.studio;
        let lang = self.config.settings.ui_language;
        let t = UiText::for_lang(lang);

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;

            if !layout.rail_compact {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Official Sora Aura logo badge with subtle Ice Cyan glow ring
                    let (logo_rect, logo_resp) =
                        ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    paint_sora_aura_logo(
                        ui.painter(),
                        logo_rect,
                        &p,
                        self.brand_logo.as_ref(),
                        CornerRadius::same(7),
                    );
                    let _ = logo_resp;

                    ui.label(
                        RichText::new("Sora Aura")
                            .size(14.5)
                            .strong()
                            .color(p.text),
                    );

                    // Sleek clickable v1.0.0 version pill -> jumps straight to Settings -> About & Updates
                    let ver_label = format!("v{APP_VERSION}");
                    let ver_galley = ui.painter().layout_no_wrap(
                        ver_label.clone(),
                        egui::FontId::monospace(10.0),
                        p.accent_cyan,
                    );
                    let (ver_rect, ver_resp) = ui.allocate_exact_size(
                        vec2(ver_galley.size().x + 10.0, 18.0),
                        Sense::click(),
                    );
                    ver_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            ui.is_enabled(),
                            format!("Sora Aura {ver_label}"),
                        )
                    });
                    if ui.is_rect_visible(ver_rect) {
                        let fill = if ver_resp.hovered() {
                            p.accent_subtle
                        } else {
                            p.surface_elevated
                        };
                        let stroke = if ver_resp.hovered() {
                            Stroke::new(1.0, p.accent_sky)
                        } else {
                            Stroke::new(0.75, p.border_card)
                        };
                        ui.painter().rect_filled(ver_rect, studio.radius_pill(), fill);
                        ui.painter()
                            .rect_stroke(ver_rect, studio.radius_pill(), stroke, StrokeKind::Inside);
                        ui.painter().galley(
                            pos2(
                                ver_rect.left() + 5.0,
                                ver_rect.center().y - ver_galley.size().y * 0.5,
                            ),
                            ver_galley,
                            if ver_resp.hovered() {
                                p.on_accent_subtle
                            } else {
                                p.accent_text
                            },
                        );
                    }
                    if ver_resp.on_hover_text(t.nav_version_tooltip).clicked() {
                        self.nav = NavSection::Settings;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(
                            ui,
                            &p,
                            studio,
                            Icon::ChevronLeft,
                            false,
                            24.0,
                            t.nav_collapse_sidebar,
                        )
                        .clicked()
                        {
                            self.user_pinned_compact_rail = true;
                        }
                    });
                });
                ui.add_space(8.0);
            } else {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    // Official Sora Aura logo badge in collapsed rail mode
                    let (logo_rect, logo_resp) =
                        ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                    paint_sora_aura_logo(
                        ui.painter(),
                        logo_rect,
                        &p,
                        self.brand_logo.as_ref(),
                        CornerRadius::same(7),
                    );
                    let _ = logo_resp.on_hover_text(format!("Sora Aura v{APP_VERSION}"));

                    if icon_button(
                        ui,
                        &p,
                        studio,
                        Icon::ChevronRight,
                        false,
                        28.0,
                        t.nav_expand_sidebar,
                    )
                    .clicked()
                    {
                        self.user_pinned_compact_rail = false;
                    }
                });
                ui.add_space(4.0);
            }

            let nav_items = [
                (NavSection::Library, t.nav_library, Icon::LibraryGrid),
                (NavSection::Monitors, t.nav_monitors, Icon::Monitor),
                (NavSection::Performance, t.nav_performance, Icon::Gauge),
                (NavSection::Taskbar, t.nav_taskbar, Icon::Taskbar),
                (NavSection::Widgets, t.nav_widgets, Icon::Widgets),
                (NavSection::Playlists, t.nav_playlists, Icon::Playlist),
                (NavSection::Settings, t.nav_settings, Icon::Settings),
            ];

            let has_update_available = self
                .settings_ui
                .update_result
                .as_ref()
                .is_some_and(|r| r.status == UpdateCheckStatus::UpdateAvailable);
            for (sec, label, icon) in nav_items {
                let resp =
                    nav_rail_item(ui, &p, studio, label, icon, self.nav == sec, layout.rail_compact);
                if sec == NavSection::Settings && has_update_available {
                    let dot_center = pos2(resp.rect.right() - 10.0, resp.rect.top() + 10.0);
                    ui.painter().circle_filled(dot_center, 3.5, p.accent_sky);
                }
                if resp.clicked() {
                    self.nav = sec;
                }
            }

            if !layout.rail_compact {
                ui.add_space(10.0);
                hairline_divider(ui, &p);
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t.nav_collections_eyebrow)
                        .size(11.0)
                        .strong()
                        .color(p.accent_eyebrow),
                );
                if ghost_button(ui, &p, studio, t.nav_favorites, Some(Icon::StarFilled), 28.0)
                    .accessible_name(format!("Collection: {}", t.nav_favorites))
                    .clicked()
                {
                    self.nav = NavSection::Library;
                    self.query.favorites_only = true;
                    self.query.kind = None;
                }
                if ghost_button(ui, &p, studio, t.nav_wgsl_shaders, Some(Icon::ShaderSpark), 28.0)
                    .accessible_name(format!("Collection: {}", t.nav_wgsl_shaders))
                    .clicked()
                {
                    self.nav = NavSection::Library;
                    self.query.favorites_only = false;
                    self.query.kind = Some(WallpaperKind::WgslShader);
                }
                if ghost_button(ui, &p, studio, t.nav_all_media, Some(Icon::LibraryGrid), 28.0)
                    .accessible_name(format!("Collection: {}", t.nav_all_media))
                    .clicked()
                {
                    self.nav = NavSection::Library;
                    actions.push(ViewAction::ResetLibraryFilters);
                }
            }

            // Bottom daemon health card + quick VI/EN language switch pill in rail footer
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.add_space(4.0);
                if !layout.rail_compact {
                    // Quick bilingual toggle row (VI / EN)
                    ui.horizontal(|ui| {
                        let next_lang = match lang {
                            UiLanguage::Vietnamese => UiLanguage::English,
                            UiLanguage::English => UiLanguage::Vietnamese,
                        };
                        let lang_badge = match lang {
                            UiLanguage::Vietnamese => "VI · Tiếng Việt",
                            UiLanguage::English => "EN · English",
                        };
                        if ghost_button(ui, &p, studio, lang_badge, Some(Icon::Globe), 26.0)
                            .accessible_name(t.nav_switch_language_tip)
                            .on_hover_text(t.nav_switch_language_tip)
                            .clicked()
                        {
                            let mut next_settings = self.config.settings.clone();
                            next_settings.ui_language = next_lang;
                            actions.push(ViewAction::UpdateSettings {
                                settings: next_settings,
                                hotkeys: None,
                            });
                        }
                    });
                    ui.add_space(4.0);

                    match &self.daemon_status {
                        DaemonStatus::Online { daemon_pid, .. } => {
                            let ram_txt = format_mb(self.telemetry.private_ram_bytes);
                            Frame::new()
                                .fill(p.surface_section)
                                .stroke(Stroke::new(
                                    studio.hairline(),
                                    with_token_alpha(p.success, 90),
                                ))
                                .corner_radius(studio.radius_md())
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (orb_r, _) = ui.allocate_exact_size(
                                            vec2(10.0, 10.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            orb_r.center(),
                                            5.0,
                                            with_token_alpha(p.success, 52),
                                        );
                                        ui.painter().circle_filled(orb_r.center(), 3.2, p.success);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            ui.label(
                                                RichText::new(format!("Daemon PID {daemon_pid}"))
                                                    .size(11.5)
                                                    .strong()
                                                    .color(p.text),
                                            );
                                            ui.label(
                                                RichText::new(format!("RAM {ram_txt}"))
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(p.accent_text),
                                            );
                                        });
                                    });
                                });
                        }
                        DaemonStatus::Connecting => {
                            status_pill(
                                ui,
                                studio,
                                Icon::Refresh,
                                t.nav_daemon_connecting,
                                p.info_subtle,
                                p.on_info_subtle,
                            );
                        }
                        DaemonStatus::Offline { .. } => {
                            if primary_button(
                                ui,
                                &p,
                                studio,
                                t.nav_start_daemon,
                                Some(Icon::Play),
                            )
                            .accessible_name(format!("{} (Sidebar)", t.nav_start_daemon))
                            .clicked()
                            {
                                actions.push(ViewAction::StartDaemon);
                            }
                        }
                    }
                } else {
                    let (col, tip) = match &self.daemon_status {
                        DaemonStatus::Online { .. } => (p.success, t.nav_daemon_online),
                        DaemonStatus::Connecting => (p.info, t.nav_daemon_connecting),
                        DaemonStatus::Offline { .. } => (p.danger, t.nav_daemon_offline),
                    };
                    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 24.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tip)
                    });
                    ui.painter().circle_filled(r.center(), 6.5, with_token_alpha(col, 48));
                    ui.painter().circle_filled(r.center(), 4.2, col);
                    if resp.clicked() && !self.daemon_status.is_online() {
                        actions.push(ViewAction::StartDaemon);
                    }
                    resp.on_hover_text(tip);
                }
            });
        });
    }

    fn render_telemetry_strip(&mut self, ui: &mut Ui, actions: &mut Vec<ViewAction>) {
        let p = self.palette;
        let studio = &self.studio;
        let lang = self.config.settings.ui_language;
        let t = UiText::for_lang(lang);

        let active_pause_reason = self
            .telemetry
            .monitors
            .iter()
            .find(|m| m.pause_reason != PauseReason::None)
            .map(|m| m.pause_reason)
            .unwrap_or(if self.telemetry.global_paused {
                PauseReason::Manual
            } else {
                PauseReason::None
            });
        let has_error = self
            .telemetry
            .monitors
            .iter()
            .any(|m| m.state == MonitorRuntimeState::Error || m.last_error.is_some());

        let max_fps = self
            .telemetry
            .monitors
            .iter()
            .map(|m| m.fps)
            .fold(0.0_f32, f32::max);
        let backend_label = self
            .telemetry
            .monitors
            .iter()
            .find(|m| !m.backend_label.is_empty())
            .map(|m| m.backend_label.as_str())
            .unwrap_or(if self.daemon_status.is_online() {
                t.status_idle
            } else {
                t.status_offline
            });

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;

            // 1. Daemon / Playback status pill (icon + text + color — never color alone!)
            if !self.daemon_status.is_online() {
                status_pill(
                    ui,
                    studio,
                    Icon::ErrorCircle,
                    t.status_daemon_offline,
                    p.danger_subtle,
                    p.on_danger_subtle,
                );
            } else if has_error {
                status_pill(
                    ui,
                    studio,
                    Icon::AlertTriangle,
                    t.status_error_logs,
                    p.danger_subtle,
                    p.on_danger_subtle,
                );
            } else if active_pause_reason != PauseReason::None {
                status_pill(
                    ui,
                    studio,
                    Icon::Pause,
                    &format!(
                        "{} · {}",
                        t.status_paused_prefix,
                        pause_reason_label_i18n(active_pause_reason, lang)
                    ),
                    p.warning_subtle,
                    p.on_warning_subtle,
                );
            } else {
                status_pill(
                    ui,
                    studio,
                    Icon::CheckCircle,
                    t.status_active,
                    p.success_subtle,
                    p.on_success_subtle,
                );
            }

            // Fixed-width tabular monospace telemetry slots (Mist Gray label + #7BD0FF numeric value)
            telemetry_kv_slot(
                ui,
                &p,
                122.0,
                "RAM",
                &format_mb(self.telemetry.private_ram_bytes),
                p.accent_text,
            );
            telemetry_kv_slot(
                ui,
                &p,
                110.0,
                "VRAM",
                &format_mb(self.telemetry.vram_bytes),
                p.accent_text,
            );
            let gpu_col = if self.telemetry.gpu_percent > 35.0 {
                p.danger
            } else if self.telemetry.gpu_percent > 15.0 {
                p.warning
            } else {
                p.accent_text
            };
            telemetry_kv_slot(
                ui,
                &p,
                88.0,
                "GPU",
                &format!("{:.1}%", self.telemetry.gpu_percent),
                gpu_col,
            );
            telemetry_kv_slot(
                ui,
                &p,
                68.0,
                "FPS",
                &format!("{:>2.0}", max_fps.round()),
                p.accent_text,
            );
            telemetry_slot(ui, &p, 114.0, backend_label, p.text_muted);

            // Right-aligned Pause/Resume All button
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let pause_lbl = if self.telemetry.global_paused {
                    t.btn_resume_all
                } else {
                    t.btn_pause_all
                };
                let pause_ic = if self.telemetry.global_paused {
                    Icon::Play
                } else {
                    Icon::Pause
                };
                if ghost_button(ui, &p, studio, pause_lbl, Some(pause_ic), 22.0).clicked() {
                    actions.push(ViewAction::GlobalPlayback(PlaybackCommand::TogglePause));
                }
            });
        });
    }

    fn render_floating_toast(&self, ctx: &egui::Context) {
        let Some(ref toast) = self.toast else {
            return;
        };
        if Instant::now() >= toast.expires_at {
            return;
        }
        let p = self.palette;
        let studio = &self.studio;
        let (bg, border, fg, icon, icon_col) = if toast.is_error {
            (
                p.danger_subtle,
                p.danger,
                p.on_danger_subtle,
                Icon::AlertTriangle,
                p.danger,
            )
        } else {
            (
                p.toast_bg,
                p.toast_border,
                p.toast_fg,
                Icon::CheckCircle,
                p.accent_cyan,
            )
        };

        Area::new(Id::unique("aura_floating_toast"))
            .order(Order::Foreground)
            .interactable(false)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -38.0))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(studio.hairline(), border))
                    .corner_radius(studio.radius_md())
                    .inner_margin(Margin::symmetric(12, 8))
                    .shadow(studio.tokens.shadow.pop_rust.to_egui_shadow())
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let (ic_rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            paint_icon(ui.painter(), ic_rect, icon, icon_col);
                            ui.label(
                                RichText::new(&toast.message)
                                    .size(12.5)
                                    .strong()
                                    .color(fg),
                            );
                        });
                    });
            });
    }
}

impl eframe::App for StudioApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.sync_dwm_titlebar(frame);
        self.handle_ipc_events(ctx);
        self.thumbs.poll_uploads(ctx);
        self.flush_debounced_sliders();

        // Fast 2 Hz telemetry poll ONLY on Performance view, 1 Hz everywhere else;
        // wake on host system_metrics (CPU/Network/Battery) ONLY on Taskbar & Widgets views.
        self.ipc.set_fast_telemetry(
            self.nav == NavSection::Performance,
            self.studio.tokens.motion.telemetry_poll_ms,
        );
        self.ipc.set_watch_system_metrics(matches!(
            self.nav,
            NavSection::Taskbar | NavSection::Widgets
        ));

        // Single bounded reconnect wakeup after auto-spawning sibling SoraAuraDaemon.exe
        if let Some(due) = self.auto_reconnect_at {
            let now = Instant::now();
            if now >= due {
                self.auto_reconnect_at = None;
                self.ipc.reconnect();
            } else {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
        }

        // Request bounded repaint ONLY while debounced slider commits are pending (keeps idle at 0 FPS!)
        if self.throttler.has_pending_commits() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Clear expired toast notifications cleanly, or schedule a single bounded wake to dismiss.
        if let Some(ref toast) = self.toast {
            let now = Instant::now();
            if now >= toast.expires_at {
                self.toast = None;
            } else {
                ctx.request_repaint_after(toast.expires_at.saturating_duration_since(now));
            }
        }

        // Handle OS drag-and-drop onto studio window:
        // `.soraw` / `.auraw` files open the Widget Package Install Modal;
        // other media files open the Wallpaper Import Modal (`S09`).
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            let mut widget_pkgs = Vec::new();
            let mut media_paths = Vec::new();
            for path in dropped {
                if is_supported_archive_path(&path) {
                    widget_pkgs.push(path);
                } else {
                    media_paths.push(path);
                }
            }
            if let Some(first_pkg) = widget_pkgs.into_iter().next() {
                self.widget_pkg_modal.inspect_path(first_pkg);
            }
            if !media_paths.is_empty() {
                self.import_modal.add_paths(media_paths);
                self.import_modal.open = true;
            }
        }

        // Global shortcuts: Ctrl+F focuses search; Ctrl+1..7 switches views;
        // Esc dismisses modals -> clears active search -> closes inspector drawer.
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.focus_search_requested = true;
            self.nav = NavSection::Library;
        }
        let nav_sections = [
            NavSection::Library,
            NavSection::Monitors,
            NavSection::Performance,
            NavSection::Taskbar,
            NavSection::Widgets,
            NavSection::Playlists,
            NavSection::Settings,
        ];
        for (digit, key) in [
            (1u8, Key::Num1),
            (2, Key::Num2),
            (3, Key::Num3),
            (4, Key::Num4),
            (5, Key::Num5),
            (6, Key::Num6),
            (7, Key::Num7),
        ] {
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key))
                && let Some(idx) = nav_index_for_digit_shortcut(digit)
                && let Some(&target_nav) = nav_sections.get(idx)
            {
                self.nav = target_nav;
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.widget_pkg_modal.open {
                self.widget_pkg_modal.close();
            } else if self.import_modal.open {
                self.import_modal.open = false;
            } else if self.performance_ui.picker_open {
                self.performance_ui.picker_open = false;
            } else if self.onboarding.open {
                self.onboarding.open = false;
            } else if !self.search_text.is_empty() {
                self.search_text.clear();
                self.query.search = None;
                let msg = UiText::for_lang(self.config.settings.ui_language).toast_search_cleared;
                self.push_toast(msg, false);
            } else {
                self.inspector_open = false;
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let win_w = ui.available_width();
        let layout = ResponsiveLayout::compute(
            win_w,
            &self.studio.tokens.layout,
            self.user_pinned_compact_rail,
        );

        if !self.monitors_ui.bar_user_overridden {
            self.monitors_ui.bar_collapsed = layout.default_monitor_bar_compact;
        }

        let mut actions: Vec<ViewAction> = Vec::new();
        let p = self.palette;
        let lang = self.config.settings.ui_language;
        let t = UiText::for_lang(lang);

        // 1. Always-visible Bottom Telemetry Strip (28px, Deep Section #0F131D + #1E2433 top border)
        Panel::bottom("telemetry_strip")
            .exact_size(self.studio.tokens.layout.telemetry_strip_height)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.surface_section)
                    .stroke(Stroke::new(self.studio.hairline(), p.border))
                    .inner_margin(Margin::symmetric(12, 2)),
            )
            .show(ui, |ui| {
                self.render_telemetry_strip(ui, &mut actions);
            });

        // 2. Contextual Library Top Toolbar (48px) — shown only in Library view so other
        //    tabs (Monitors, Performance, Taskbar, Widgets, Playlists, Settings) stay calm & uncluttered.
        if self.nav == NavSection::Library {
            Panel::top("top_toolbar")
                .exact_size(self.studio.tokens.layout.toolbar_height)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(p.surface_section)
                        .stroke(Stroke::new(self.studio.hairline(), p.border))
                        .inner_margin(Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| {
                    self.render_top_toolbar(ui, &mut actions);
                });
        }

        // 3. Non-blocking Offline / Attachment Recovery Inline Banner
        let has_monitor_error = self
            .telemetry
            .monitors
            .iter()
            .any(|m| m.state == MonitorRuntimeState::Error);
        if matches!(self.daemon_status, DaemonStatus::Offline { .. }) {
            Panel::top("offline_banner")
                .exact_size(36.0)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(p.warning_subtle)
                        .stroke(Stroke::new(self.studio.hairline(), p.warning))
                        .inner_margin(Margin::symmetric(12, 4)),
                )
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        let ic_rect = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover()).0;
                        paint_icon(ui.painter(), ic_rect, Icon::AlertTriangle, p.on_warning_subtle);
                        ui.label(
                            RichText::new(t.banner_offline)
                                .size(12.5)
                                .color(p.on_warning_subtle),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                &p,
                                &self.studio,
                                t.btn_reconnect,
                                Some(Icon::Refresh),
                            )
                            .clicked()
                            {
                                actions.push(ViewAction::ReconnectDaemon);
                            }
                            if primary_button(
                                ui,
                                &p,
                                &self.studio,
                                t.nav_start_daemon,
                                Some(Icon::Play),
                            )
                            .clicked()
                            {
                                actions.push(ViewAction::StartDaemon);
                            }
                        });
                    });
                });
        } else if has_monitor_error {
            Panel::top("reattach_banner")
                .exact_size(36.0)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(p.danger_subtle)
                        .stroke(Stroke::new(self.studio.hairline(), p.danger))
                        .inner_margin(Margin::symmetric(12, 4)),
                )
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(
                            RichText::new(t.banner_reattach)
                                .size(12.5)
                                .color(p.on_danger_subtle),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(
                                ui,
                                &p,
                                &self.studio,
                                t.btn_reload_attachment,
                                Some(Icon::Refresh),
                            )
                            .clicked()
                            {
                                actions.push(ViewAction::ReloadDesktopAttachment);
                            }
                        });
                    });
                });
        }

        // 3b. Dismissible Update Available Banner (when a newer GitHub Release is detected)
        if !self.update_banner_dismissed
            && let Some(ref res) = self.settings_ui.update_result
            && res.status == UpdateCheckStatus::UpdateAvailable
        {
            let latest = res.latest_version.as_deref().unwrap_or("new").to_string();
            let release_url = res.html_url.clone();
            Panel::top("update_available_banner")
                .exact_size(36.0)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(p.accent_subtle)
                        .stroke(Stroke::new(self.studio.hairline(), p.accent_sky))
                        .inner_margin(Margin::symmetric(12, 4)),
                )
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        let ic_rect = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover()).0;
                        paint_icon(ui.painter(), ic_rect, Icon::Download, p.accent_sky);
                        ui.label(
                            RichText::new(format!(
                                "{} — v{latest} (v{APP_VERSION})",
                                t.banner_update_available
                            ))
                            .size(12.5)
                            .strong()
                            .color(p.on_accent_subtle),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ghost_button(ui, &p, &self.studio, t.btn_dismiss, None, 26.0)
                                .accessible_name(t.btn_dismiss)
                                .clicked()
                            {
                                self.update_banner_dismissed = true;
                            }
                            if primary_button(
                                ui,
                                &p,
                                &self.studio,
                                t.set_open_release_page,
                                Some(Icon::ExternalLink),
                            )
                            .clicked()
                            {
                                if let Some(url) = release_url {
                                    actions.push(ViewAction::OpenUrl(url));
                                } else {
                                    self.nav = NavSection::Settings;
                                }
                            }
                        });
                    });
                });
        }

        // 4. Collapsible Multi-Monitor Spatial Bar (`S02`, 104px / 36px) on Library view
        if self.nav == NavSection::Library {
            let bar_h = if self.monitors_ui.bar_collapsed {
                self.studio.tokens.layout.monitor_bar_collapsed_height
            } else {
                self.studio.tokens.layout.monitor_bar_expanded_height
            };
            Panel::top("monitor_spatial_bar")
                .exact_size(bar_h)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(p.surface_section)
                        .stroke(Stroke::new(self.studio.hairline(), p.border))
                        .inner_margin(Margin::symmetric(12, 6)),
                )
                .show(ui, |ui| {
                    show_monitor_bar(
                        ui,
                        &p,
                        &self.studio,
                        lang,
                        &mut self.monitors_ui,
                        &self.monitors,
                        &self.config.assignments,
                        &self.wallpapers,
                        &self.telemetry,
                        &self.profiles,
                        &self.selected_monitor_key,
                        self.config.layout_mode,
                        &mut actions,
                    );
                });
        }

        // 5. Left Navigation Rail (216px / 56px responsive collapse, Obsidian #0A0E17)
        Panel::left("nav_rail")
            .exact_size(layout.rail_width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.bg)
                    .stroke(Stroke::new(self.studio.hairline(), p.border))
                    .inner_margin(Margin::same(8)),
            )
            .show(ui, |ui| {
                self.render_nav_rail(ui, layout, &mut actions);
            });

        // 6. Right Inspector Panel (`S03`, Deep Slate #151925, docked at >= 960px, drawer < 960px)
        let show_inspector = self.nav == NavSection::Library && self.inspector_open;
        let selected_monitor_label = self
            .monitors
            .iter()
            .enumerate()
            .find(|(_, m)| m.monitor_key == self.selected_monitor_key)
            .map(|(i, m)| format!("Monitor #{} ({})", i + 1, m.friendly_name))
            .unwrap_or_else(|| "Primary Monitor".to_string());

        if show_inspector
            && let InspectorPlacement::Docked(insp_w) = layout.inspector {
                let selected_wp = self
                    .selected_wallpaper_id
                    .as_deref()
                    .and_then(|id| self.wallpapers.iter().find(|w| w.id == id));
                Panel::right("inspector_panel")
                    .exact_size(insp_w)
                    .resizable(false)
                    .frame(
                        Frame::new()
                            .fill(p.surface)
                            .stroke(Stroke::new(self.studio.hairline(), p.border_card))
                            .inner_margin(Margin::ZERO),
                    )
                    .show(ui, |ui| {
                        show_inspector_panel(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.inspector_ui,
                            selected_wp,
                            &mut self.inspector_override,
                            &mut self.inspector_properties,
                            &self.selected_monitor_key,
                            &selected_monitor_label,
                            self.config.layout_mode,
                            &mut self.thumbs,
                            &mut actions,
                        );
                    });
            }

        // 7. Center Stage (with optional pinned 52px Bottom Playlist Dock Bar)
        CentralPanel::default()
            .frame(Frame::new().fill(p.bg).inner_margin(Margin::ZERO))
            .show(ui, |ui| {
                // Pinned 52px bottom playlist dock bar when active (`S07`)
                if self.active_playlist.playlist_id.is_some() {
                    Panel::bottom("playlist_dock_bar")
                        .exact_size(self.studio.tokens.layout.playlist_bar_height)
                        .resizable(false)
                        .frame(Frame::NONE)
                        .show(ui, |ui| {
                            show_playlist_dock_bar(
                                ui,
                                &p,
                                &self.studio,
                                lang,
                                &self.active_playlist,
                                &self.playlists,
                                &self.wallpapers,
                                &mut self.thumbs,
                                &mut actions,
                            );
                        });
                }

                match self.nav {
                    NavSection::Library => {
                        let filtered = filter_and_sort_wallpapers(&self.wallpapers, &self.query);
                        show_library_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &self.wallpapers,
                            &filtered,
                            &self.all_tags,
                            &mut self.query,
                            self.selected_wallpaper_id.as_deref(),
                            &self.monitors,
                            &self.config.assignments,
                            &self.selected_monitor_key,
                            self.config.layout_mode,
                            &mut self.thumbs,
                            &mut actions,
                        );
                    }
                    NavSection::Monitors => {
                        show_monitors_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.monitors_ui,
                            &self.monitors,
                            &self.config.assignments,
                            &self.wallpapers,
                            &self.telemetry,
                            &self.profiles,
                            &self.selected_monitor_key,
                            self.config.layout_mode,
                            &mut actions,
                        );
                    }
                    NavSection::Performance => {
                        show_performance_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.performance_ui,
                            &mut self.config.performance,
                            &self.app_rules,
                            &self.profiles,
                            &mut actions,
                        );
                    }
                    NavSection::Taskbar => {
                        show_taskbar_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.config.settings.taskbar,
                            &mut self.config.settings.taskbar_widget,
                            &self.telemetry,
                            self.daemon_status.is_online(),
                            &mut actions,
                        );
                    }
                    NavSection::Widgets => {
                        show_widgets_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.widgets_ui,
                            &mut self.config.settings.desktop_widgets,
                            &self.monitors,
                            &self.telemetry,
                            self.daemon_status.is_online(),
                            &mut actions,
                        );
                    }
                    NavSection::Playlists => {
                        show_playlists_view(
                            ui,
                            &p,
                            &self.studio,
                            lang,
                            &mut self.playlists_ui,
                            &mut self.playlists,
                            &self.wallpapers,
                            &self.selected_monitor_key,
                            &self.active_playlist,
                            &mut self.thumbs,
                            &mut actions,
                        );
                    }
                    NavSection::Settings => {
                        let disk_bytes = self.thumbs.disk_cache_bytes();
                        let gpu_slots = self.thumbs.gpu_slot_count();
                        let gpu_cap = self.thumbs.gpu_slot_cap();
                        show_settings_view(
                            ui,
                            &p,
                            &self.studio,
                            self.brand_logo.as_ref(),
                            &mut self.settings_ui,
                            &mut self.config.settings,
                            &mut self.hotkeys,
                            disk_bytes,
                            gpu_slots,
                            gpu_cap,
                            &self.telemetry.attach_strategy,
                            &mut actions,
                        );
                    }
                }
            });

        // Drawer Inspector Overlay when window width < 960px (`design-system.md` §5.2)
        if show_inspector
            && let InspectorPlacement::Drawer(drawer_w) = layout.inspector {
                let selected_wp = self
                    .selected_wallpaper_id
                    .as_deref()
                    .and_then(|id| self.wallpapers.iter().find(|w| w.id == id));
                let screen = ctx.content_rect();
                let drawer_top = self.studio.tokens.layout.toolbar_height;
                let drawer_h = (screen.height()
                    - drawer_top
                    - self.studio.tokens.layout.telemetry_strip_height)
                    .max(200.0);

                Area::new(Id::unique("inspector_drawer_overlay"))
                    .order(Order::Foreground)
                    .fixed_pos(pos2(screen.right() - drawer_w, drawer_top))
                    .show(&ctx, |ui| {
                        Frame::new()
                            .fill(p.surface)
                            .stroke(Stroke::new(self.studio.hairline(), p.border_strong))
                            .shadow(self.studio.tokens.shadow.pop_rust.to_egui_shadow())
                            .show(ui, |ui| {
                                ui.set_width(drawer_w);
                                ui.set_height(drawer_h);
                                show_inspector_panel(
                                    ui,
                                    &p,
                                    &self.studio,
                                    lang,
                                    &mut self.inspector_ui,
                                    selected_wp,
                                    &mut self.inspector_override,
                                    &mut self.inspector_properties,
                                    &self.selected_monitor_key,
                                    &selected_monitor_label,
                                    self.config.layout_mode,
                                    &mut self.thumbs,
                                    &mut actions,
                                );
                            });
                    });
            }

        // 8. Modals (`S09` Import, `S10` Onboarding, `.soraw` Widget Package Install)
        show_import_modal(&ctx, &p, &self.studio, lang, &mut self.import_modal, &mut actions);
        show_widget_package_install_modal(&ctx, &p, &self.studio, lang, &mut self.widget_pkg_modal);
        show_onboarding_modal(
            &ctx,
            &p,
            &self.studio,
            lang,
            &mut self.onboarding,
            &self.wallpapers,
            &mut self.thumbs,
            &mut actions,
        );

        // Execute queued UI actions before painting floating toast so newly triggered toasts show on the same frame
        if !actions.is_empty() {
            self.execute_actions(&ctx, actions);
        }
        self.process_widget_package_actions();

        // 9. Non-blocking Floating Bottom-Right Toast (`#003EA8` + `1px #2DB7F2` + `#EBEDFB`, 2.4s)
        self.render_floating_toast(&ctx);
    }

    fn on_exit(&mut self) {
        // Flush any final slider DB commit and tear down worker threads cleanly so process exits
        // immediately to 0.0 MB RAM / 0.0 MB VRAM.
        self.flush_debounced_sliders();
        self.thumbs.stop();
        self.ipc.stop();
    }
}

fn telemetry_kv_slot(
    ui: &mut Ui,
    p: &ThemePalette,
    width: f32,
    key: &str,
    value: &str,
    value_color: Color32,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let painter = ui.painter();
    painter.line_segment(
        [
            pos2(rect.left(), rect.top() + 3.0),
            pos2(rect.left(), rect.bottom() - 3.0),
        ],
        Stroke::new(1.0, p.border),
    );
    let key_font = egui::FontId::monospace(11.5);
    let key_txt = format!("{key} ");
    let key_galley = painter.layout_no_wrap(key_txt, key_font, p.text_muted);
    let key_w = key_galley.size().x;
    painter.galley(
        pos2(rect.left() + 8.0, rect.center().y - key_galley.size().y * 0.5),
        key_galley,
        p.text_muted,
    );
    painter.text(
        pos2(rect.left() + 8.0 + key_w, rect.center().y),
        Align2::LEFT_CENTER,
        value,
        egui::FontId::monospace(12.0),
        value_color,
    );
}

fn telemetry_slot(ui: &mut Ui, p: &ThemePalette, width: f32, text: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let painter = ui.painter();
    painter.line_segment(
        [pos2(rect.left(), rect.top() + 3.0), pos2(rect.left(), rect.bottom() - 3.0)],
        Stroke::new(1.0, p.border),
    );
    painter.text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        egui::FontId::monospace(12.0),
        color,
    );
}

fn load_inspector_data(
    db: Option<&mut LibraryDb>,
    wallpaper_id: Option<&str>,
) -> (PlaybackOverride, Vec<WallpaperProperty>) {
    let Some(wp_id) = wallpaper_id else {
        return (PlaybackOverride::default(), Vec::new());
    };
    let Some(db) = db else {
        return (PlaybackOverride::default_for(wp_id), Vec::new());
    };
    let ov = db
        .get_or_default_playback_override(wp_id)
        .unwrap_or_else(|_| PlaybackOverride::default_for(wp_id));
    let props = db.get_wallpaper_properties(wp_id).unwrap_or_default();
    (ov, props)
}

/// Lightweight Win32 display fallback so S02 Monitor Spatial Bar shows real monitor geometry even
/// when `SoraAuraDaemon` is offline.
#[cfg(windows)]
fn detect_fallback_monitors() -> Vec<MonitorInfo> {
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::core::BOOL;

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` points to `Vec<MonitorInfo>` alive for the duration of `EnumDisplayMonitors`.
        let list = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, (&raw mut info.monitorInfo)).as_bool() } {
            let rc = info.monitorInfo.rcMonitor;
            let wk = info.monitorInfo.rcWork;
            let is_primary = (info.monitorInfo.dwFlags & 1) != 0;
            let raw_name: String = info
                .szDevice
                .iter()
                .take_while(|&&c| c != 0)
                .map(|&c| char::from_u32(u32::from(c)).unwrap_or('?'))
                .collect();
            let idx = list.len();
            list.push(MonitorInfo {
                monitor_key: if raw_name.is_empty() {
                    format!("display_{idx}")
                } else {
                    raw_name.clone()
                },
                layout_key: format!("layout_{idx}_{}x{}", rc.right - rc.left, rc.bottom - rc.top),
                friendly_name: if is_primary {
                    format!("Display {} (Primary)", idx + 1)
                } else {
                    format!("Display {}", idx + 1)
                },
                x: rc.left,
                y: rc.top,
                width: (rc.right - rc.left).max(1) as u32,
                height: (rc.bottom - rc.top).max(1) as u32,
                work_x: wk.left,
                work_y: wk.top,
                work_width: (wk.right - wk.left).max(1) as u32,
                work_height: (wk.bottom - wk.top).max(1) as u32,
                dpi_scale: 1.0,
                refresh_hz: 60,
                is_primary,
                adapter_luid: None,
            });
        }
        BOOL(1)
    }

    let mut monitors: Vec<MonitorInfo> = Vec::new();
    // SAFETY: Callback receives valid pointer to stack `monitors` Vec.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&raw mut monitors) as isize),
        );
    }

    if monitors.is_empty() {
        monitors.push(MonitorInfo {
            monitor_key: "primary".to_string(),
            layout_key: "layout_0_1920x1080".to_string(),
            friendly_name: "Primary Display".to_string(),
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
        });
    }
    monitors
}

#[cfg(not(windows))]
fn detect_fallback_monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        monitor_key: "primary".to_string(),
        layout_key: "layout_0_1920x1080".to_string(),
        friendly_name: "Primary Display".to_string(),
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
    }]
}

/// Offline fallback process list when daemon is not running so `Pick Running App` remains helpful.
#[cfg(windows)]
fn enumerate_local_running_windows() -> Vec<rwe_core::ProcessSummary> {
    use std::collections::BTreeSet;
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, IsZoomed,
    };
    use windows::core::{BOOL, PWSTR};

    struct Collector {
        seen: BTreeSet<String>,
        out: Vec<rwe_core::ProcessSummary>,
    }

    unsafe extern "system" fn proc_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to `Collector` on caller's stack.
        let col = unsafe { &mut *(lparam.0 as *mut Collector) };
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return BOOL(1);
        }
        let mut title_buf = vec![0u16; (len as usize) + 1];
        let written = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
        let window_title = String::from_utf16_lossy(&title_buf[..written as usize]);

        let mut pid = 0u32;
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        if pid == 0 {
            return BOOL(1);
        }
        if let Ok(handle) =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        {
            let mut path_buf = vec![0u16; 512];
            let mut path_len = path_buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(path_buf.as_mut_ptr()),
                    &raw mut path_len,
                )
            };
            let _ = unsafe { CloseHandle(handle) };
            if ok.is_ok() {
                let full = String::from_utf16_lossy(&path_buf[..path_len as usize]);
                if let Some(exe) = std::path::Path::new(&full)
                    .file_name()
                    .and_then(|s| s.to_str())
                {
                    let lower = exe.to_ascii_lowercase();
                    if col.seen.insert(lower.clone()) {
                        col.out.push(rwe_core::ProcessSummary {
                            pid,
                            process_name: lower,
                            window_title,
                            is_fullscreen: false,
                            is_maximized: unsafe {
                                IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool()
                            },
                        });
                    }
                }
            }
        }
        BOOL(1)
    }

    let mut collector = Collector {
        seen: BTreeSet::new(),
        out: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(proc_cb), LPARAM((&raw mut collector) as isize));
    }
    collector.out.sort_by(|a, b| a.process_name.cmp(&b.process_name));
    collector.out
}

#[cfg(not(windows))]
fn enumerate_local_running_windows() -> Vec<rwe_core::ProcessSummary> {
    Vec::new()
}
