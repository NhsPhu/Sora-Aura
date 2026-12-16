//! S06 Settings view: Bilingual Language & Appearance, About & Opt-In GitHub Release Updates,
//! HKCU Autostart, Monitor ID mode, GPU preference, HDR opt-in, Thumbnail Cache, Library Folders,
//! Global Hotkeys editor, and Win10/Win11 Desktop Diagnostics.

use egui::{CornerRadius, Frame, Margin, RichText, Sense, Stroke, TextureHandle, Ui, vec2};
use rwe_core::{
    APP_VERSION, AppSettings, GpuPreference, HotkeyAction, HotkeyBinding, MonitorIdMode,
    ThemeMode, UiLanguage, UpdateCheckResult, UpdateCheckStatus, utc_now_rfc3339,
};

use crate::i18n::{UiText, hotkey_action_label_i18n};
use crate::icons::Icon;
use crate::logic::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, format_bytes, format_hotkey, vk_label,
};
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::widgets::{
    danger_button, hairline_divider, icon_button, mono_kv_row, paint_sora_aura_logo,
    primary_button, secondary_button, section_heading, segmented_control, status_pill,
    studio_card, studio_page_header, toggle_switch, with_token_alpha,
};

#[derive(Debug)]
pub struct SettingsUiState {
    pub new_hotkey_action: HotkeyAction,
    pub mod_ctrl: bool,
    pub mod_alt: bool,
    pub mod_shift: bool,
    pub mod_win: bool,
    pub new_vk: u32,
    pub hotkey_conflicts: Vec<String>,
    pub update_checking: bool,
    pub update_result: Option<UpdateCheckResult>,
}

impl Default for SettingsUiState {
    fn default() -> Self {
        Self {
            new_hotkey_action: HotkeyAction::TogglePause,
            mod_ctrl: true,
            mod_alt: true,
            mod_shift: false,
            mod_win: false,
            new_vk: b'P' as u32,
            hotkey_conflicts: Vec::new(),
            update_checking: false,
            update_result: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_settings_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    brand_logo: Option<&TextureHandle>,
    state: &mut SettingsUiState,
    settings: &mut AppSettings,
    hotkeys: &mut Vec<HotkeyBinding>,
    disk_cache_bytes: u64,
    gpu_slot_count: usize,
    gpu_slot_cap: usize,
    attach_strategy: &str,
    actions: &mut Vec<ViewAction>,
) {
    let mut settings_changed = false;
    let mut hotkeys_changed = false;
    let lang = settings.ui_language;
    let t = UiText::for_lang(lang);

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 14.0;

                studio_page_header(ui, p, t.set_page_title, t.set_page_subtitle, |ui| {
                    status_pill(
                        ui,
                        studio,
                        Icon::Sparkles,
                        &format!("Sora Aura v{APP_VERSION}"),
                        p.accent_subtle,
                        p.on_accent_subtle,
                    );
                });

                // ============================================================
                // 1. Language & Appearance
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_lang_appearance);

                    // Instant 0-restart Bilingual Language Selector
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_language_label)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.set_language_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if segmented_control(
                                ui,
                                p,
                                studio,
                                &mut settings.ui_language,
                                &[
                                    (UiLanguage::Vietnamese, "Tiếng Việt", Some(Icon::Globe)),
                                    (UiLanguage::English, "English", None),
                                ],
                            ) {
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    // Dark / Light / Follow Windows Theme
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.set_theme_label)
                                .size(13.5)
                                .strong()
                                .color(p.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if segmented_control(
                                ui,
                                p,
                                studio,
                                &mut settings.ui_theme,
                                &[
                                    (ThemeMode::Dark, t.set_theme_dark, None),
                                    (ThemeMode::Light, t.set_theme_light, None),
                                    (ThemeMode::System, t.set_theme_system, None),
                                ],
                            ) {
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_sync_accent_title)
                                    .size(13.0)
                                    .color(p.text_secondary),
                            );
                            ui.label(
                                RichText::new(t.set_sync_accent_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.sync_windows_accent,
                                "Toggle: Sync Windows Accent Color",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });
                });

                // ============================================================
                // 2. About & Opt-In GitHub Release Updates
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_about_updates);

                    // Brand Identity Banner Row
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (emblem_r, _) =
                            ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                        paint_sora_aura_logo(
                            ui.painter(),
                            emblem_r,
                            p,
                            brand_logo,
                            CornerRadius::same(8),
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Sora Aura")
                                        .size(16.0)
                                        .strong()
                                        .color(p.text),
                                );
                                status_pill(
                                    ui,
                                    studio,
                                    Icon::CheckCircle,
                                    &format!("v{APP_VERSION}"),
                                    p.accent_subtle,
                                    p.on_accent_subtle,
                                );
                            });
                            ui.label(
                                RichText::new("Pure Rust · Win32 / DX12 / Direct2D · MIT / Apache-2.0")
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                    });

                    mono_kv_row(ui, p, t.set_current_version, &format!("v{APP_VERSION}"));
                    mono_kv_row(ui, p, t.set_architecture, "Pure Rust · Win32 / DX12 / D2D1");
                    mono_kv_row(ui, p, t.set_license, "MIT / Apache-2.0");
                    mono_kv_row(
                        ui,
                        p,
                        t.set_attach_strategy,
                        if attach_strategy.is_empty() {
                            t.nav_daemon_offline
                        } else {
                            attach_strategy
                        },
                    );

                    hairline_divider(ui, p);

                    // Auto-check updates on launch toggle (default ON)
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_auto_check_updates_title)
                                    .size(13.0)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.set_auto_check_updates_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.auto_check_updates,
                                "Toggle: Auto-check updates on launch",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });

                    // Configurable GitHub repository slug + Check for Updates CTA
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            RichText::new(t.set_update_repo_label)
                                .size(13.0)
                                .strong()
                                .color(p.text),
                        );
                        let repo_resp = ui
                            .add(
                                egui::TextEdit::singleline(&mut settings.update_repo_slug)
                                    .desired_width(240.0)
                                    .hint_text(t.set_update_repo_hint),
                            )
                            .accessible_name("GitHub Releases repository slug");
                        if repo_resp.lost_focus() {
                            settings_changed = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn_label = if state.update_checking {
                                t.set_checking_updates
                            } else {
                                t.set_check_updates
                            };
                            let btn_icon = if state.update_checking {
                                Icon::Refresh
                            } else {
                                Icon::Download
                            };
                            ui.add_enabled_ui(!state.update_checking, |ui| {
                                if primary_button(ui, p, studio, btn_label, Some(btn_icon))
                                    .accessible_name(t.set_check_updates)
                                    .clicked()
                                {
                                    settings_changed = true;
                                    actions.push(ViewAction::CheckForUpdates);
                                }
                            });
                        });
                    });

                    ui.label(
                        RichText::new(if settings.auto_check_updates {
                            t.set_update_auto_note
                        } else {
                            t.set_update_opt_in_note
                        })
                        .size(11.5)
                        .color(p.text_muted),
                    );

                    // Live Update Status Banner
                    if state.update_checking {
                        status_pill(
                            ui,
                            studio,
                            Icon::Refresh,
                            t.set_checking_updates,
                            p.info_subtle,
                            p.on_info_subtle,
                        );
                    } else if let Some(ref res) = state.update_result {
                        render_update_status_banner(ui, p, studio, t, res, actions);
                    }
                });

                // ============================================================
                // 3. Startup, Tray & 0-MB Close Model
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_startup);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_autostart_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.set_autostart_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.autostart_enabled,
                                "Toggle: Start with Windows",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_minimized_title)
                                    .size(13.0)
                                    .color(p.text_secondary),
                            );
                            ui.label(
                                RichText::new(t.set_minimized_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.launch_minimized,
                                "Toggle: Launch minimized to System Tray",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_safemode_title)
                                    .size(13.0)
                                    .color(p.text_secondary),
                            );
                            ui.label(
                                RichText::new(t.set_safemode_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.safe_mode_recovery,
                                "Toggle: Safe Mode Crash Recovery",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });
                });

                // ============================================================
                // 4. Multi-Monitor Identity & Graphics / GPU
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_graphics);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_mon_id_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.set_mon_id_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if segmented_control(
                                ui,
                                p,
                                studio,
                                &mut settings.monitor_id_mode,
                                &[
                                    (MonitorIdMode::DevicePath, t.set_mon_id_device, None),
                                    (MonitorIdMode::Layout, t.set_mon_id_layout, None),
                                ],
                            ) {
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    let mut gpu_choice = match settings.gpu_preference {
                        GpuPreference::HighPerformance => 1u8,
                        GpuPreference::AutoLowPower | GpuPreference::AdapterLuid(_) => 0u8,
                    };
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_gpu_pref_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.set_gpu_pref_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if segmented_control(
                                ui,
                                p,
                                studio,
                                &mut gpu_choice,
                                &[
                                    (0u8, t.set_gpu_low_power, None),
                                    (1u8, t.set_gpu_high_perf, None),
                                ],
                            ) {
                                settings.gpu_preference = if gpu_choice == 1 {
                                    GpuPreference::HighPerformance
                                } else {
                                    GpuPreference::AutoLowPower
                                };
                                settings_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.set_hdr_title)
                                    .size(13.0)
                                    .color(p.text_secondary),
                            );
                            ui.label(
                                RichText::new(t.set_hdr_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut settings.hdr_opt_in,
                                "Toggle: HDR10 Swapchain Opt-In",
                            )
                            .changed()
                            {
                                settings_changed = true;
                            }
                        });
                    });
                });

                // ============================================================
                // 5. Thumbnail Cache & Library Storage
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_cache);

                    mono_kv_row(
                        ui,
                        p,
                        t.set_disk_cache_used,
                        &format!(
                            "{} / {} MB",
                            format_bytes(disk_cache_bytes),
                            settings.thumbnail_cache_max_mb
                        ),
                    );
                    mono_kv_row(
                        ui,
                        p,
                        t.set_gpu_lru_slots,
                        &format!("{gpu_slot_count} / {gpu_slot_cap} (< 25 MB VRAM)"),
                    );

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.set_disk_cache_cap)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        let mut cap_mb = settings.thumbnail_cache_max_mb;
                        if ui
                            .add(egui::Slider::new(&mut cap_mb, 64..=1024).suffix(" MB"))
                            .accessible_name("Disk Cache Cap (MB)")
                            .changed()
                        {
                            settings.thumbnail_cache_max_mb = cap_mb;
                            settings_changed = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if danger_button(ui, p, studio, t.set_clear_cache, Some(Icon::Trash))
                                .clicked()
                            {
                                actions.push(ViewAction::ClearThumbCache);
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.set_watched_folders)
                                .size(13.0)
                                .strong()
                                .color(p.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                p,
                                studio,
                                t.set_add_folder,
                                Some(Icon::Folder),
                            )
                            .clicked()
                                && let Some(dir) = rfd::FileDialog::new().pick_folder()
                            {
                                let s = dir.to_string_lossy().into_owned();
                                if !settings.library_dirs.contains(&s) {
                                    settings.library_dirs.push(s);
                                    settings_changed = true;
                                }
                            }
                        });
                    });

                    let mut remove_dir_idx: Option<usize> = None;
                    for (idx, dir) in settings.library_dirs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(dir)
                                    .monospace()
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_button(
                                    ui,
                                    p,
                                    studio,
                                    Icon::Trash,
                                    false,
                                    26.0,
                                    &format!("Remove folder {}", idx + 1),
                                )
                                .clicked()
                                {
                                    remove_dir_idx = Some(idx);
                                }
                            });
                        });
                    }
                    if let Some(i) = remove_dir_idx {
                        settings.library_dirs.remove(i);
                        settings_changed = true;
                    }
                });

                // ============================================================
                // 6. Global Hotkeys Editor
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_hotkeys);

                    if !state.hotkey_conflicts.is_empty() {
                        for conflict in &state.hotkey_conflicts {
                            status_pill(
                                ui,
                                studio,
                                Icon::AlertTriangle,
                                conflict,
                                p.warning_subtle,
                                p.on_warning_subtle,
                            );
                        }
                    }

                    // Add hotkey row
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt("hotkey_action_combo")
                            .width(180.0)
                            .selected_text(hotkey_action_label_i18n(state.new_hotkey_action, lang))
                            .show_ui(ui, |ui| {
                                for act in [
                                    HotkeyAction::TogglePause,
                                    HotkeyAction::ToggleMute,
                                    HotkeyAction::NextWallpaper,
                                    HotkeyAction::ToggleDesktopIcons,
                                    HotkeyAction::LoadProfile,
                                ] {
                                    ui.selectable_value(
                                        &mut state.new_hotkey_action,
                                        act,
                                        hotkey_action_label_i18n(act, lang),
                                    );
                                }
                            })
                            .response
                            .accessible_name("Hotkey action");

                        ui.checkbox(&mut state.mod_ctrl, "Ctrl");
                        ui.checkbox(&mut state.mod_alt, "Alt");
                        ui.checkbox(&mut state.mod_shift, "Shift");
                        ui.checkbox(&mut state.mod_win, "Win");

                        egui::ComboBox::from_id_salt("hotkey_vk_combo")
                            .width(72.0)
                            .selected_text(vk_label(state.new_vk))
                            .show_ui(ui, |ui| {
                                for vk in [
                                    b'P' as u32,
                                    b'M' as u32,
                                    b'N' as u32,
                                    b'D' as u32,
                                    b'W' as u32,
                                    0x70,
                                    0x71,
                                    0x72,
                                    0x73,
                                    0x78,
                                    0x79,
                                    0x20,
                                ] {
                                    ui.selectable_value(&mut state.new_vk, vk, vk_label(vk));
                                }
                            })
                            .response
                            .accessible_name("Hotkey key");

                        if primary_button(ui, p, studio, t.set_add_hotkey, Some(Icon::Plus))
                            .clicked()
                        {
                            let mut mask = 0u32;
                            if state.mod_ctrl {
                                mask |= MOD_CONTROL;
                            }
                            if state.mod_alt {
                                mask |= MOD_ALT;
                            }
                            if state.mod_shift {
                                mask |= MOD_SHIFT;
                            }
                            if state.mod_win {
                                mask |= MOD_WIN;
                            }
                            let now = utc_now_rfc3339();
                            hotkeys.push(HotkeyBinding {
                                id: uuid::Uuid::new_v4().to_string(),
                                action: state.new_hotkey_action,
                                modifiers_mask: mask,
                                virtual_key: state.new_vk,
                                target_id: None,
                                enabled: true,
                                created_at: now.clone(),
                                updated_at: now,
                            });
                            hotkeys_changed = true;
                        }
                    });

                    let mut remove_hk_idx: Option<usize> = None;
                    for (idx, hk) in hotkeys.iter_mut().enumerate() {
                        Frame::new()
                            .fill(p.surface_elevated)
                            .stroke(Stroke::new(studio.hairline(), p.border))
                            .corner_radius(studio.radius_sm())
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(hotkey_action_label_i18n(hk.action, lang))
                                            .size(13.0)
                                            .color(p.text),
                                    );
                                    ui.label(
                                        RichText::new(format_hotkey(hk))
                                            .monospace()
                                            .size(12.5)
                                            .color(p.accent_text),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let hk_label = format!(
                                                "{} ({})",
                                                hotkey_action_label_i18n(hk.action, lang),
                                                format_hotkey(hk)
                                            );
                                            if icon_button(
                                                ui,
                                                p,
                                                studio,
                                                Icon::Trash,
                                                false,
                                                26.0,
                                                &format!("Delete hotkey {hk_label}"),
                                            )
                                            .clicked()
                                            {
                                                remove_hk_idx = Some(idx);
                                            }
                                            if toggle_switch(
                                                ui,
                                                p,
                                                &mut hk.enabled,
                                                &format!("Toggle: Hotkey {hk_label}"),
                                            )
                                            .changed()
                                            {
                                                hk.updated_at = utc_now_rfc3339();
                                                hotkeys_changed = true;
                                            }
                                        },
                                    );
                                });
                            });
                    }
                    if let Some(i) = remove_hk_idx {
                        hotkeys.remove(i);
                        hotkeys_changed = true;
                    }
                });

                // ============================================================
                // 7. Windows 10/11 Desktop Recovery & Diagnostics
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.set_sec_diagnostics);

                    ui.horizontal_wrapped(|ui| {
                        if primary_button(
                            ui,
                            p,
                            studio,
                            t.btn_reload_attachment,
                            Some(Icon::Refresh),
                        )
                        .clicked()
                        {
                            actions.push(ViewAction::ReloadDesktopAttachment);
                        }
                        if secondary_button(ui, p, studio, t.set_open_logs, Some(Icon::Folder))
                            .clicked()
                        {
                            actions.push(ViewAction::OpenLogsFolder);
                        }
                        if secondary_button(
                            ui,
                            p,
                            studio,
                            t.set_run_onboarding,
                            Some(Icon::Sliders),
                        )
                        .clicked()
                        {
                            actions.push(ViewAction::ReopenOnboarding);
                        }
                    });
                });

                ui.add_space(16.0);
            });
        });

    if settings_changed || hotkeys_changed {
        actions.push(ViewAction::UpdateSettings {
            settings: settings.clone(),
            hotkeys: if hotkeys_changed {
                Some(hotkeys.clone())
            } else {
                None
            },
        });
    }
}

fn render_update_status_banner(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    t: &UiText,
    res: &UpdateCheckResult,
    actions: &mut Vec<ViewAction>,
) {
    match res.status {
        UpdateCheckStatus::UpToDate => {
            Frame::new()
                .fill(p.success_subtle)
                .stroke(Stroke::new(studio.hairline(), with_token_alpha(p.success, 140)))
                .corner_radius(studio.radius_md())
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            studio,
                            Icon::CheckCircle,
                            t.set_up_to_date,
                            p.success_subtle,
                            p.on_success_subtle,
                        );
                        ui.label(
                            RichText::new(&res.message)
                                .size(12.5)
                                .color(p.on_success_subtle),
                        );
                    });
                });
        }
        UpdateCheckStatus::UpdateAvailable => {
            let latest = res.latest_version.as_deref().unwrap_or("new");
            Frame::new()
                .fill(p.accent_subtle)
                .stroke(Stroke::new(1.5, p.accent_sky))
                .corner_radius(studio.radius_md())
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            studio,
                            Icon::Download,
                            &format!("{}: v{latest}", t.set_update_available),
                            p.info_subtle,
                            p.on_info_subtle,
                        );
                        if let Some(ref name) = res.release_name {
                            ui.label(RichText::new(name).size(13.5).strong().color(p.text));
                        }
                        if let Some(ref url) = res.html_url {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if primary_button(
                                    ui,
                                    p,
                                    studio,
                                    t.set_open_release_page,
                                    Some(Icon::ExternalLink),
                                )
                                .clicked()
                                {
                                    actions.push(ViewAction::OpenUrl(url.clone()));
                                }
                            });
                        }
                    });
                    if let Some(ref notes) = res.release_notes {
                        ui.label(RichText::new(notes).size(12.0).color(p.text_secondary));
                    }
                });
        }
        UpdateCheckStatus::NotConfigured => {
            Frame::new()
                .fill(p.surface_elevated)
                .stroke(Stroke::new(studio.hairline(), p.border_strong))
                .corner_radius(studio.radius_md())
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            studio,
                            Icon::AlertTriangle,
                            t.set_update_not_configured,
                            p.warning_subtle,
                            p.on_warning_subtle,
                        );
                        ui.label(RichText::new(&res.message).size(12.0).color(p.text_secondary));
                    });
                });
        }
        UpdateCheckStatus::Error => {
            Frame::new()
                .fill(p.danger_subtle)
                .stroke(Stroke::new(studio.hairline(), p.danger))
                .corner_radius(studio.radius_md())
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        status_pill(
                            ui,
                            studio,
                            Icon::ErrorCircle,
                            t.set_update_error,
                            p.danger_subtle,
                            p.on_danger_subtle,
                        );
                        ui.label(
                            RichText::new(&res.message)
                                .size(12.0)
                                .color(p.on_danger_subtle),
                        );
                    });
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use egui::{Rect, pos2, vec2};

    use super::*;

    #[test]
    fn settings_view_about_updates_and_accesskit_hygiene_in_vi_and_en() {
        let studio = StudioTheme::load_embedded().expect("embedded tokens.json");
        let palette = studio.dark;

        let update_states: [Option<UpdateCheckResult>; 4] = [
            None,
            Some(UpdateCheckResult {
                status: UpdateCheckStatus::UpToDate,
                current_version: APP_VERSION.to_string(),
                latest_version: Some(APP_VERSION.to_string()),
                message: "Up to date".to_string(),
                ..Default::default()
            }),
            Some(UpdateCheckResult {
                status: UpdateCheckStatus::UpdateAvailable,
                current_version: APP_VERSION.to_string(),
                latest_version: Some("1.1.0".to_string()),
                release_name: Some("Sora Aura v1.1.0".to_string()),
                release_notes: Some("Faster transitions & new editorial shaders.".to_string()),
                html_url: Some("https://github.com/sora-aura/sora-aura/releases/tag/v1.1.0".to_string()),
                published_at: Some("2026-12-20T00:00:00Z".to_string()),
                message: "Update available".to_string(),
            }),
            Some(UpdateCheckResult {
                status: UpdateCheckStatus::NotConfigured,
                current_version: APP_VERSION.to_string(),
                message: "Configure owner/repo".to_string(),
                ..Default::default()
            }),
        ];

        for lang in UiLanguage::ALL {
            let t = UiText::for_lang(lang);
            for result in &update_states {
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let brand_logo = crate::widgets::load_sora_aura_logo_texture(&ctx);

                let mut state = SettingsUiState {
                    update_result: result.clone(),
                    ..Default::default()
                };
                let mut settings = AppSettings {
                    ui_language: lang,
                    update_repo_slug: "sora-aura/sora-aura".to_string(),
                    ..Default::default()
                };
                let mut hotkeys = Vec::new();
                let mut actions = Vec::new();
                let mut last_out = None;

                for frame_idx in 0..3 {
                    let raw = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 950.0))),
                        time: Some(frame_idx as f64 * 0.5),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(raw, |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            show_settings_view(
                                ui,
                                &palette,
                                &studio,
                                brand_logo.as_ref(),
                                &mut state,
                                &mut settings,
                                &mut hotkeys,
                                12 * 1024 * 1024,
                                8,
                                80,
                                "win11_raised_desktop",
                                &mut actions,
                            );
                        });
                    });
                    out.textures_delta.clear();
                    last_out = Some(out);
                }

                let full_output = last_out.expect("rendered frame");
                for vp in full_output.viewport_output.values() {
                    assert!(
                        vp.repaint_delay >= std::time::Duration::from_secs(1),
                        "settings view must stay 0 FPS idle in {lang:?}"
                    );
                }

                let update = full_output
                    .platform_output
                    .accesskit_update
                    .expect("accesskit update");
                let mut seen: HashSet<(egui::accesskit::Role, String)> = HashSet::new();
                let mut found_check_btn = false;
                let mut found_vi_btn = false;
                let mut found_en_btn = false;
                let mut found_open_release = false;

                for (_id, node) in &update.nodes {
                    let role = node.role();
                    assert_ne!(role, egui::accesskit::Role::Unknown);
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
                        assert!(!label.is_empty(), "unnamed interactive control ({role:?})");
                        if role == egui::accesskit::Role::Button {
                            if label == t.set_check_updates {
                                found_check_btn = true;
                            }
                            if label == "Tiếng Việt" {
                                found_vi_btn = true;
                            }
                            if label == "English" {
                                found_en_btn = true;
                            }
                            if label == t.set_open_release_page {
                                found_open_release = true;
                            }
                        }
                        assert!(
                            seen.insert((role, label.clone())),
                            "duplicate control ({role:?}, {label:?}) in Settings ({lang:?})"
                        );
                    }
                }

                assert!(found_check_btn, "missing Check for Updates button in {lang:?}");
                assert!(found_vi_btn && found_en_btn, "missing bilingual language buttons");
                if result
                    .as_ref()
                    .is_some_and(|r| r.status == UpdateCheckStatus::UpdateAvailable)
                {
                    assert!(found_open_release, "missing Open Release Page button in {lang:?}");
                }
            }
        }
    }
}
