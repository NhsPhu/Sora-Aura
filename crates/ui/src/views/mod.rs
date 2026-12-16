//! Obsidian Studio views (`S01`–`S07`, `S09`, `S10`) and shared UI action queue.

pub mod import_modal;
pub mod inspector;
pub mod library;
pub mod monitors;
pub mod onboarding;
pub mod performance;
pub mod playlists;
pub mod settings;
pub mod taskbar;
pub mod widgets;

use std::path::PathBuf;

use rwe_core::ipc::{ImportMode, MonitorTarget, PlaybackCommand, PlaylistAction};
use rwe_core::{
    AppRule, AppSettings, DesktopMediaAction, DesktopTimerAction, DesktopWidgetsSettings,
    HotkeyBinding, LayoutMode, PerformanceRules, PlaybackOverride, Playlist, TaskbarSettings,
    TaskbarWidgetSettings,
};

/// Declarative action emitted by studio views and executed cleanly by `StudioApp`.
#[derive(Debug, Clone)]
pub enum ViewAction {
    SelectMonitor(String),
    SetLayoutMode(LayoutMode),
    IdentifyMonitors,
    SaveDisplayProfile(String),
    ApplyDisplayProfile(String),
    DeleteDisplayProfile(String),

    SelectWallpaper(String),
    CloseInspector,
    ApplyWallpaper {
        target: MonitorTarget,
        wallpaper_id: String,
        layout_mode: Option<LayoutMode>,
    },
    ClearMonitor(MonitorTarget),
    ToggleFavorite(String),
    DeleteWallpaper(String),
    RelocateWallpaper {
        wallpaper_id: String,
        new_path: PathBuf,
    },
    ResetLibraryFilters,
    LoadBundledShaders,
    OpenImportModal,

    UpdatePlaybackOverride {
        wallpaper_id: String,
        override_cfg: PlaybackOverride,
        release_commit: bool,
    },
    UpdateWallpaperProperty {
        wallpaper_id: String,
        prop_key: String,
        value: serde_json::Value,
        release_commit: bool,
    },
    ResetWallpaperDefaults(String),

    UpdatePerformanceRules(PerformanceRules),
    UpsertAppRule(AppRule),
    DeleteAppRule(String),
    UndoDeleteAppRule,
    FetchRunningProcesses,

    UpsertPlaylist(Playlist),
    DeletePlaylist(String),
    PlaylistControl {
        monitor_key: String,
        action: PlaylistAction,
    },

    UpdateSettings {
        settings: AppSettings,
        hotkeys: Option<Vec<HotkeyBinding>>,
    },
    UpdateTaskbar {
        taskbar: Option<TaskbarSettings>,
        widget: Option<TaskbarWidgetSettings>,
        toast: Option<String>,
        throttled: bool,
        release_commit: bool,
    },
    UpdateDesktopWidgets {
        config: DesktopWidgetsSettings,
        toast: Option<String>,
        throttled: bool,
        release_commit: bool,
    },
    SearchWeatherCity(String),
    RefreshWeatherNow,
    TimerControl(DesktopTimerAction),
    MediaControl(DesktopMediaAction),
    ResetDesktopWidgetLayout,
    ClearThumbCache,
    ReloadDesktopAttachment,
    OpenLogsFolder,
    ReopenOnboarding,
    CheckForUpdates,
    OpenUrl(String),

    ExecuteImport {
        paths: Vec<PathBuf>,
        mode: ImportMode,
    },
    CompleteOnboarding {
        rules: PerformanceRules,
        starter_wallpaper_id: Option<String>,
        autostart: bool,
    },

    GlobalPlayback(PlaybackCommand),
    StartDaemon,
    ReconnectDaemon,
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use egui::{Rect, pos2, vec2};
    use rwe_core::{
        ActivePlaylistState, AppSettings, CompatStatus, DaemonTelemetry, DesktopWidgetsSettings,
        ImportSource, LayoutMode, LibraryQuery, MonitorInfo, PerformanceRules, PlaybackOverride,
        Playlist, TaskbarSettings, TaskbarWidgetSettings, ThumbCache, UiLanguage, Wallpaper,
        WallpaperKind,
    };

    use crate::i18n::UiText;
    use crate::theme::StudioTheme;
    use crate::thumb_loader::ThumbnailManager;

    use super::*;

    fn assert_accesskit_and_zero_idle(
        view_name: &str,
        lang: UiLanguage,
        full_output: &egui::FullOutput,
    ) -> HashSet<(egui::accesskit::Role, String)> {
        for vp in full_output.viewport_output.values() {
            assert!(
                vp.repaint_delay >= std::time::Duration::from_secs(1),
                "{view_name} ({lang:?}) must stay 0 FPS when idle (got {:?})",
                vp.repaint_delay
            );
        }
        let update = full_output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accesskit update");
        let mut seen = HashSet::new();
        for (_id, node) in &update.nodes {
            let role = node.role();
            assert_ne!(
                role,
                egui::accesskit::Role::Unknown,
                "zero Role::Unknown allowed in {view_name} ({lang:?})"
            );
            let interactive = matches!(
                role,
                egui::accesskit::Role::Button
                    | egui::accesskit::Role::CheckBox
                    | egui::accesskit::Role::Slider
                    | egui::accesskit::Role::ComboBox
                    | egui::accesskit::Role::TextInput
            );
            if interactive {
                let label = node.label().unwrap_or_default().trim().to_string();
                assert!(
                    !label.is_empty(),
                    "unnamed interactive control ({role:?}) in {view_name} ({lang:?})"
                );
                assert!(
                    seen.insert((role, label.clone())),
                    "duplicate interactive control ({role:?}, {label:?}) in {view_name} ({lang:?})"
                );
            }
        }
        seen
    }

    #[test]
    fn all_7_views_pass_accesskit_hygiene_and_zero_idle_repaint_in_vi_and_en() {
        let studio = StudioTheme::load_embedded().expect("embedded tokens.json");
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
        let sample_wp = Wallpaper {
            id: "wp-sample-1".into(),
            title: "Obsidian Aurora".into(),
            kind: WallpaperKind::WgslShader,
            source_path: "C:/wp/aurora".into(),
            entry_file: "C:/wp/aurora/main.wgsl".into(),
            preview_path: None,
            thumbnail_cache_key: None,
            width: 1920,
            height: 1080,
            fps: Some(60.0),
            duration_ms: None,
            file_size_bytes: 8192,
            has_audio: false,
            supports_audio_fft: true,
            is_favorite: true,
            import_source: ImportSource::Bundled,
            compat_status: CompatStatus::Supported,
            compat_note: None,
            we_workshop_id: None,
            is_missing: false,
            tags: vec!["shader".into(), "dark".into()],
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            last_used_at: None,
        };
        let wallpapers = vec![sample_wp.clone()];
        let all_tags = vec![("shader".to_string(), 1usize)];
        let assignments = BTreeMap::new();
        let telemetry = DaemonTelemetry::default();
        let profiles = Vec::new();
        let app_rules = Vec::new();
        let active_pl = ActivePlaylistState::default();

        for lang in UiLanguage::ALL {
            let t = UiText::for_lang(lang);

            // 1. Library + Inspector
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let cache = ThumbCache::new(
                    std::env::temp_dir().join("rwe_test_thumbs_all7"),
                    32 * 1024 * 1024,
                );
                let mut thumbs =
                    ThumbnailManager::new(ctx.clone(), cache, 1.0, studio.tokens.gpu_budget);
                thumbs.stop();
                let mut query = LibraryQuery::default();
                let mut insp_state = inspector::InspectorUiState::default();
                let mut ov = PlaybackOverride::default_for(&sample_wp.id);
                let mut props = Vec::new();
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..4 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 860.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::Panel::right("insp_test").exact_size(320.0).show(ui, |ui| {
                            inspector::show_inspector_panel(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut insp_state,
                                Some(&sample_wp),
                                &mut ov,
                                &mut props,
                                "DISPLAY1",
                                "Monitor #1",
                                LayoutMode::PerDisplay,
                                &mut thumbs,
                                &mut actions,
                            );
                        });
                        egui::CentralPanel::default().show(ui, |ui| {
                            library::show_library_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &wallpapers,
                                &[0],
                                &all_tags,
                                &mut query,
                                Some(&sample_wp.id),
                                &monitors,
                                &assignments,
                                "DISPLAY1",
                                LayoutMode::PerDisplay,
                                &mut thumbs,
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                thumbs.stop();
                assert_accesskit_and_zero_idle("Library+Inspector", lang, last.as_ref().unwrap());
            }

            // 2. Monitors
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let mut state = monitors::MonitorsUiState::default();
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            monitors::show_monitors_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut state,
                                &monitors,
                                &assignments,
                                &wallpapers,
                                &telemetry,
                                &profiles,
                                "DISPLAY1",
                                LayoutMode::PerDisplay,
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                assert_accesskit_and_zero_idle("Monitors", lang, last.as_ref().unwrap());
            }

            // 3. Performance
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let mut state = performance::PerformanceUiState::default();
                let mut rules = PerformanceRules::default();
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            performance::show_performance_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut state,
                                &mut rules,
                                &app_rules,
                                &profiles,
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                assert_accesskit_and_zero_idle("Performance", lang, last.as_ref().unwrap());
            }

            // 4. Taskbar
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let mut tb = TaskbarSettings::default();
                let mut tbw = TaskbarWidgetSettings::default();
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            taskbar::show_taskbar_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut tb,
                                &mut tbw,
                                &telemetry,
                                true,
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                assert_accesskit_and_zero_idle("Taskbar", lang, last.as_ref().unwrap());
            }

            // 5. Desktop Widgets (verifies localized Lock Layout button is present!)
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let mut state = widgets::WidgetsUiState::default();
                let mut dw = DesktopWidgetsSettings::default();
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
                            widgets::show_widgets_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut state,
                                &mut dw,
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
                let controls =
                    assert_accesskit_and_zero_idle("Widgets", lang, last.as_ref().unwrap());
                assert!(
                    controls.contains(&(egui::accesskit::Role::Button, t.dw_lock_layout.to_string())),
                    "missing localized Lock Layout button `{}` in {lang:?}",
                    t.dw_lock_layout
                );
            }

            // 6. Playlists
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let cache = ThumbCache::new(
                    std::env::temp_dir().join("rwe_test_thumbs_pl"),
                    32 * 1024 * 1024,
                );
                let mut thumbs =
                    ThumbnailManager::new(ctx.clone(), cache, 1.0, studio.tokens.gpu_budget);
                thumbs.stop();
                let mut state = playlists::PlaylistsUiState::default();
                let mut pls = vec![Playlist::default()];
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..4 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 900.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            playlists::show_playlists_view(
                                ui,
                                &palette,
                                &studio,
                                lang,
                                &mut state,
                                &mut pls,
                                &wallpapers,
                                "DISPLAY1",
                                &active_pl,
                                &mut thumbs,
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                thumbs.stop();
                assert_accesskit_and_zero_idle("Playlists", lang, last.as_ref().unwrap());
            }

            // 7. Settings
            {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let brand_logo = crate::widgets::load_sora_aura_logo_texture(&ctx);
                let mut state = settings::SettingsUiState::default();
                let mut cfg = AppSettings {
                    ui_language: lang,
                    ..Default::default()
                };
                let mut hotkeys = Vec::new();
                let mut actions = Vec::new();
                let mut last = None;
                for i in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 950.0))),
                        time: Some(i as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            settings::show_settings_view(
                                ui,
                                &palette,
                                &studio,
                                brand_logo.as_ref(),
                                &mut state,
                                &mut cfg,
                                &mut hotkeys,
                                0,
                                0,
                                80,
                                "win11_raised_desktop",
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last = Some(out);
                }
                assert_accesskit_and_zero_idle("Settings", lang, last.as_ref().unwrap());
            }
        }
    }
}
