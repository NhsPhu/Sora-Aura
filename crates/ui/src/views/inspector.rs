//! S03 Live Right-Hand Wallpaper Inspector (`320px` / `288px`, slide-over drawer `< 960px`):
//! 16:9 preview, compat/missing recovery, Apply/Clear, alignment & X/Y offset, playback rate,
//! volume/mute, color grading, dynamic `WallpaperProperty` renderer (`color`, `slider`, `bool`,
//! `combo`, `text`, `file`), and `Reset to Defaults`.

use egui::{Color32, Frame, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use rwe_core::{
    Alignment, CompatStatus, LayoutMode, PlaybackOverride, PropertyType, UiLanguage, Wallpaper,
    WallpaperProperty,
};
use serde_json::json;

use crate::i18n::UiText;
use crate::icons::{Icon, paint_icon};
use crate::logic::{
    clamp_property_value, extract_color_rgb, extract_combo_options, extract_slider_constraints,
    format_bytes, format_resolution, format_timestamp_short,
};
use crate::theme::{StudioTheme, ThemePalette};
use crate::thumb_loader::ThumbnailManager;
use crate::views::ViewAction;
use crate::views::library::resolve_apply_target;
use crate::widgets::{
    collapsible_section_header, danger_button, hairline_divider, icon_button, mono_kv_row,
    paint_type_badge, primary_button, secondary_button, segmented_control, status_pill,
    toggle_switch,
};

/// Persistent collapsible section state for the `S03` Inspector panel.
/// `Scaling & Alignment`, `Playback & Audio`, and `Shader Properties` start expanded so users
/// reach playback/audio/shader sliders immediately; `Color Grading` starts collapsed to cut scroll.
#[derive(Debug, Clone)]
pub struct InspectorUiState {
    pub scaling_open: bool,
    pub playback_open: bool,
    pub color_grading_open: bool,
    pub properties_open: bool,
}

impl Default for InspectorUiState {
    fn default() -> Self {
        Self {
            scaling_open: true,
            playback_open: true,
            color_grading_open: false,
            properties_open: true,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_inspector_panel(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    insp_state: &mut InspectorUiState,
    wallpaper: Option<&Wallpaper>,
    override_cfg: &mut PlaybackOverride,
    properties: &mut [WallpaperProperty],
    selected_monitor_key: &str,
    selected_monitor_label: &str,
    layout_mode: LayoutMode,
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let Some(wp) = wallpaper else {
        ui.vertical_centered(|ui| {
            ui.add_space(48.0);
            let r = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover()).0;
            paint_icon(ui.painter(), r, Icon::Sliders, p.text_muted);
            ui.add_space(8.0);
            ui.label(RichText::new(t.insp_none_title).size(14.0).strong().color(p.text));
            ui.label(
                RichText::new(t.insp_none_desc)
                    .size(12.5)
                    .color(p.text_muted),
            );
        });
        return;
    };

    // Header bar: Inspector title + target display + close button
    Frame::new()
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(t.insp_title).size(15.0).strong().color(p.text));
                    ui.label(
                        RichText::new(format!("{}: {selected_monitor_label}", t.insp_target))
                            .size(12.0)
                            .color(p.accent_text),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, p, studio, Icon::Close, false, 28.0, t.insp_close_tip)
                        .clicked()
                    {
                        actions.push(ViewAction::CloseInspector);
                    }
                    if icon_button(
                        ui,
                        p,
                        studio,
                        if wp.is_favorite {
                            Icon::StarFilled
                        } else {
                            Icon::Star
                        },
                        wp.is_favorite,
                        28.0,
                        t.insp_fav_tip,
                    )
                    .clicked()
                    {
                        actions.push(ViewAction::ToggleFavorite(wp.id.clone()));
                    }
                });
            });
        });

    hairline_divider(ui, p);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;

                // 16:9 Live Preview framed on Pure Void (#000000) with crisp Sky Pulse border
                let preview_w = ui.available_width().max(180.0);
                let preview_h = (preview_w * 9.0 / 16.0).round();
                let (preview_rect, _) =
                    ui.allocate_exact_size(vec2(preview_w, preview_h), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(preview_rect, studio.radius_md(), p.surface_sunken);
                if let Some(tex_id) = thumbs.request_texture(wp) {
                    painter.image(
                        tex_id,
                        preview_rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                painter.rect_stroke(
                    preview_rect,
                    studio.radius_md(),
                    Stroke::new(studio.hairline(), p.accent_sky),
                    StrokeKind::Inside,
                );
                paint_type_badge(
                    painter,
                    pos2(preview_rect.left() + 8.0, preview_rect.top() + 8.0),
                    wp.kind,
                    p,
                    studio,
                );

                // Title & Compat Status Badge
                ui.label(RichText::new(&wp.title).size(15.0).strong().color(p.text));
                ui.horizontal(|ui| {
                    match wp.compat_status {
                        CompatStatus::Supported => status_pill(
                            ui,
                            studio,
                            Icon::CheckCircle,
                            t.insp_supported,
                            p.success_subtle,
                            p.on_success_subtle,
                        ),
                        CompatStatus::Partial => status_pill(
                            ui,
                            studio,
                            Icon::AlertTriangle,
                            t.insp_partial,
                            p.warning_subtle,
                            p.on_warning_subtle,
                        ),
                        CompatStatus::Unsupported => status_pill(
                            ui,
                            studio,
                            Icon::ErrorCircle,
                            t.insp_unsupported,
                            p.danger_subtle,
                            p.on_danger_subtle,
                        ),
                    }
                    if wp.is_missing {
                        status_pill(
                            ui,
                            studio,
                            Icon::AlertTriangle,
                            t.insp_file_missing,
                            p.danger_subtle,
                            p.on_danger_subtle,
                        );
                    }
                });

                if let Some(note) = wp.compat_note.as_deref() {
                    ui.label(RichText::new(note).size(12.0).color(p.warning));
                }

                // Missing file recovery controls
                if wp.is_missing {
                    ui.horizontal(|ui| {
                        if secondary_button(ui, p, studio, t.insp_relocate, Some(Icon::Folder))
                            .clicked()
                            && let Some(picked) = rfd::FileDialog::new().pick_file() {
                                actions.push(ViewAction::RelocateWallpaper {
                                    wallpaper_id: wp.id.clone(),
                                    new_path: picked,
                                });
                            }
                        if danger_button(ui, p, studio, t.insp_remove, Some(Icon::Trash)).clicked() {
                            actions.push(ViewAction::DeleteWallpaper(wp.id.clone()));
                        }
                    });
                }

                // Primary Actions: Apply to Selected Monitor / Clear
                ui.horizontal(|ui| {
                    let can_apply =
                        !wp.is_missing && wp.compat_status != CompatStatus::Unsupported;
                    ui.add_enabled_ui(can_apply, |ui| {
                        if primary_button(
                            ui,
                            p,
                            studio,
                            t.insp_apply_monitor,
                            Some(Icon::Play),
                        )
                        .clicked()
                        {
                            actions.push(ViewAction::ApplyWallpaper {
                                target: resolve_apply_target(selected_monitor_key, layout_mode),
                                wallpaper_id: wp.id.clone(),
                                layout_mode: Some(layout_mode),
                            });
                        }
                    });
                    if secondary_button(ui, p, studio, t.insp_clear, Some(Icon::Close))
                        .accessible_name("Clear monitor wallpaper")
                        .clicked()
                    {
                        actions.push(ViewAction::ClearMonitor(resolve_apply_target(
                            selected_monitor_key,
                            layout_mode,
                        )));
                    }
                });

                // Metadata readout
                mono_kv_row(
                    ui,
                    p,
                    t.insp_resolution,
                    &format_resolution(wp.width, wp.height),
                );
                mono_kv_row(ui, p, t.insp_file_size, &format_bytes(wp.file_size_bytes));
                mono_kv_row(ui, p, t.insp_added, &format_timestamp_short(&wp.created_at));

                hairline_divider(ui, p);

                // ============================================================
                // Scaling & Alignment (expanded by default)
                // ============================================================
                collapsible_section_header(
                    ui,
                    p,
                    studio,
                    t.insp_sec_scaling,
                    &mut insp_state.scaling_open,
                    None,
                );
                let mut ov_changed = false;
                let mut ov_release_commit = false;

                if insp_state.scaling_open {
                    if segmented_control(
                        ui,
                        p,
                        studio,
                        &mut override_cfg.alignment,
                        &[
                            (Alignment::Cover, t.insp_align_cover, None),
                            (Alignment::Contain, t.insp_align_contain, None),
                            (Alignment::Stretch, t.insp_align_stretch, None),
                            (Alignment::Center, t.insp_align_center, None),
                        ],
                    ) {
                        ov_changed = true;
                        ov_release_commit = true;
                    }

                    let (px_ch, px_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_pos_x,
                        &mut override_cfg.position_x,
                        -1.0..=1.0,
                        0.02,
                        |v| format!("{v:+.2}"),
                    );
                    ov_changed |= px_ch;
                    ov_release_commit |= px_rel;

                    let (py_ch, py_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_pos_y,
                        &mut override_cfg.position_y,
                        -1.0..=1.0,
                        0.02,
                        |v| format!("{v:+.2}"),
                    );
                    ov_changed |= py_ch;
                    ov_release_commit |= py_rel;
                }

                hairline_divider(ui, p);

                // ============================================================
                // Playback & Audio (expanded by default)
                // ============================================================
                collapsible_section_header(
                    ui,
                    p,
                    studio,
                    t.insp_sec_playback,
                    &mut insp_state.playback_open,
                    None,
                );
                if insp_state.playback_open {
                    let (rate_ch, rate_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_playback_rate,
                        &mut override_cfg.playback_rate,
                        0.25..=2.0,
                        0.05,
                        |v| format!("{v:.2}x"),
                    );
                    ov_changed |= rate_ch;
                    ov_release_commit |= rate_rel;

                    let mut vol_f = f32::from(override_cfg.volume);
                    let (vol_ch, vol_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_audio_volume,
                        &mut vol_f,
                        0.0..=100.0,
                        1.0,
                        |v| format!("{:.0}%", v.round()),
                    );
                    if vol_ch || vol_rel {
                        override_cfg.volume = vol_f.round().clamp(0.0, 100.0) as u8;
                        ov_changed |= vol_ch;
                        ov_release_commit |= vol_rel;
                    }

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.insp_mute_audio)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(
                                ui,
                                p,
                                &mut override_cfg.muted,
                                "Toggle: Mute Wallpaper Audio",
                            )
                            .changed()
                            {
                                ov_changed = true;
                                ov_release_commit = true;
                            }
                        });
                    });

                    if wp.supports_audio_fft {
                        let (gain_ch, gain_rel) = labeled_slider_f32(
                            ui,
                            p,
                            t.insp_audio_gain,
                            &mut override_cfg.audio_reactivity_gain,
                            0.0..=4.0,
                            0.05,
                            |v| format!("{v:.2}x"),
                        );
                        ov_changed |= gain_ch;
                        ov_release_commit |= gain_rel;
                    }
                }

                hairline_divider(ui, p);

                // ============================================================
                // Color Grading & Scheme Accent (collapsed by default for compact scrolling)
                // ============================================================
                let cg_badge = (!insp_state.color_grading_open).then_some(t.insp_color_controls_badge);
                collapsible_section_header(
                    ui,
                    p,
                    studio,
                    t.insp_sec_color,
                    &mut insp_state.color_grading_open,
                    cg_badge,
                );
                if insp_state.color_grading_open {
                    let (b_ch, b_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_brightness,
                        &mut override_cfg.brightness,
                        0.2..=2.0,
                        0.02,
                        |v| format!("{:.0}%", v * 100.0),
                    );
                    ov_changed |= b_ch;
                    ov_release_commit |= b_rel;

                    let (c_ch, c_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_contrast,
                        &mut override_cfg.contrast,
                        0.2..=2.0,
                        0.02,
                        |v| format!("{:.0}%", v * 100.0),
                    );
                    ov_changed |= c_ch;
                    ov_release_commit |= c_rel;

                    let (s_ch, s_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_saturation,
                        &mut override_cfg.saturation,
                        0.0..=2.0,
                        0.02,
                        |v| format!("{:.0}%", v * 100.0),
                    );
                    ov_changed |= s_ch;
                    ov_release_commit |= s_rel;

                    let (h_ch, h_rel) = labeled_slider_f32(
                        ui,
                        p,
                        t.insp_hue_shift,
                        &mut override_cfg.hue_deg,
                        -180.0..=180.0,
                        1.0,
                        |v| format!("{v:+.0} deg"),
                    );
                    ov_changed |= h_ch;
                    ov_release_commit |= h_rel;

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.insp_scheme_color)
                                .size(13.0)
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let resp = ui
                                .color_edit_button_rgb(&mut override_cfg.scheme_color_rgb)
                                .accessible_name("Scheme Color");
                            if resp.changed() {
                                ov_changed = true;
                            }
                            if resp.drag_stopped() {
                                ov_release_commit = true;
                            }
                        });
                    });
                }

                if ov_changed || ov_release_commit {
                    actions.push(ViewAction::UpdatePlaybackOverride {
                        wallpaper_id: wp.id.clone(),
                        override_cfg: override_cfg.clone().clamped(),
                        release_commit: ov_release_commit,
                    });
                }

                // ============================================================
                // Dynamic Shader / Wallpaper Properties (expanded by default)
                // ============================================================
                if !properties.is_empty() {
                    hairline_divider(ui, p);
                    let prop_badge = format!("{}", properties.len());
                    collapsible_section_header(
                        ui,
                        p,
                        studio,
                        t.insp_sec_shader_props,
                        &mut insp_state.properties_open,
                        Some(&prop_badge),
                    );
                    if insp_state.properties_open {
                        for prop in properties.iter_mut() {
                            render_dynamic_property(ui, p, studio, t, &wp.id, prop, actions);
                        }
                    }
                }

                hairline_divider(ui, p);

                // Reset to Defaults
                if secondary_button(ui, p, studio, t.insp_reset_defaults, Some(Icon::Reset)).clicked()
                {
                    actions.push(ViewAction::ResetWallpaperDefaults(wp.id.clone()));
                }

                ui.add_space(16.0);
            });
        });
}

fn render_dynamic_property(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    t: &UiText,
    wallpaper_id: &str,
    prop: &mut WallpaperProperty,
    actions: &mut Vec<ViewAction>,
) {
    match prop.prop_type {
        PropertyType::Color => {
            let mut rgb = extract_color_rgb(&prop.current_value);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resp = ui
                        .color_edit_button_rgb(&mut rgb)
                        .accessible_name(&prop.label);
                    let hex = format!(
                        "#{:02X}{:02X}{:02X}",
                        (rgb[0] * 255.0).round() as u8,
                        (rgb[1] * 255.0).round() as u8,
                        (rgb[2] * 255.0).round() as u8
                    );
                    ui.label(RichText::new(hex).monospace().size(11.5).color(p.accent_text));
                    if resp.changed() || resp.drag_stopped() {
                        let clamped = clamp_property_value(prop, json!(rgb));
                        prop.current_value = clamped.clone();
                        actions.push(ViewAction::UpdateWallpaperProperty {
                            wallpaper_id: wallpaper_id.to_string(),
                            prop_key: prop.prop_key.clone(),
                            value: clamped,
                            release_commit: resp.drag_stopped(),
                        });
                    }
                });
            });
        }
        PropertyType::Slider => {
            let (min, max, step) = extract_slider_constraints(prop);
            let mut val = prop
                .current_value
                .as_f64()
                .unwrap_or_else(|| prop.default_value.as_f64().unwrap_or(min))
                .clamp(min, max);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{val:.2}"))
                            .monospace()
                            .size(12.5)
                            .color(p.accent_text),
                    );
                });
            });
            let resp = ui
                .add(
                    egui::Slider::new(&mut val, min..=max)
                        .step_by(step)
                        .show_value(false),
                )
                .accessible_name(&prop.label);
            if resp.changed() || resp.drag_stopped() {
                let clamped = clamp_property_value(prop, json!(val));
                prop.current_value = clamped.clone();
                actions.push(ViewAction::UpdateWallpaperProperty {
                    wallpaper_id: wallpaper_id.to_string(),
                    prop_key: prop.prop_key.clone(),
                    value: clamped,
                    release_commit: resp.drag_stopped(),
                });
            }
        }
        PropertyType::Bool => {
            let mut flag = prop.current_value.as_bool().unwrap_or(false);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, p, &mut flag, &format!("Toggle: {}", prop.label))
                        .changed()
                    {
                        let val = json!(flag);
                        prop.current_value = val.clone();
                        actions.push(ViewAction::UpdateWallpaperProperty {
                            wallpaper_id: wallpaper_id.to_string(),
                            prop_key: prop.prop_key.clone(),
                            value: val,
                            release_commit: true,
                        });
                    }
                });
            });
        }
        PropertyType::Combo => {
            let options = extract_combo_options(prop);
            let current_val = prop.current_value.as_str().unwrap_or("").to_string();
            let selected_label = options
                .iter()
                .find(|(_, v)| v == &current_val)
                .map(|(l, _)| l.as_str())
                .unwrap_or(&current_val);
            ui.horizontal(|ui| {
                ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt(("prop_combo", wallpaper_id, &prop.prop_key))
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for (opt_label, opt_val) in &options {
                                if ui
                                    .selectable_label(current_val == *opt_val, opt_label)
                                    .clicked()
                                {
                                    let clamped = clamp_property_value(prop, json!(opt_val));
                                    prop.current_value = clamped.clone();
                                    actions.push(ViewAction::UpdateWallpaperProperty {
                                        wallpaper_id: wallpaper_id.to_string(),
                                        prop_key: prop.prop_key.clone(),
                                        value: clamped,
                                        release_commit: true,
                                    });
                                }
                            }
                        })
                        .response
                        .accessible_name(&prop.label);
                });
            });
        }
        PropertyType::Text => {
            let mut text = prop.current_value.as_str().unwrap_or("").to_string();
            ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
            let resp = ui
                .add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(ui.available_width()),
                )
                .accessible_name(&prop.label);
            if resp.changed() || resp.lost_focus() {
                let val = json!(text);
                prop.current_value = val.clone();
                actions.push(ViewAction::UpdateWallpaperProperty {
                    wallpaper_id: wallpaper_id.to_string(),
                    prop_key: prop.prop_key.clone(),
                    value: val,
                    release_commit: resp.lost_focus(),
                });
            }
        }
        PropertyType::File => {
            let mut path_str = prop.current_value.as_str().unwrap_or("").to_string();
            ui.label(RichText::new(&prop.label).size(13.0).color(p.text_secondary));
            ui.horizontal(|ui| {
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut path_str)
                            .desired_width((ui.available_width() - 86.0).max(80.0)),
                    )
                    .accessible_name(&prop.label);
                if resp.changed() || resp.lost_focus() {
                    let val = json!(path_str);
                    prop.current_value = val.clone();
                    actions.push(ViewAction::UpdateWallpaperProperty {
                        wallpaper_id: wallpaper_id.to_string(),
                        prop_key: prop.prop_key.clone(),
                        value: val,
                        release_commit: resp.lost_focus(),
                    });
                }
                if secondary_button(ui, p, studio, t.insp_browse, Some(Icon::Folder))
                    .accessible_name(format!("Browse {}", prop.label))
                    .clicked()
                    && let Some(picked) = rfd::FileDialog::new().pick_file() {
                        let s = picked.to_string_lossy().into_owned();
                        let val = json!(s);
                        prop.current_value = val.clone();
                        actions.push(ViewAction::UpdateWallpaperProperty {
                            wallpaper_id: wallpaper_id.to_string(),
                            prop_key: prop.prop_key.clone(),
                            value: val,
                            release_commit: true,
                        });
                    }
            });
        }
    }
}

fn labeled_slider_f32(
    ui: &mut Ui,
    p: &ThemePalette,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    format_val: impl Fn(f32) -> String,
) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.5).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format_val(*value))
                    .monospace()
                    .size(12.5)
                    .color(p.accent_text),
            );
        });
    });
    let resp = ui
        .add(
            egui::Slider::new(value, range)
                .step_by(step)
                .show_value(false),
        )
        .accessible_name(label);
    (resp.changed(), resp.drag_stopped())
}
