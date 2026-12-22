//! S02 Multi-Monitor Spatial Bar (`104px` expanded / `36px` collapsed) and full Monitors &
//! Display Profiles view with proportional `egui::Painter` physical monitor topology canvas.

use std::collections::BTreeMap;

use egui::{
    Align2, CornerRadius, FontId, Frame, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use rwe_core::ipc::MonitorTarget;
use rwe_core::{
    DaemonTelemetry, DisplayProfile, LayoutMode, MonitorAssignment, MonitorInfo,
    MonitorRuntimeState, UiLanguage, Wallpaper,
};

use crate::i18n::{UiText, layout_mode_label_i18n};
use crate::icons::{Icon, paint_icon};
use crate::logic::format_count;
use crate::theme::{StudioTheme, ThemePalette};
use crate::views::ViewAction;
use crate::widgets::{
    card_frame, danger_button, icon_button, primary_button, secondary_button, section_heading,
    segmented_control, status_pill, studio_card, studio_page_header,
};

#[derive(Debug, Default)]
pub struct MonitorsUiState {
    pub bar_collapsed: bool,
    pub bar_user_overridden: bool,
    pub new_profile_name: String,
}

/// Renders the collapsible `104px`/`36px` Multi-Monitor Spatial Bar (`S02`).
#[allow(clippy::too_many_arguments)]
pub fn show_monitor_bar(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut MonitorsUiState,
    monitors: &[MonitorInfo],
    assignments: &BTreeMap<String, MonitorAssignment>,
    wallpapers: &[Wallpaper],
    telemetry: &DaemonTelemetry,
    profiles: &[DisplayProfile],
    selected_monitor: &str,
    layout_mode: LayoutMode,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    if state.bar_collapsed {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let active_name = monitors
                .iter()
                .enumerate()
                .find(|(_, m)| m.monitor_key == selected_monitor)
                .map(|(idx, m)| {
                    format!(
                        "#{} {} ({}x{} @ {}Hz)",
                        idx + 1,
                        m.friendly_name,
                        m.width,
                        m.height,
                        m.refresh_hz
                    )
                })
                .unwrap_or_else(|| "Primary Display".to_string());

            let icon_rect = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover()).0;
            paint_icon(ui.painter(), icon_rect, Icon::Monitor, p.accent_text);
            ui.label(
                RichText::new(format!("TARGET: {active_name}"))
                    .size(12.5)
                    .strong()
                    .color(p.text),
            );
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    format_count(monitors.len().max(1), "display", "displays"),
                    layout_mode_label_i18n(layout_mode, lang)
                ))
                .size(12.0)
                .color(p.text_muted),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    p,
                    studio,
                    Icon::ChevronDown,
                    false,
                    26.0,
                    "Expand multi-monitor bar",
                )
                .clicked()
                {
                    state.bar_collapsed = false;
                    state.bar_user_overridden = true;
                }
                if secondary_button(ui, p, studio, t.mon_identify_short, None).clicked() {
                    actions.push(ViewAction::IdentifyMonitors);
                }
            });
        });
        return;
    }

    // Expanded 104px Spatial Multi-Monitor Bar
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;

        // Left/Center proportional physical monitor topology canvas
        let controls_w = 430.0_f32.min(ui.available_width() * 0.48);
        let canvas_w = (ui.available_width() - controls_w - 12.0).max(200.0);
        let canvas_h = 84.0;

        paint_spatial_monitor_canvas(
            ui,
            vec2(canvas_w, canvas_h),
            p,
            studio,
            lang,
            monitors,
            assignments,
            wallpapers,
            telemetry,
            selected_monitor,
            layout_mode,
            actions,
        );

        // Right-hand controls: Layout mode, Identify, Display Profiles dropdown, Collapse chevron
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                let mut mode_val = layout_mode;
                if segmented_control(
                    ui,
                    p,
                    studio,
                    &mut mode_val,
                    &[
                        (
                            LayoutMode::PerDisplay,
                            t.mon_mode_per_display,
                            Some(Icon::MonitorPerDisplay),
                        ),
                        (LayoutMode::Span, t.mon_mode_span, Some(Icon::MonitorSpan)),
                        (LayoutMode::Clone, t.mon_mode_clone, Some(Icon::MonitorClone)),
                    ],
                ) {
                    actions.push(ViewAction::SetLayoutMode(mode_val));
                }

                if icon_button(
                    ui,
                    p,
                    studio,
                    Icon::ChevronUp,
                    false,
                    28.0,
                    "Collapse monitor bar",
                )
                .clicked()
                {
                    state.bar_collapsed = true;
                    state.bar_user_overridden = true;
                }
            });

            ui.horizontal(|ui| {
                if secondary_button(ui, p, studio, t.mon_identify_short, Some(Icon::Monitor))
                    .clicked()
                {
                    actions.push(ViewAction::IdentifyMonitors);
                }

                egui::ComboBox::from_id_salt("monitor_bar_profiles_combo")
                    .width(150.0)
                    .selected_text(t.mon_display_profiles_combo)
                    .show_ui(ui, |ui| {
                        if profiles.is_empty() {
                            ui.label(
                                RichText::new(t.mon_no_profiles)
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        } else {
                            for prof in profiles {
                                if ui
                                    .selectable_label(
                                        false,
                                        format!(
                                            "{} ({})",
                                            prof.name,
                                            layout_mode_label_i18n(prof.layout_mode, lang)
                                        ),
                                    )
                                    .clicked()
                                {
                                    actions.push(ViewAction::ApplyDisplayProfile(prof.id.clone()));
                                }
                            }
                        }
                    })
                    .response
                    .accessible_name("Display Profiles");

                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut state.new_profile_name)
                            .desired_width(110.0)
                            .hint_text(t.mon_profile_hint),
                    )
                    .accessible_name("New display profile name");
                let enter_save =
                    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (primary_button(ui, p, studio, t.mon_save_short, None)
                    .accessible_name("Save display profile")
                    .clicked()
                    || enter_save)
                    && !state.new_profile_name.trim().is_empty()
                {
                    let name = state.new_profile_name.trim().to_string();
                    state.new_profile_name.clear();
                    actions.push(ViewAction::SaveDisplayProfile(name));
                }
            });
        });
    });
}

/// Interactive `egui::Painter` proportional monitor canvas mapping virtual desktop bounds onto a
/// sunken studio well (handles negative monitor coordinates, HiDPI badges, and active titles).
#[allow(clippy::too_many_arguments)]
pub fn paint_spatial_monitor_canvas(
    ui: &mut Ui,
    size: egui::Vec2,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    monitors: &[MonitorInfo],
    assignments: &BTreeMap<String, MonitorAssignment>,
    wallpapers: &[Wallpaper],
    telemetry: &DaemonTelemetry,
    selected_monitor: &str,
    layout_mode: LayoutMode,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let (well_rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(well_rect, studio.radius_md(), p.surface_sunken);
    painter.rect_stroke(
        well_rect,
        studio.radius_md(),
        Stroke::new(studio.hairline(), p.border_card),
        StrokeKind::Inside,
    );

    if monitors.is_empty() {
        painter.text(
            well_rect.center(),
            Align2::CENTER_CENTER,
            "No active monitors reported",
            FontId::proportional(13.0),
            p.text_muted,
        );
        return;
    }

    // Compute virtual desktop bounding box (supporting negative left/top coordinates).
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for m in monitors {
        min_x = min_x.min(m.x);
        min_y = min_y.min(m.y);
        max_x = max_x.max(m.x.saturating_add(m.width as i32));
        max_y = max_y.max(m.y.saturating_add(m.height as i32));
    }
    let virt_w = (max_x - min_x).max(1) as f32;
    let virt_h = (max_y - min_y).max(1) as f32;

    let inner = well_rect.shrink2(vec2(10.0, 6.0));
    let scale = (inner.width() / virt_w).min(inner.height() / virt_h);
    let draw_w = virt_w * scale;
    let draw_h = virt_h * scale;
    let origin = pos2(
        inner.left() + (inner.width() - draw_w) * 0.5,
        inner.top() + (inner.height() - draw_h) * 0.5,
    );

    for (idx, m) in monitors.iter().enumerate() {
        let rx = origin.x + ((m.x - min_x) as f32) * scale;
        let ry = origin.y + ((m.y - min_y) as f32) * scale;
        let rw = ((m.width as f32) * scale).max(96.0).min(inner.width());
        let rh = ((m.height as f32) * scale).max(54.0).min(inner.height());
        let tile = Rect::from_min_size(pos2(rx, ry), vec2(rw, rh))
            .intersect(inner)
            .shrink(2.0);

        let id = ui.make_persistent_id(("monitor_tile", &m.monitor_key));
        let resp = ui.interact(tile, id, Sense::click());
        if resp.clicked() {
            actions.push(ViewAction::SelectMonitor(m.monitor_key.clone()));
        }

        let is_selected = m.monitor_key == selected_monitor || layout_mode != LayoutMode::PerDisplay;
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                format!("Monitor #{}: {}", idx + 1, m.friendly_name),
            )
        });
        let mon_tel = telemetry
            .monitors
            .iter()
            .find(|mt| mt.monitor_key == m.monitor_key);
        let is_paused = mon_tel.is_some_and(|mt| {
            matches!(
                mt.state,
                MonitorRuntimeState::Paused | MonitorRuntimeState::StoppedFreeMemory
            )
        });

        let tile_bg = if is_selected {
            p.accent_subtle
        } else if resp.hovered() {
            p.surface_elevated
        } else {
            p.surface
        };
        let tile_stroke = if is_selected {
            Stroke::new(2.0, p.focus_ring)
        } else if resp.hovered() {
            Stroke::new(1.5, p.accent_sky)
        } else {
            Stroke::new(1.0, p.border_card)
        };

        painter.rect_filled(tile, studio.radius_sm(), tile_bg);
        painter.rect_stroke(tile, studio.radius_sm(), tile_stroke, StrokeKind::Inside);

        // Top row: #index + Primary star + DPI badge
        let badge_txt = if m.is_primary {
            format!("#{} Primary", idx + 1)
        } else {
            format!("#{}", idx + 1)
        };
        painter.text(
            pos2(tile.left() + 6.0, tile.top() + 5.0),
            Align2::LEFT_TOP,
            badge_txt,
            FontId::proportional(11.0),
            if is_selected { p.on_accent_subtle } else { p.text },
        );

        let dpi_pct = (m.dpi_scale * 100.0).round() as u32;
        painter.text(
            pos2(tile.right() - 6.0, tile.top() + 5.0),
            Align2::RIGHT_TOP,
            format!("{dpi_pct}%"),
            FontId::monospace(10.5),
            p.text_muted,
        );

        // Center: Active wallpaper title (truncated)
        let active_title = assignments
            .get(&m.monitor_key)
            .and_then(|a| a.wallpaper_id.as_deref())
            .and_then(|wid| wallpapers.iter().find(|w| w.id == wid))
            .map(|w| w.title.as_str())
            .or_else(|| mon_tel.and_then(|mt| mt.wallpaper_title.as_deref()))
            .unwrap_or(t.mon_static_desktop);

        let max_chars = ((tile.width() - 12.0) / 6.5).max(8.0) as usize;
        let clipped_title = truncate_str(active_title, max_chars);
        painter.text(
            tile.center(),
            Align2::CENTER_CENTER,
            clipped_title,
            FontId::proportional(11.5),
            if is_selected {
                p.text
            } else {
                p.text_secondary
            },
        );

        // Bottom strip: resolution & refresh rate (+ paused dot)
        let bottom_bar = Rect::from_min_max(
            pos2(tile.left() + 1.0, (tile.bottom() - 16.0).max(tile.top() + 18.0)),
            pos2(tile.right() - 1.0, tile.bottom() - 1.0),
        );
        painter.rect_filled(bottom_bar, CornerRadius::same(2), p.overlay_bg);
        painter.text(
            pos2(bottom_bar.left() + 5.0, bottom_bar.center().y),
            Align2::LEFT_CENTER,
            format!("{}x{} · {}Hz", m.width, m.height, m.refresh_hz),
            FontId::monospace(10.0),
            p.overlay_fg,
        );
        if is_paused {
            painter.circle_filled(pos2(bottom_bar.right() - 7.0, bottom_bar.center().y), 3.5, p.warning);
        }

        resp.on_hover_text(format!(
            "Monitor #{}: {}\n{}x{} @ {}Hz ({}% DPI)\nActive: {}",
            idx + 1,
            m.friendly_name,
            m.width,
            m.height,
            m.refresh_hz,
            dpi_pct,
            active_title
        ));
    }
}

/// Full `Monitors` navigation view (`S02` expanded workspace + Display Profile manager).
#[allow(clippy::too_many_arguments)]
pub fn show_monitors_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    state: &mut MonitorsUiState,
    monitors: &[MonitorInfo],
    assignments: &BTreeMap<String, MonitorAssignment>,
    wallpapers: &[Wallpaper],
    telemetry: &DaemonTelemetry,
    profiles: &[DisplayProfile],
    selected_monitor: &str,
    layout_mode: LayoutMode,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;

                studio_page_header(ui, p, t.mon_page_title, t.mon_page_subtitle, |ui| {
                    if secondary_button(
                        ui,
                        p,
                        studio,
                        t.mon_identify_displays,
                        Some(Icon::Monitor),
                    )
                    .clicked()
                    {
                        actions.push(ViewAction::IdentifyMonitors);
                    }
                });

                // Large interactive spatial topology card
                studio_card(ui, p, studio, 16, |ui| {
                    ui.horizontal(|ui| {
                        section_heading(ui, p, t.mon_sec_topology);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut mode = layout_mode;
                            if segmented_control(
                                ui,
                                p,
                                studio,
                                &mut mode,
                                &[
                                    (
                                        LayoutMode::PerDisplay,
                                        t.mon_mode_per_display,
                                        Some(Icon::MonitorPerDisplay),
                                    ),
                                    (LayoutMode::Span, t.mon_mode_span, Some(Icon::MonitorSpan)),
                                    (LayoutMode::Clone, t.mon_mode_clone, Some(Icon::MonitorClone)),
                                ],
                            ) {
                                actions.push(ViewAction::SetLayoutMode(mode));
                            }
                        });
                    });
                    ui.add_space(10.0);

                    let canvas_w = ui.available_width().max(300.0);
                    paint_spatial_monitor_canvas(
                        ui,
                        vec2(canvas_w, 180.0),
                        p,
                        studio,
                        lang,
                        monitors,
                        assignments,
                        wallpapers,
                        telemetry,
                        selected_monitor,
                        layout_mode,
                        actions,
                    );
                });

                // Connected display detail cards
                section_heading(ui, p, t.mon_sec_connected);
                for (idx, m) in monitors.iter().enumerate() {
                    let is_selected = m.monitor_key == selected_monitor;
                    let mut frame = card_frame(p, studio, 14);
                    if is_selected {
                        frame = frame.stroke(Stroke::new(2.0, p.accent));
                    }
                    frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(format!("#{} {}", idx + 1, m.friendly_name))
                                            .size(14.5)
                                            .strong()
                                            .color(p.text),
                                    );
                                    if m.is_primary {
                                        status_pill(
                                            ui,
                                            studio,
                                            Icon::StarFilled,
                                            t.mon_primary_badge,
                                            p.accent_subtle,
                                            p.on_accent_subtle,
                                        );
                                    }
                                });
                                let short_key = if m.monitor_key.chars().count() > 34 {
                                    let head: String = m.monitor_key.chars().take(31).collect();
                                    format!("{head}…")
                                } else {
                                    m.monitor_key.clone()
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "{}x{} @ {}Hz · Pos ({}, {}) · DPI {}% · Key: {}",
                                        m.width,
                                        m.height,
                                        m.refresh_hz,
                                        m.x,
                                        m.y,
                                        (m.dpi_scale * 100.0).round() as u32,
                                        short_key
                                    ))
                                    .monospace()
                                    .size(12.0)
                                    .color(p.text_muted),
                                )
                                .on_hover_text(&m.monitor_key);
                                let assigned_title = assignments
                                    .get(&m.monitor_key)
                                    .and_then(|a| a.wallpaper_id.as_deref())
                                    .and_then(|wid| wallpapers.iter().find(|w| w.id == wid))
                                    .map(|w| w.title.as_str())
                                    .unwrap_or(t.mon_none_static);
                                ui.label(
                                    RichText::new(format!("{}: {assigned_title}", t.mon_active_wp))
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                            });

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if secondary_button(ui, p, studio, t.insp_clear, Some(Icon::Close))
                                    .accessible_name(format!("Clear Monitor #{}", idx + 1))
                                    .clicked()
                                {
                                    actions.push(ViewAction::ClearMonitor(
                                        MonitorTarget::Monitor(m.monitor_key.clone()),
                                    ));
                                }
                                if !is_selected
                                    && primary_button(ui, p, studio, t.mon_target_btn, None)
                                        .accessible_name(format!("Target Monitor #{}", idx + 1))
                                        .clicked()
                                {
                                    actions.push(ViewAction::SelectMonitor(m.monitor_key.clone()));
                                }
                            });
                        });
                    });
                }

                // Display Profiles CRUD card
                studio_card(ui, p, studio, 16, |ui| {
                    section_heading(ui, p, t.mon_sec_profiles);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(t.mon_profiles_desc)
                            .size(12.5)
                            .color(p.text_muted),
                    );
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut state.new_profile_name)
                                .desired_width(240.0)
                                .hint_text(t.mon_profile_hint),
                        )
                        .accessible_name("New display profile name");
                        if primary_button(ui, p, studio, t.mon_save_layout, Some(Icon::Plus))
                            .clicked()
                            && !state.new_profile_name.trim().is_empty()
                        {
                            let name = state.new_profile_name.trim().to_string();
                            state.new_profile_name.clear();
                            actions.push(ViewAction::SaveDisplayProfile(name));
                        }
                    });

                    ui.add_space(10.0);
                    if profiles.is_empty() {
                        ui.label(
                            RichText::new(t.mon_no_profiles)
                                .size(13.0)
                                .color(p.text_muted),
                        );
                    } else {
                        for prof in profiles {
                            Frame::new()
                                .fill(p.surface_elevated)
                                .stroke(Stroke::new(studio.hairline(), p.border))
                                .corner_radius(studio.radius_sm())
                                .inner_margin(Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(&prof.name)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(p.text),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} · {}",
                                                    layout_mode_label_i18n(prof.layout_mode, lang),
                                                    format_count(
                                                        prof.assignments.len(),
                                                        "monitor",
                                                        "monitors"
                                                    )
                                                ))
                                                .size(12.0)
                                                .color(p.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if danger_button(
                                                    ui,
                                                    p,
                                                    studio,
                                                    t.mon_delete,
                                                    Some(Icon::Trash),
                                                )
                                                .accessible_name(format!(
                                                    "Delete Profile: {}",
                                                    prof.name
                                                ))
                                                .clicked()
                                                {
                                                    actions.push(ViewAction::DeleteDisplayProfile(
                                                        prof.id.clone(),
                                                    ));
                                                }
                                                if primary_button(
                                                    ui,
                                                    p,
                                                    studio,
                                                    t.mon_apply_profile,
                                                    Some(Icon::Play),
                                                )
                                                .accessible_name(format!(
                                                    "Apply Profile: {}",
                                                    prof.name
                                                ))
                                                .clicked()
                                                {
                                                    actions.push(ViewAction::ApplyDisplayProfile(
                                                        prof.id.clone(),
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    }
                });

                ui.add_space(16.0);
            });
        });
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
