//! S07 Playlist Manager (CRUD, WCAG 2.5.7 Move Up/Down queue reorder, Trigger Modes, Interval,
//! Sequential/Random, Transport) + Pinned `52px` Bottom Playlist Dock Bar.

use egui::{Color32, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use rwe_core::ipc::PlaylistAction;
use rwe_core::{
    ActivePlaylistState, Playlist, PlaylistEntry, PlaylistOrderMode, PlaylistTriggerMode,
    TransitionMode, UiLanguage, Wallpaper, utc_now_rfc3339,
};

use crate::i18n::{UiText, playlist_order_label_i18n, playlist_trigger_label_i18n};
use crate::icons::{Icon, paint_icon};
use crate::logic::{format_countdown, format_count};
use crate::theme::{StudioTheme, ThemePalette};
use crate::thumb_loader::ThumbnailManager;
use crate::views::ViewAction;
use crate::widgets::{
    danger_button, hairline_divider, icon_button, paint_type_badge, primary_button,
    secondary_button, section_heading, segmented_control, status_pill, studio_card,
    studio_page_header, toggle_switch,
};

#[derive(Debug, Default)]
pub struct PlaylistsUiState {
    pub selected_playlist_id: Option<String>,
    pub new_playlist_name: String,
    pub add_wallpaper_id: Option<String>,
}

/// Renders the `S07` Playlists view.
#[allow(clippy::too_many_arguments)]
pub fn show_playlists_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut PlaylistsUiState,
    playlists: &mut [Playlist],
    wallpapers: &[Wallpaper],
    selected_monitor_key: &str,
    active_playlist: &ActivePlaylistState,
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    if state.selected_playlist_id.is_none() {
        state.selected_playlist_id = playlists.first().map(|pl| pl.id.clone());
    }
    if state.add_wallpaper_id.is_none() {
        state.add_wallpaper_id = wallpapers.first().map(|w| w.id.clone());
    }

    Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
        studio_page_header(ui, p, t.pl_page_title, t.pl_page_subtitle, |_| {});
        ui.add_space(10.0);

        ui.columns(2, |cols| {
            // Left column: Playlist List + Create New
            cols[0].vertical(|ui| {
                studio_card(ui, p, studio, 14, |ui| {
                    section_heading(ui, p, t.pl_sec_saved);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut state.new_playlist_name)
                                .desired_width((ui.available_width() - 98.0).max(110.0))
                                .hint_text(t.pl_name_hint),
                        )
                        .accessible_name("New playlist name");
                        if primary_button(ui, p, studio, t.pl_create, Some(Icon::Plus)).clicked()
                            && !state.new_playlist_name.trim().is_empty()
                        {
                            let pl = Playlist {
                                name: state.new_playlist_name.trim().to_string(),
                                ..Default::default()
                            };
                            state.new_playlist_name.clear();
                            state.selected_playlist_id = Some(pl.id.clone());
                            actions.push(ViewAction::UpsertPlaylist(pl));
                        }
                    });
                    ui.add_space(10.0);

                    if playlists.is_empty() {
                        ui.label(
                            RichText::new(t.pl_empty_list)
                                .size(12.5)
                                .color(p.text_muted),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("playlist_list_scroll")
                            .max_height(460.0)
                            .show(ui, |ui| {
                                for pl in playlists.iter() {
                                    let is_sel =
                                        state.selected_playlist_id.as_deref() == Some(pl.id.as_str());
                                    let is_active =
                                        active_playlist.playlist_id.as_deref() == Some(pl.id.as_str());
                                    let bg = if is_sel {
                                        p.accent_subtle
                                    } else {
                                        p.surface_elevated
                                    };
                                    let stroke = if is_sel {
                                        Stroke::new(1.5, p.accent)
                                    } else {
                                        Stroke::new(studio.hairline(), p.border)
                                    };
                                    let resp = Frame::new()
                                        .fill(bg)
                                        .stroke(stroke)
                                        .corner_radius(studio.radius_sm())
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(&pl.name)
                                                            .size(13.5)
                                                            .strong()
                                                            .color(if is_sel {
                                                                p.on_accent_subtle
                                                            } else {
                                                                p.text
                                                            }),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{} · {} · {}",
                                                            format_count(
                                                                pl.entries.len(),
                                                                t.lib_items_singular,
                                                                t.lib_items_plural
                                                            ),
                                                            playlist_trigger_label_i18n(
                                                                pl.trigger_mode,
                                                                lang
                                                            ),
                                                            playlist_order_label_i18n(
                                                                pl.order_mode,
                                                                lang
                                                            )
                                                        ))
                                                        .size(11.5)
                                                        .color(p.text_muted),
                                                    );
                                                });
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if is_active {
                                                            status_pill(
                                                                ui,
                                                                studio,
                                                                Icon::Play,
                                                                t.playback_playing,
                                                                p.success_subtle,
                                                                p.on_success_subtle,
                                                            );
                                                        }
                                                    },
                                                );
                                            });
                                        })
                                        .response
                                        .interact(Sense::click());
                                    resp.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::Button,
                                            ui.is_enabled(),
                                            format!("Playlist: {}", pl.name),
                                        )
                                    });
                                    if resp.clicked() {
                                        state.selected_playlist_id = Some(pl.id.clone());
                                    }
                                    ui.add_space(6.0);
                                }
                            });
                    }
                });
            });

            // Right column: Selected Playlist Editor & Queue
            cols[1].vertical(|ui| {
                let Some(sel_id) = state.selected_playlist_id.clone() else {
                    studio_card(ui, p, studio, 16, |ui| {
                        ui.label(
                            RichText::new(t.pl_select_prompt)
                                .size(13.0)
                                .color(p.text_muted),
                        );
                    });
                    return;
                };

                let Some(pl) = playlists.iter_mut().find(|x| x.id == sel_id) else {
                    return;
                };

                egui::ScrollArea::vertical()
                    .id_salt("playlist_editor_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut dirty = false;
                        studio_card(ui, p, studio, 16, |ui| {
                            ui.spacing_mut().item_spacing.y = 10.0;

                            // Transport header
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&pl.name).size(16.0).strong().color(p.text));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if danger_button(
                                            ui,
                                            p,
                                            studio,
                                            t.pl_delete,
                                            Some(Icon::Trash),
                                        )
                                        .clicked()
                                        {
                                            actions.push(ViewAction::DeletePlaylist(pl.id.clone()));
                                            state.selected_playlist_id = None;
                                        }
                                        let is_running = active_playlist.playlist_id.as_deref()
                                            == Some(pl.id.as_str());
                                        if is_running {
                                            if secondary_button(
                                                ui,
                                                p,
                                                studio,
                                                t.pl_stop,
                                                Some(Icon::Close),
                                            )
                                            .clicked()
                                            {
                                                actions.push(ViewAction::PlaylistControl {
                                                    monitor_key: selected_monitor_key.to_string(),
                                                    action: PlaylistAction::Deactivate,
                                                });
                                            }
                                        } else if primary_button(
                                            ui,
                                            p,
                                            studio,
                                            t.pl_play,
                                            Some(Icon::Play),
                                        )
                                        .clicked()
                                        {
                                            actions.push(ViewAction::PlaylistControl {
                                                monitor_key: selected_monitor_key.to_string(),
                                                action: PlaylistAction::Activate {
                                                    playlist_id: pl.id.clone(),
                                                },
                                            });
                                        }
                                    },
                                );
                            });

                            hairline_divider(ui, p);

                            // Schedule Settings
                            section_heading(ui, p, t.pl_sec_schedule);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t.pl_trigger).size(13.0).color(p.text_secondary));
                                if segmented_control(
                                    ui,
                                    p,
                                    studio,
                                    &mut pl.trigger_mode,
                                    &[
                                        (
                                            PlaylistTriggerMode::Timer,
                                            playlist_trigger_label_i18n(
                                                PlaylistTriggerMode::Timer,
                                                lang,
                                            ),
                                            None,
                                        ),
                                        (
                                            PlaylistTriggerMode::TimeOfDay,
                                            playlist_trigger_label_i18n(
                                                PlaylistTriggerMode::TimeOfDay,
                                                lang,
                                            ),
                                            None,
                                        ),
                                        (
                                            PlaylistTriggerMode::Login,
                                            playlist_trigger_label_i18n(
                                                PlaylistTriggerMode::Login,
                                                lang,
                                            ),
                                            None,
                                        ),
                                        (
                                            PlaylistTriggerMode::OnPause,
                                            playlist_trigger_label_i18n(
                                                PlaylistTriggerMode::OnPause,
                                                lang,
                                            ),
                                            None,
                                        ),
                                    ],
                                ) {
                                    dirty = true;
                                }
                            });

                            if pl.trigger_mode == PlaylistTriggerMode::Timer {
                                let mut mins = (pl.interval_seconds / 60).max(1);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(t.pl_interval)
                                            .size(13.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format!("{mins} min"))
                                                    .monospace()
                                                    .size(12.5)
                                                    .color(p.text),
                                            );
                                        },
                                    );
                                });
                                if ui
                                    .add(egui::Slider::new(&mut mins, 1..=240).show_value(false))
                                    .accessible_name("Switch Interval (minutes)")
                                    .changed()
                                {
                                    pl.interval_seconds = mins * 60;
                                    dirty = true;
                                }
                            }

                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t.pl_order).size(13.0).color(p.text_secondary));
                                if segmented_control(
                                    ui,
                                    p,
                                    studio,
                                    &mut pl.order_mode,
                                    &[
                                        (
                                            PlaylistOrderMode::Sequential,
                                            playlist_order_label_i18n(
                                                PlaylistOrderMode::Sequential,
                                                lang,
                                            ),
                                            None,
                                        ),
                                        (
                                            PlaylistOrderMode::Random,
                                            playlist_order_label_i18n(
                                                PlaylistOrderMode::Random,
                                                lang,
                                            ),
                                            Some(Icon::Shuffle),
                                        ),
                                    ],
                                ) {
                                    dirty = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(t.pl_transition).size(13.0).color(p.text_secondary),
                                );
                                if segmented_control(
                                    ui,
                                    p,
                                    studio,
                                    &mut pl.transition_mode,
                                    &[
                                        (TransitionMode::Fade, t.pl_transition_fade, None),
                                        (TransitionMode::None, t.pl_transition_instant, None),
                                    ],
                                ) {
                                    dirty = true;
                                }
                            });

                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(t.pl_pause_fullscreen)
                                        .size(13.0)
                                        .color(p.text_secondary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if toggle_switch(
                                            ui,
                                            p,
                                            &mut pl.pause_timer_on_fullscreen,
                                            "Toggle: Pause timer on fullscreen",
                                        )
                                        .changed()
                                        {
                                            dirty = true;
                                        }
                                    },
                                );
                            });

                            hairline_divider(ui, p);

                            // Add wallpaper to queue
                            section_heading(ui, p, t.pl_sec_queue);
                            ui.horizontal(|ui| {
                                let chosen_title = state
                                    .add_wallpaper_id
                                    .as_deref()
                                    .and_then(|id| wallpapers.iter().find(|w| w.id == id))
                                    .map(|w| w.title.as_str())
                                    .unwrap_or(t.pl_pick_wp);
                                egui::ComboBox::from_id_salt("playlist_add_wp_combo")
                                    .width((ui.available_width() - 90.0).max(130.0))
                                    .selected_text(chosen_title)
                                    .show_ui(ui, |ui| {
                                        for wp in wallpapers {
                                            if ui
                                                .selectable_label(
                                                    state.add_wallpaper_id.as_deref()
                                                        == Some(wp.id.as_str()),
                                                    &wp.title,
                                                )
                                                .clicked()
                                            {
                                                state.add_wallpaper_id = Some(wp.id.clone());
                                            }
                                        }
                                    })
                                    .response
                                    .accessible_name("Select wallpaper to add");
                                if primary_button(ui, p, studio, t.pl_add, Some(Icon::Plus)).clicked()
                                    && let Some(wp_id) = state.add_wallpaper_id.clone() {
                                        let next_idx = pl.entries.len() as u32;
                                        pl.entries.push(PlaylistEntry {
                                            playlist_id: pl.id.clone(),
                                            sort_index: next_idx,
                                            wallpaper_id: wp_id,
                                            schedule_time_hhmm: if pl.trigger_mode
                                                == PlaylistTriggerMode::TimeOfDay
                                            {
                                                Some("09:00".to_string())
                                            } else {
                                                None
                                            },
                                        });
                                        dirty = true;
                                    }
                            });

                            // Ordered Queue Rows with explicit Move Up / Move Down buttons
                            let mut swap_indices: Option<(usize, usize)> = None;
                            let mut remove_idx: Option<usize> = None;

                            if pl.entries.is_empty() {
                                ui.label(
                                    RichText::new(t.pl_empty_queue)
                                        .size(12.5)
                                        .color(p.text_muted),
                                );
                            } else {
                                let count = pl.entries.len();
                                for (idx, entry) in pl.entries.iter_mut().enumerate() {
                                    let wp = wallpapers.iter().find(|w| w.id == entry.wallpaper_id);
                                    Frame::new()
                                        .fill(p.surface_elevated)
                                        .stroke(Stroke::new(studio.hairline(), p.border))
                                        .corner_radius(studio.radius_sm())
                                        .inner_margin(Margin::symmetric(8, 6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("{:02}", idx + 1))
                                                        .monospace()
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );

                                                // Explicit keyboard/pointer Move Up & Move Down buttons
                                                ui.add_enabled_ui(idx > 0, |ui| {
                                                    if icon_button(
                                                        ui,
                                                        p,
                                                        studio,
                                                        Icon::ArrowUp,
                                                        false,
                                                        26.0,
                                                        &format!("Move Up item {}", idx + 1),
                                                    )
                                                    .clicked()
                                                    {
                                                        swap_indices = Some((idx, idx - 1));
                                                    }
                                                });
                                                ui.add_enabled_ui(idx + 1 < count, |ui| {
                                                    if icon_button(
                                                        ui,
                                                        p,
                                                        studio,
                                                        Icon::ArrowDown,
                                                        false,
                                                        26.0,
                                                        &format!("Move Down item {}", idx + 1),
                                                    )
                                                    .clicked()
                                                    {
                                                        swap_indices = Some((idx, idx + 1));
                                                    }
                                                });

                                                // 56x32 micro-thumbnail
                                                let (tr, _) = ui.allocate_exact_size(
                                                    vec2(56.0, 32.0),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    tr,
                                                    studio.radius_xs(),
                                                    p.surface_sunken,
                                                );
                                                if let Some(w) = wp
                                                    && let Some(tex) = thumbs.request_texture(w) {
                                                        ui.painter().image(
                                                            tex,
                                                            tr,
                                                            Rect::from_min_max(
                                                                pos2(0.0, 0.0),
                                                                pos2(1.0, 1.0),
                                                            ),
                                                            Color32::WHITE,
                                                        );
                                                    }

                                                ui.vertical(|ui| {
                                                    let title = wp
                                                        .map(|w| w.title.as_str())
                                                        .unwrap_or("Missing Wallpaper");
                                                    ui.label(
                                                        RichText::new(title)
                                                            .size(13.0)
                                                            .strong()
                                                            .color(p.text),
                                                    );
                                                    if let Some(w) = wp {
                                                        let (badge_rect, _) =
                                                            ui.allocate_exact_size(
                                                                vec2(76.0, 20.0),
                                                                Sense::hover(),
                                                            );
                                                        paint_type_badge(
                                                            ui.painter(),
                                                            badge_rect.min,
                                                            w.kind,
                                                            p,
                                                            studio,
                                                        );
                                                    }
                                                });

                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if icon_button(
                                                            ui,
                                                            p,
                                                            studio,
                                                            Icon::Trash,
                                                            false,
                                                            28.0,
                                                            &format!(
                                                                "Remove item {} from playlist",
                                                                idx + 1
                                                            ),
                                                        )
                                                        .clicked()
                                                        {
                                                            remove_idx = Some(idx);
                                                        }
                                                        if pl.trigger_mode
                                                            == PlaylistTriggerMode::TimeOfDay
                                                        {
                                                            let mut hhmm = entry
                                                                .schedule_time_hhmm
                                                                .clone()
                                                                .unwrap_or_else(|| {
                                                                    "09:00".to_string()
                                                                });
                                                            if ui
                                                                .add(
                                                                    egui::TextEdit::singleline(
                                                                        &mut hhmm,
                                                                    )
                                                                    .desired_width(52.0),
                                                                )
                                                                .accessible_name(format!(
                                                                    "Schedule time for item {}",
                                                                    idx + 1
                                                                ))
                                                                .lost_focus()
                                                            {
                                                                entry.schedule_time_hhmm =
                                                                    Some(hhmm);
                                                                dirty = true;
                                                            }
                                                        }
                                                    },
                                                );
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                            }

                            if let Some((a, b)) = swap_indices {
                                pl.entries.swap(a, b);
                                for (i, e) in pl.entries.iter_mut().enumerate() {
                                    e.sort_index = i as u32;
                                }
                                dirty = true;
                            }
                            if let Some(r_idx) = remove_idx {
                                pl.entries.remove(r_idx);
                                for (i, e) in pl.entries.iter_mut().enumerate() {
                                    e.sort_index = i as u32;
                                }
                                dirty = true;
                            }
                        });

                        if dirty {
                            pl.updated_at = utc_now_rfc3339();
                            actions.push(ViewAction::UpsertPlaylist(pl.clone()));
                        }
                        ui.add_space(16.0);
                    });
            });
        });
    });
}

/// Pinned `52px` bottom Playlist Dock Bar rendered inside Center Stage when a playlist is active.
#[allow(clippy::too_many_arguments)]
pub fn show_playlist_dock_bar(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    active: &ActivePlaylistState,
    playlists: &[Playlist],
    wallpapers: &[Wallpaper],
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let Some(pl_id) = active.playlist_id.as_deref() else {
        return;
    };
    let Some(pl) = playlists.iter().find(|x| x.id == pl_id) else {
        return;
    };
    let current_wp = pl
        .entries
        .get(active.current_index)
        .and_then(|e| wallpapers.iter().find(|w| w.id == e.wallpaper_id));

    Frame::new()
        .fill(p.surface_elevated)
        .stroke(Stroke::new(studio.hairline(), p.border_strong))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_height(36.0);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;

                // 48x27 micro-thumbnail
                let (tr, _) = ui.allocate_exact_size(vec2(48.0, 27.0), Sense::hover());
                ui.painter().rect_filled(tr, studio.radius_xs(), p.surface_sunken);
                if let Some(wp) = current_wp
                    && let Some(tex) = thumbs.request_texture(wp) {
                        ui.painter().image(
                            tex,
                            tr,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                ui.painter().rect_stroke(
                    tr,
                    studio.radius_xs(),
                    Stroke::new(1.0, p.border),
                    StrokeKind::Inside,
                );

                // Playlist name & active item title
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&pl.name)
                            .size(13.0)
                            .strong()
                            .color(p.text),
                    );
                    let sub = current_wp
                        .map(|w| w.title.as_str())
                        .unwrap_or("Waiting for next wallpaper");
                    ui.label(RichText::new(sub).size(11.5).color(p.text_muted));
                });

                ui.add_space(8.0);

                // Transport Controls ([Prev] [Play/Pause Timer] [Next])
                if icon_button(ui, p, studio, Icon::SkipBack, false, 30.0, "Previous wallpaper")
                    .clicked()
                {
                    actions.push(ViewAction::PlaylistControl {
                        monitor_key: active.monitor_key.clone(),
                        action: PlaylistAction::Prev,
                    });
                }
                let play_icon = if active.timer_paused {
                    Icon::Play
                } else {
                    Icon::Pause
                };
                if icon_button(
                    ui,
                    p,
                    studio,
                    play_icon,
                    !active.timer_paused,
                    30.0,
                    if active.timer_paused {
                        "Resume playlist timer"
                    } else {
                        "Pause playlist timer"
                    },
                )
                .clicked()
                {
                    actions.push(ViewAction::PlaylistControl {
                        monitor_key: active.monitor_key.clone(),
                        action: PlaylistAction::ToggleTimer,
                    });
                }
                if icon_button(ui, p, studio, Icon::SkipForward, false, 30.0, "Next wallpaper")
                    .clicked()
                {
                    actions.push(ViewAction::PlaylistControl {
                        monitor_key: active.monitor_key.clone(),
                        action: PlaylistAction::Next,
                    });
                }

                // Countdown readout (tabular monospace)
                if let Some(secs) = active.next_switch_in_secs {
                    ui.label(
                        RichText::new(format!("{} {}", t.pl_next_in, format_countdown(secs)))
                            .monospace()
                            .size(12.0)
                            .color(p.accent_text),
                    );
                } else if active.timer_paused {
                    status_pill(
                        ui,
                        studio,
                        Icon::Pause,
                        t.pl_timer_paused,
                        p.warning_subtle,
                        p.on_warning_subtle,
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        p,
                        studio,
                        Icon::Close,
                        false,
                        28.0,
                        "Stop active playlist",
                    )
                    .clicked()
                    {
                        actions.push(ViewAction::PlaylistControl {
                            monitor_key: active.monitor_key.clone(),
                            action: PlaylistAction::Deactivate,
                        });
                    }
                    let icon_rect = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover()).0;
                    paint_icon(
                        ui.painter(),
                        icon_rect,
                        Icon::Shuffle,
                        if pl.order_mode == PlaylistOrderMode::Random {
                            p.accent_text
                        } else {
                            p.text_muted
                        },
                    );
                });
            });
        });
}
