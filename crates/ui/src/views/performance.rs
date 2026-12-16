//! S04 Performance & Global Auto-Pause Rules + S05 Per-App `.exe` Rules table with
//! `egui_extras::TableBuilder` and `Pick Running App` modal (`ListRunningProcesses`).

use egui::{Frame, Id, Margin, Modal, RichText, Ui};
use egui_extras::{Column, TableBuilder};
use rwe_core::{
    AppRule, AppRuleCondition, DisplayProfile, PauseAction, PerformanceRules, ProcessSummary,
    UiLanguage, utc_now_rfc3339,
};

use crate::i18n::{UiText, app_condition_label_i18n, pause_action_label_i18n};
use crate::icons::{Icon, paint_icon_widget};
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::widgets::{
    filter_chip, hairline_divider, icon_button, modal_frame, primary_button, secondary_button,
    section_heading, status_pill, studio_card, studio_page_header, toggle_switch,
};

#[derive(Debug)]
pub struct PerformanceUiState {
    pub new_exe: String,
    pub new_condition: AppRuleCondition,
    pub new_action: PauseAction,
    pub new_profile_id: Option<String>,
    pub picker_open: bool,
    pub picker_filter: String,
    pub running_processes: Vec<ProcessSummary>,
    pub last_deleted_rule: Option<AppRule>,
}

impl Default for PerformanceUiState {
    fn default() -> Self {
        Self {
            new_exe: String::new(),
            new_condition: AppRuleCondition::Fullscreen,
            new_action: PauseAction::StopFreeMemory,
            new_profile_id: None,
            picker_open: false,
            picker_filter: String::new(),
            running_processes: Vec::new(),
            last_deleted_rule: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_performance_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut PerformanceUiState,
    rules: &mut PerformanceRules,
    app_rules: &[AppRule],
    profiles: &[DisplayProfile],
    actions: &mut Vec<ViewAction>,
) {
    let mut rules_changed = false;
    let t = UiText::for_lang(lang);

    egui::ScrollArea::vertical()
        .id_salt("performance_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 14.0;

                // Header + Quick Presets
                studio_page_header(ui, p, t.perf_page_title, t.perf_page_subtitle, |ui| {
                    let gaming = PerformanceRules::gaming_zero_impact();
                    let balanced = PerformanceRules::balanced();
                    let ultra_low = PerformanceRules::battery_saver();

                    if filter_chip(
                        ui,
                        p,
                        studio,
                        t.perf_preset_gaming,
                        Some(Icon::Gauge),
                        *rules == gaming,
                    )
                    .accessible_name("Preset: Gaming")
                    .clicked()
                    {
                        *rules = gaming;
                        rules_changed = true;
                    }
                    if filter_chip(
                        ui,
                        p,
                        studio,
                        t.perf_preset_balanced,
                        Some(Icon::Sliders),
                        *rules == balanced,
                    )
                    .accessible_name("Preset: Balanced")
                    .clicked()
                    {
                        *rules = balanced;
                        rules_changed = true;
                    }
                    if filter_chip(
                        ui,
                        p,
                        studio,
                        t.perf_preset_ultra_low,
                        Some(Icon::CheckCircle),
                        *rules == ultra_low,
                    )
                    .accessible_name("Preset: Ultra Low RAM")
                    .clicked()
                    {
                        *rules = ultra_low;
                        rules_changed = true;
                    }
                });

                // ============================================================
                // S04 Global Auto-Pause Rules Matrix
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    section_heading(ui, p, t.perf_sec_global);
                    ui.label(
                        RichText::new(t.perf_global_desc)
                            .size(12.5)
                            .color(p.text_muted),
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_fullscreen",
                        Icon::MonitorSpan,
                        t.perf_rule_fullscreen_title,
                        t.perf_rule_fullscreen_desc,
                        &mut rules.on_other_app_fullscreen,
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_maximized",
                        Icon::Monitor,
                        t.perf_rule_maximized_title,
                        t.perf_rule_maximized_desc,
                        &mut rules.on_other_app_maximized,
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_focused",
                        Icon::Sliders,
                        t.perf_rule_focused_title,
                        t.perf_rule_focused_desc,
                        &mut rules.on_other_app_focused,
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_audio",
                        Icon::VolumeOn,
                        t.perf_rule_audio_title,
                        t.perf_rule_audio_desc,
                        &mut rules.on_other_app_audio,
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_battery",
                        Icon::AlertTriangle,
                        t.perf_rule_battery_title,
                        t.perf_rule_battery_desc,
                        &mut rules.on_battery,
                    );
                    hairline_divider(ui, p);

                    rules_changed |= pause_rule_row(
                        ui,
                        p,
                        lang,
                        "rule_sleep",
                        Icon::Pause,
                        t.perf_rule_sleep_title,
                        t.perf_rule_sleep_desc,
                        &mut rules.on_sleep_or_lock,
                    );
                    hairline_divider(ui, p);

                    // RDP & Per-Monitor Pause Toggles
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.perf_rdp_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.perf_rdp_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut rules.pause_on_rdp,
                                "Toggle: Pause on RDP",
                            )
                            .changed()
                            {
                                rules_changed = true;
                            }
                        });
                    });

                    hairline_divider(ui, p);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.perf_per_mon_title)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text),
                            );
                            ui.label(
                                RichText::new(t.perf_per_mon_desc)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut rules.per_monitor_pause,
                                "Toggle: Per-Monitor Pause",
                            )
                            .changed()
                            {
                                rules_changed = true;
                            }
                        });
                    });
                });

                // ============================================================
                // Frame Rate Cap & Renderer Quality Card
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    section_heading(ui, p, t.perf_sec_fps);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(t.perf_fps_cap)
                                .size(13.5)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(8.0);
                        for preset_fps in [15u32, 24, 30, 60] {
                            if filter_chip(
                                ui,
                                p,
                                studio,
                                &format!("{preset_fps} FPS"),
                                None,
                                rules.fps_cap == preset_fps,
                            )
                            .accessible_name(format!("FPS Preset: {preset_fps} FPS"))
                            .clicked()
                            {
                                rules.fps_cap = preset_fps;
                                rules_changed = true;
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} FPS", rules.fps_cap))
                                    .monospace()
                                    .size(13.0)
                                    .color(p.accent_text),
                            );
                        });
                    });
                    let mut fps_val = rules.fps_cap;
                    if ui
                        .add(egui::Slider::new(&mut fps_val, 10..=144).show_value(false))
                        .accessible_name("Global FPS Cap")
                        .changed()
                    {
                        rules.fps_cap = fps_val;
                        rules_changed = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.perf_hw_decode)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut rules.hw_video_decode,
                                "Toggle: Hardware Video Decode",
                            )
                            .changed()
                            {
                                rules_changed = true;
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.perf_shader_scale)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{:.0}%",
                                    rules.shader_render_scale * 100.0
                                ))
                                .monospace()
                                .size(12.5)
                                .color(p.text),
                            );
                        });
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut rules.shader_render_scale, 0.5..=1.0)
                                .step_by(0.05)
                                .show_value(false),
                        )
                        .accessible_name("WGSL Shader Render Scale")
                        .changed()
                    {
                        rules_changed = true;
                    }
                });

                // ============================================================
                // S05 Per-App `.exe` Override Rules Table
                // ============================================================
                studio_card(ui, p, studio, 16, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.horizontal(|ui| {
                        section_heading(ui, p, t.perf_sec_app_rules);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                p,
                                studio,
                                t.perf_pick_running,
                                Some(Icon::Search),
                            )
                            .clicked()
                            {
                                state.picker_open = true;
                                actions.push(ViewAction::FetchRunningProcesses);
                            }
                            if state.last_deleted_rule.is_some()
                                && secondary_button(
                                    ui,
                                    p,
                                    studio,
                                    t.perf_undo_remove,
                                    Some(Icon::Reset),
                                )
                                .clicked()
                            {
                                actions.push(ViewAction::UndoDeleteAppRule);
                            }
                        });
                    });
                    ui.label(
                        RichText::new(t.perf_app_rules_desc)
                            .size(12.5)
                            .color(p.text_muted),
                    );

                    // Inline add rule row
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut state.new_exe)
                                .desired_width(170.0)
                                .hint_text("process.exe (e.g. cs2.exe)"),
                        )
                        .accessible_name("Application process name");

                        egui::ComboBox::from_id_salt("new_app_rule_cond")
                            .width(120.0)
                            .selected_text(app_condition_label_i18n(state.new_condition, lang))
                            .show_ui(ui, |ui| {
                                for cond in [
                                    AppRuleCondition::Running,
                                    AppRuleCondition::Focused,
                                    AppRuleCondition::Maximized,
                                    AppRuleCondition::Fullscreen,
                                    AppRuleCondition::PlayingAudio,
                                ] {
                                    ui.selectable_value(
                                        &mut state.new_condition,
                                        cond,
                                        app_condition_label_i18n(cond, lang),
                                    );
                                }
                            })
                            .response
                            .accessible_name("App rule condition");

                        egui::ComboBox::from_id_salt("new_app_rule_action")
                            .width(150.0)
                            .selected_text(pause_action_label_i18n(state.new_action, lang))
                            .show_ui(ui, |ui| {
                                for act in [
                                    PauseAction::KeepRunning,
                                    PauseAction::Mute,
                                    PauseAction::Pause,
                                    PauseAction::StopFreeMemory,
                                    PauseAction::LoadProfile,
                                ] {
                                    ui.selectable_value(
                                        &mut state.new_action,
                                        act,
                                        pause_action_label_i18n(act, lang),
                                    );
                                }
                            })
                            .response
                            .accessible_name("App rule action");

                        if state.new_action == PauseAction::LoadProfile {
                            let prof_label = state
                                .new_profile_id
                                .as_deref()
                                .and_then(|id| profiles.iter().find(|pr| pr.id == id))
                                .map(|pr| pr.name.as_str())
                                .unwrap_or("...");
                            egui::ComboBox::from_id_salt("new_app_rule_prof")
                                .width(130.0)
                                .selected_text(prof_label)
                                .show_ui(ui, |ui| {
                                    for pr in profiles {
                                        if ui
                                            .selectable_label(
                                                state.new_profile_id.as_deref()
                                                    == Some(pr.id.as_str()),
                                                &pr.name,
                                            )
                                            .clicked()
                                        {
                                            state.new_profile_id = Some(pr.id.clone());
                                        }
                                    }
                                })
                                .response
                                .accessible_name("App rule target profile");
                        }

                        let can_add = !state.new_exe.trim().is_empty()
                            && (state.new_action != PauseAction::LoadProfile
                                || state.new_profile_id.is_some());
                        ui.add_enabled_ui(can_add, |ui| {
                            if primary_button(ui, p, studio, t.perf_add_rule, Some(Icon::Plus))
                                .clicked()
                            {
                                let mut exe = state.new_exe.trim().to_ascii_lowercase();
                                if !exe.ends_with(".exe") {
                                    exe.push_str(".exe");
                                }
                                let now = utc_now_rfc3339();
                                let rule = AppRule {
                                    id: uuid::Uuid::new_v4().to_string(),
                                    process_name: exe,
                                    condition: state.new_condition,
                                    action: state.new_action,
                                    target_profile_id: if state.new_action
                                        == PauseAction::LoadProfile
                                    {
                                        state.new_profile_id.clone()
                                    } else {
                                        None
                                    },
                                    enabled: true,
                                    created_at: now.clone(),
                                    updated_at: now,
                                };
                                state.new_exe.clear();
                                actions.push(ViewAction::UpsertAppRule(rule));
                            }
                        });
                    });

                    // Per-app rules table rendered via `egui_extras::TableBuilder`
                    if app_rules.is_empty() {
                        ui.label(
                            RichText::new(t.perf_no_app_rules)
                                .size(12.5)
                                .color(p.text_muted),
                        );
                    } else {
                        let table_h = ((app_rules.len() as f32) * 34.0 + 30.0).min(260.0);
                        ui.push_id("app_rules_table", |ui| {
                            TableBuilder::new(ui)
                                .striped(false)
                                .min_scrolled_height(table_h)
                                .max_scroll_height(table_h)
                                .column(Column::remainder().at_least(140.0))
                                .column(Column::exact(120.0))
                                .column(Column::exact(160.0))
                                .column(Column::exact(68.0))
                                .column(Column::exact(44.0))
                                .header(26.0, |mut header| {
                                    header.col(|ui| {
                                        ui.label(RichText::new(t.perf_col_process).size(12.0).strong().color(p.text_muted));
                                    });
                                    header.col(|ui| {
                                        ui.label(RichText::new(t.perf_col_condition).size(12.0).strong().color(p.text_muted));
                                    });
                                    header.col(|ui| {
                                        ui.label(RichText::new(t.perf_col_action).size(12.0).strong().color(p.text_muted));
                                    });
                                    header.col(|ui| {
                                        ui.label(RichText::new(t.perf_col_enabled).size(12.0).strong().color(p.text_muted));
                                    });
                                    header.col(|_| {});
                                })
                                .body(|mut body| {
                                    for rule in app_rules {
                                        body.row(32.0, |mut row| {
                                            row.col(|ui| {
                                                ui.label(
                                                    RichText::new(&rule.process_name)
                                                        .monospace()
                                                        .size(12.5)
                                                        .color(p.text),
                                                );
                                            });
                                            row.col(|ui| {
                                                ui.label(
                                                    RichText::new(app_condition_label_i18n(
                                                        rule.condition,
                                                        lang,
                                                    ))
                                                    .size(12.5)
                                                    .color(p.text_secondary),
                                                );
                                            });
                                            row.col(|ui| {
                                                let (bg, fg, ic) = match rule.action {
                                                    PauseAction::KeepRunning => (
                                                        p.success_subtle,
                                                        p.on_success_subtle,
                                                        Icon::Play,
                                                    ),
                                                    PauseAction::Mute => (
                                                        p.info_subtle,
                                                        p.on_info_subtle,
                                                        Icon::VolumeMuted,
                                                    ),
                                                    PauseAction::Pause => (
                                                        p.warning_subtle,
                                                        p.on_warning_subtle,
                                                        Icon::Pause,
                                                    ),
                                                    PauseAction::StopFreeMemory => (
                                                        p.danger_subtle,
                                                        p.on_danger_subtle,
                                                        Icon::ErrorCircle,
                                                    ),
                                                    PauseAction::LoadProfile => (
                                                        p.accent_subtle,
                                                        p.on_accent_subtle,
                                                        Icon::Monitor,
                                                    ),
                                                };
                                                status_pill(
                                                    ui,
                                                    studio,
                                                    ic,
                                                    pause_action_label_i18n(rule.action, lang),
                                                    bg,
                                                    fg,
                                                );
                                            });
                                            row.col(|ui| {
                                                let mut enabled = rule.enabled;
                                                if toggle_switch(
                                                    ui,
                                                    p,
                                                    &mut enabled,
                                                    &format!(
                                                        "Toggle: Enable rule for {}",
                                                        rule.process_name
                                                    ),
                                                )
                                                .changed()
                                                {
                                                    let mut updated = rule.clone();
                                                    updated.enabled = enabled;
                                                    updated.updated_at = utc_now_rfc3339();
                                                    actions.push(ViewAction::UpsertAppRule(updated));
                                                }
                                            });
                                            row.col(|ui| {
                                                if icon_button(
                                                    ui,
                                                    p,
                                                    studio,
                                                    Icon::Trash,
                                                    false,
                                                    28.0,
                                                    &format!(
                                                        "Delete rule for {}",
                                                        rule.process_name
                                                    ),
                                                )
                                                .clicked()
                                                {
                                                    actions.push(ViewAction::DeleteAppRule(
                                                        rule.id.clone(),
                                                    ));
                                                }
                                            });
                                        });
                                    }
                                });
                        });
                    }
                });

                ui.add_space(16.0);
            });
        });

    if rules_changed {
        actions.push(ViewAction::UpdatePerformanceRules(rules.clone().clamped()));
    }

    // Running Process Picker Modal (`S05` -> `IpcRequest::ListRunningProcesses`)
    if state.picker_open {
        let resp = Modal::new(Id::unique("running_app_picker_modal"))
            .backdrop_color(p.modal_scrim())
            .frame(modal_frame(p, studio))
            .show(ui.ctx(), |ui| {
                ui.set_width(480.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t.perf_picker_title)
                            .size(16.0)
                            .strong()
                            .color(p.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(
                            ui,
                            p,
                            studio,
                            Icon::Close,
                            false,
                            28.0,
                            "Close process picker",
                        )
                        .clicked()
                        {
                            state.picker_open = false;
                        }
                        if secondary_button(
                            ui,
                            p,
                            studio,
                            t.perf_picker_refresh,
                            Some(Icon::Refresh),
                        )
                        .clicked()
                        {
                            actions.push(ViewAction::FetchRunningProcesses);
                        }
                    });
                });
                ui.add_space(8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut state.picker_filter)
                        .desired_width(ui.available_width())
                        .hint_text(t.perf_picker_hint),
                )
                .accessible_name("Filter running processes");
                ui.add_space(8.0);

                let needle = state.picker_filter.trim().to_ascii_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        if state.running_processes.is_empty() {
                            ui.label(
                                RichText::new(t.perf_picker_empty)
                                    .size(12.5)
                                    .color(p.text_muted),
                            );
                        } else {
                            for proc_item in &state.running_processes {
                                if !needle.is_empty()
                                    && !proc_item
                                        .process_name
                                        .to_ascii_lowercase()
                                        .contains(&needle)
                                    && !proc_item
                                        .window_title
                                        .to_ascii_lowercase()
                                        .contains(&needle)
                                {
                                    continue;
                                }
                                Frame::new()
                                    .fill(p.surface)
                                    .stroke(egui::Stroke::new(studio.hairline(), p.border))
                                    .corner_radius(studio.radius_sm())
                                    .inner_margin(Margin::symmetric(10, 6))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&proc_item.process_name)
                                                        .monospace()
                                                        .size(13.0)
                                                        .strong()
                                                        .color(p.text),
                                                );
                                                ui.label(
                                                    RichText::new(&proc_item.window_title)
                                                        .size(12.0)
                                                        .color(p.text_muted),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if primary_button(
                                                        ui,
                                                        p,
                                                        studio,
                                                        t.perf_picker_select,
                                                        None,
                                                    )
                                                    .accessible_name(format!(
                                                        "Select {}",
                                                        proc_item.process_name
                                                    ))
                                                    .clicked()
                                                    {
                                                        state.new_exe =
                                                            proc_item.process_name.clone();
                                                        state.picker_open = false;
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        }
                    });
            });
        if resp.should_close() {
            state.picker_open = false;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pause_rule_row(
    ui: &mut Ui,
    p: &ThemePalette,
    lang: UiLanguage,
    id: &str,
    icon: Icon,
    title: &str,
    rationale: &str,
    action: &mut PauseAction,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        paint_icon_widget(ui, icon, 16.0, p.accent_text);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 190.0).max(160.0));
            ui.label(RichText::new(title).size(13.5).strong().color(p.text));
            ui.label(RichText::new(rationale).size(12.0).color(p.text_muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt(id)
                .width(164.0)
                .selected_text(pause_action_label_i18n(*action, lang))
                .show_ui(ui, |ui| {
                    for opt in [
                        PauseAction::KeepRunning,
                        PauseAction::Mute,
                        PauseAction::Pause,
                        PauseAction::StopFreeMemory,
                    ] {
                        if ui
                            .selectable_label(*action == opt, pause_action_label_i18n(opt, lang))
                            .clicked()
                        {
                            *action = opt;
                            changed = true;
                        }
                    }
                })
                .response
                .accessible_name(title);
        });
    });
    changed
}
