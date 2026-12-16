//! S01 Virtualized 16:9 Wallpaper Library Grid (`ScrollArea::show_rows` O(visible)),
//! opaque type badges, hover quick actions, active monitor pills, tag chips, and rich empty states.

use std::collections::BTreeMap;

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, pos2, vec2,
};
use rwe_core::ipc::MonitorTarget;
use rwe_core::{
    CompatStatus, LayoutMode, LibraryQuery, MonitorAssignment, MonitorInfo, UiLanguage, Wallpaper,
};

use crate::i18n::{UiText, wallpaper_kind_label};
use crate::icons::{Icon, paint_icon};
use crate::logic::{ResponsiveLayout, format_bytes, format_count, format_resolution};
use crate::theme::{StudioTheme, ThemePalette};
use crate::thumb_loader::ThumbnailManager;
use crate::views::ViewAction;
use crate::widgets::{
    filter_chip, paint_gradient_rounded_rect, paint_type_badge, primary_button, secondary_button,
    studio_card, with_token_alpha,
};

/// Renders the virtualized `S01` Library view.
#[allow(clippy::too_many_arguments)]
pub fn show_library_view(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    wallpapers: &[Wallpaper],
    filtered_indices: &[usize],
    all_tags: &[(String, usize)],
    query: &mut LibraryQuery,
    selected_wallpaper_id: Option<&str>,
    monitors: &[MonitorInfo],
    assignments: &BTreeMap<String, MonitorAssignment>,
    selected_monitor_key: &str,
    layout_mode: LayoutMode,
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    let t = UiText::for_lang(lang);
    let stage_pad = studio.tokens.layout.stage_padding as i8;

    // Optional top tag filter bar when tags exist
    if !all_tags.is_empty() || query.tag.is_some() || query.search.is_some() || query.kind.is_some() || query.favorites_only {
        Frame::new()
            .inner_margin(Margin {
                left: stage_pad,
                right: stage_pad,
                top: 10,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    ui.label(
                        RichText::new(format_count(
                            filtered_indices.len(),
                            t.lib_items_singular,
                            t.lib_items_plural,
                        ))
                        .monospace()
                        .size(12.0)
                        .color(p.text_muted),
                    );
                    for (tag, count) in all_tags.iter().take(10) {
                        let selected = query
                            .tag
                            .as_deref()
                            .is_some_and(|t_str| t_str.eq_ignore_ascii_case(tag));
                        if filter_chip(
                            ui,
                            p,
                            studio,
                            &format!("{tag} ({count})"),
                            None,
                            selected,
                        )
                        .accessible_name(format!("Tag: {tag}"))
                        .clicked()
                        {
                            query.tag = if selected { None } else { Some(tag.clone()) };
                        }
                    }

                    let has_any_filter = query.search.as_deref().is_some_and(|s| !s.is_empty())
                        || query.kind.is_some()
                        || query.tag.is_some()
                        || query.favorites_only;
                    if has_any_filter
                        && ui
                            .link(
                                RichText::new(t.lib_clear_filters)
                                    .size(12.5)
                                    .color(p.accent_text),
                            )
                            .clicked()
                    {
                        actions.push(ViewAction::ResetLibraryFilters);
                    }
                });
            });
    }

    // Empty states (`design-system.md` §6.11)
    if wallpapers.is_empty() {
        show_empty_library_state(ui, p, studio, t, actions);
        return;
    }
    if filtered_indices.is_empty() {
        show_no_matches_state(ui, p, studio, lang, t, query, actions);
        return;
    }

    // Virtualized 16:9 card grid via `ScrollArea::vertical().show_rows` (strict O(visible)!)
    let stage_width = ui.available_width();
    let (cols, card_w) = ResponsiveLayout::compute_grid_columns(stage_width, &studio.tokens.layout);
    let gutter = studio.tokens.layout.grid_gutter;
    let thumb_h = (card_w * 9.0 / 16.0).round();
    let footer_h = 52.0;
    let card_h = thumb_h + footer_h;
    let total_rows = filtered_indices.len().div_ceil(cols);

    egui::ScrollArea::vertical()
        .id_salt("library_virtual_grid")
        .auto_shrink([false, false])
        .show_rows(ui, card_h + gutter, total_rows, |ui, row_range| {
            Frame::new()
                .inner_margin(Margin::symmetric(stage_pad, 8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = gutter;

                    for row in row_range {
                        let start = row * cols;
                        let end = (start + cols).min(filtered_indices.len());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gutter;
                            for &wp_idx in &filtered_indices[start..end] {
                                let wp = &wallpapers[wp_idx];
                                let is_selected = selected_wallpaper_id == Some(wp.id.as_str());
                                let active_badge =
                                    active_monitor_badge(&wp.id, monitors, assignments);
                                render_wallpaper_card(
                                    ui,
                                    p,
                                    studio,
                                    lang,
                                    t,
                                    wp,
                                    vec2(card_w, card_h),
                                    thumb_h,
                                    is_selected,
                                    active_badge.as_deref(),
                                    selected_monitor_key,
                                    layout_mode,
                                    thumbs,
                                    actions,
                                );
                            }
                        });
                    }
                    // Reserve bottom clearance so keyboard focus is never obscured by playlist dock.
                    ui.add_space(16.0);
                });
        });
}

#[allow(clippy::too_many_arguments)]
fn render_wallpaper_card(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    t: &UiText,
    wp: &Wallpaper,
    card_size: egui::Vec2,
    thumb_h: f32,
    is_selected: bool,
    active_badge: Option<&str>,
    selected_monitor_key: &str,
    layout_mode: LayoutMode,
    thumbs: &mut ThumbnailManager,
    actions: &mut Vec<ViewAction>,
) {
    let (card_rect, card_resp) = ui.allocate_exact_size(card_size, Sense::click());
    card_resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Wallpaper: {}", wp.title),
        )
    });
    let hovered = card_resp.hovered()
        || ui.rect_contains_pointer(card_rect);

    let thumb_rect = Rect::from_min_size(card_rect.min, vec2(card_rect.width(), thumb_h));
    let footer_rect = Rect::from_min_max(
        pos2(card_rect.left(), thumb_rect.bottom()),
        card_rect.max,
    );

    let is_active = active_badge.is_some();
    let card_radius = studio.radius_lg(); // Crisp 12px card radius

    let bg = if is_selected {
        p.surface_elevated
    } else {
        p.surface
    };
    let border_stroke = if is_active {
        Stroke::new(2.0, p.focus_ring)
    } else if is_selected {
        Stroke::new(2.0, p.accent)
    } else if hovered {
        Stroke::new(1.5, p.accent_sky)
    } else {
        Stroke::new(studio.hairline(), p.border_card)
    };

    let painter = ui.painter();
    painter.rect_filled(card_rect, card_radius, bg);

    // 16:9 Thumbnail area (locked height before decode -> zero layout shift!)
    let top_radius = CornerRadius {
        nw: studio.tokens.radius.lg,
        ne: studio.tokens.radius.lg,
        sw: 0,
        se: 0,
    };

    if wp.is_missing || wp.compat_status == CompatStatus::Unsupported {
        painter.rect_filled(thumb_rect, top_radius, p.danger_subtle);
        let ic_rect = Rect::from_center_size(
            pos2(thumb_rect.center().x, thumb_rect.center().y - 8.0),
            vec2(24.0, 24.0),
        );
        paint_icon(painter, ic_rect, Icon::AlertTriangle, p.danger);
        let msg = if wp.is_missing {
            t.lib_file_missing
        } else {
            t.lib_unsupported
        };
        painter.text(
            pos2(thumb_rect.center().x, thumb_rect.center().y + 14.0),
            Align2::CENTER_CENTER,
            msg,
            FontId::proportional(12.0),
            p.on_danger_subtle,
        );
    } else if let Some(tex_id) = thumbs.request_texture(wp) {
        painter.rect_filled(thumb_rect, top_radius, p.surface_sunken);
        painter.image(
            tex_id,
            thumb_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        // Static Pure Void (#000000) placeholder (zero shimmer/spinner loop!)
        painter.rect_filled(thumb_rect, top_radius, p.surface_sunken);
        let ic_rect = Rect::from_center_size(thumb_rect.center(), vec2(22.0, 22.0));
        paint_icon(painter, ic_rect, crate::icons::icon_for_kind(wp.kind), p.text_muted);
    }

    // Top-left opaque Type Badge (icon + label)
    paint_type_badge(
        painter,
        pos2(thumb_rect.left() + 8.0, thumb_rect.top() + 8.0),
        wp.kind,
        p,
        studio,
    );

    // Top-right Active Monitor indicator pill ([M1] / [ALL]: #00174B fill + #8CE7FF text + #003EA8 border)
    if let Some(badge) = active_badge {
        let galley =
            painter.layout_no_wrap(badge.to_string(), FontId::monospace(11.0), p.on_accent_subtle);
        let pill = Rect::from_min_size(
            pos2(thumb_rect.right() - galley.size().x - 18.0, thumb_rect.top() + 8.0),
            vec2(galley.size().x + 10.0, 20.0),
        );
        painter.rect_filled(pill, studio.radius_xs(), p.accent_subtle);
        painter.rect_stroke(
            pill,
            studio.radius_xs(),
            Stroke::new(studio.hairline(), p.accent_royal),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(pill.left() + 5.0, pill.center().y - galley.size().y * 0.5),
            galley,
            p.on_accent_subtle,
        );
        // Crisp 2px Sky Pulse bar at thumbnail bottom edge when active
        painter.rect_filled(
            Rect::from_min_max(
                pos2(thumb_rect.left(), thumb_rect.bottom() - 2.0),
                thumb_rect.max,
            ),
            CornerRadius::ZERO,
            p.accent_sky,
        );
    }

    // Hover action bar inside bottom-right of thumbnail (`Apply`, `Favorite`, `Delete`)
    let mut clicked_overlay_action = false;
    if hovered || wp.is_favorite {
        let btn_y = thumb_rect.bottom() - 30.0;
        let fav_rect = Rect::from_min_size(pos2(thumb_rect.right() - 32.0, btn_y), vec2(24.0, 24.0));
        let fav_resp = ui.interact(fav_rect, ui.make_persistent_id(("card_fav", &wp.id)), Sense::click());
        fav_resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                ui.is_enabled(),
                format!("Favorite: {}", wp.title),
            )
        });
        painter.rect_filled(fav_rect, studio.radius_xs(), p.overlay_bg);
        paint_icon(
            painter,
            fav_rect.shrink(5.0),
            if wp.is_favorite { Icon::StarFilled } else { Icon::Star },
            if wp.is_favorite { p.warning } else { p.overlay_fg },
        );
        if fav_resp.clicked() {
            clicked_overlay_action = true;
            actions.push(ViewAction::ToggleFavorite(wp.id.clone()));
        }
        fav_resp.on_hover_text(if wp.is_favorite {
            t.lib_remove_fav_tip
        } else {
            t.lib_add_fav_tip
        });

        if hovered {
            // Delete button
            let del_rect = Rect::from_min_size(pos2(fav_rect.left() - 28.0, btn_y), vec2(24.0, 24.0));
            let del_resp = ui.interact(del_rect, ui.make_persistent_id(("card_del", &wp.id)), Sense::click());
            del_resp.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    ui.is_enabled(),
                    format!("Remove: {}", wp.title),
                )
            });
            painter.rect_filled(del_rect, studio.radius_xs(), p.overlay_bg);
            paint_icon(
                painter,
                del_rect.shrink(5.0),
                Icon::Trash,
                if del_resp.hovered() { p.danger } else { p.overlay_fg },
            );
            if del_resp.clicked() {
                clicked_overlay_action = true;
                actions.push(ViewAction::DeleteWallpaper(wp.id.clone()));
            }
            del_resp.on_hover_text(t.lib_remove_tip);

            // Quick Apply pill button (only for supported, non-missing items)
            if !wp.is_missing && wp.compat_status != CompatStatus::Unsupported {
                let apply_galley = painter.layout_no_wrap(
                    t.lib_apply.to_string(),
                    FontId::proportional(11.5),
                    p.on_accent,
                );
                let apply_w = (apply_galley.size().x + 30.0).max(66.0);
                let apply_rect =
                    Rect::from_min_size(pos2(thumb_rect.left() + 8.0, btn_y), vec2(apply_w, 24.0));
                let apply_resp = ui.interact(
                    apply_rect,
                    ui.make_persistent_id(("card_apply", &wp.id)),
                    Sense::click(),
                );
                apply_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        ui.is_enabled(),
                        format!("Quick Apply: {}", wp.title),
                    )
                });
                let (g_start, g_end, g_stroke) = if apply_resp.hovered() {
                    (p.accent, p.accent_hover, Stroke::new(1.0, p.accent_sky))
                } else {
                    (p.accent, p.accent_pressed, Stroke::new(1.0, p.accent_hover))
                };
                paint_gradient_rounded_rect(
                    painter,
                    apply_rect,
                    f32::from(studio.tokens.radius.sm),
                    g_start,
                    g_end,
                );
                painter.rect_stroke(apply_rect, studio.radius_sm(), g_stroke, StrokeKind::Inside);
                paint_icon(
                    painter,
                    Rect::from_center_size(
                        pos2(apply_rect.left() + 13.0, apply_rect.center().y),
                        vec2(11.0, 11.0),
                    ),
                    Icon::Play,
                    p.on_accent,
                );
                painter.galley(
                    pos2(
                        apply_rect.left() + 23.0,
                        apply_rect.center().y - apply_galley.size().y * 0.5,
                    ),
                    apply_galley,
                    p.on_accent,
                );
                if apply_resp.clicked() {
                    clicked_overlay_action = true;
                    actions.push(ViewAction::ApplyWallpaper {
                        target: resolve_apply_target(selected_monitor_key, layout_mode),
                        wallpaper_id: wp.id.clone(),
                        layout_mode: Some(layout_mode),
                    });
                }
            }
        }
    }

    // Footer: 1-line truncated title + resolution & file size metadata in mono-sm
    let max_title_chars = ((footer_rect.width() - 20.0) / 7.2).max(10.0) as usize;
    let clipped_title = if wp.title.chars().count() > max_title_chars {
        let mut s: String = wp.title.chars().take(max_title_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        wp.title.clone()
    };
    painter.text(
        pos2(footer_rect.left() + 10.0, footer_rect.top() + 10.0),
        Align2::LEFT_TOP,
        clipped_title,
        FontId::proportional(13.5),
        p.text,
    );

    let meta = format!(
        "{} · {}",
        format_resolution(wp.width, wp.height),
        format_bytes(wp.file_size_bytes)
    );
    painter.text(
        pos2(footer_rect.left() + 10.0, footer_rect.bottom() - 10.0),
        Align2::LEFT_BOTTOM,
        meta,
        FontId::monospace(11.5),
        p.text_muted,
    );

    // Luminous selection/active halo + crisp outer stroke drawn inside bounds (never shifts layout)
    if is_selected || is_active {
        painter.rect_stroke(
            card_rect.shrink(1.75),
            CornerRadius::same(studio.tokens.radius.lg.saturating_sub(1)),
            Stroke::new(0.85, with_token_alpha(p.accent_cyan, 145)),
            StrokeKind::Inside,
        );
    } else if p.is_dark {
        // Whisper-thin top specular hairline on resting cards
        let inset = f32::from(studio.tokens.radius.lg);
        painter.line_segment(
            [
                pos2(card_rect.left() + inset, card_rect.top() + 1.0),
                pos2(card_rect.right() - inset, card_rect.top() + 1.0),
            ],
            Stroke::new(1.0, with_token_alpha(p.accent_cyan, 34)),
        );
    }
    painter.rect_stroke(card_rect, card_radius, border_stroke, StrokeKind::Inside);

    if card_resp.double_clicked()
        && !clicked_overlay_action
        && !wp.is_missing
        && wp.compat_status != CompatStatus::Unsupported
    {
        actions.push(ViewAction::SelectWallpaper(wp.id.clone()));
        actions.push(ViewAction::ApplyWallpaper {
            target: resolve_apply_target(selected_monitor_key, layout_mode),
            wallpaper_id: wp.id.clone(),
            layout_mode: Some(layout_mode),
        });
    } else if card_resp.clicked() && !clicked_overlay_action {
        actions.push(ViewAction::SelectWallpaper(wp.id.clone()));
    }

    card_resp.on_hover_text(format!(
        "{}\n{} · {}\n{}",
        wp.title,
        wallpaper_kind_label(wp.kind, lang),
        format_bytes(wp.file_size_bytes),
        t.lib_card_hint
    ));
}

fn show_empty_library_state(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    t: &UiText,
    actions: &mut Vec<ViewAction>,
) {
    ui.centered_and_justified(|ui| {
        studio_card(ui, p, studio, 24, |ui| {
            ui.set_max_width(420.0);
            ui.vertical_centered(|ui| {
                let ic_rect = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover()).0;
                paint_icon(ui.painter(), ic_rect, Icon::StaticImage, p.text_muted);
                ui.add_space(10.0);
                ui.label(
                    RichText::new(t.lib_empty_title)
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t.lib_empty_desc)
                        .size(13.0)
                        .color(p.text_secondary),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, p, studio, t.lib_import_media, Some(Icon::Plus)).clicked()
                    {
                        actions.push(ViewAction::OpenImportModal);
                    }
                    if secondary_button(
                        ui,
                        p,
                        studio,
                        t.lib_load_shaders,
                        Some(Icon::ShaderSpark),
                    )
                    .clicked()
                    {
                        actions.push(ViewAction::LoadBundledShaders);
                    }
                });
            });
        });
    });
}

fn show_no_matches_state(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    lang: UiLanguage,
    t: &UiText,
    query: &LibraryQuery,
    actions: &mut Vec<ViewAction>,
) {
    ui.centered_and_justified(|ui| {
        studio_card(ui, p, studio, 20, |ui| {
            ui.set_max_width(380.0);
            ui.vertical_centered(|ui| {
                let ic_rect = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover()).0;
                paint_icon(ui.painter(), ic_rect, Icon::Search, p.text_muted);
                ui.add_space(8.0);
                let search_part = query
                    .search
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| format!(" '{s}'"))
                    .unwrap_or_default();
                let kind_part = query
                    .kind
                    .map(|k| format!(" ({})", wallpaper_kind_label(k, lang)))
                    .unwrap_or_default();
                ui.label(
                    RichText::new(format!("{}{search_part}{kind_part}", t.lib_no_matches))
                        .size(15.0)
                        .strong()
                        .color(p.text),
                );
                ui.add_space(10.0);
                if primary_button(ui, p, studio, t.lib_reset_filters, Some(Icon::Reset)).clicked() {
                    actions.push(ViewAction::ResetLibraryFilters);
                }
            });
        });
    });
}

fn active_monitor_badge(
    wallpaper_id: &str,
    monitors: &[MonitorInfo],
    assignments: &BTreeMap<String, MonitorAssignment>,
) -> Option<String> {
    let mut matched = Vec::new();
    for (idx, m) in monitors.iter().enumerate() {
        if assignments
            .get(&m.monitor_key)
            .and_then(|a| a.wallpaper_id.as_deref())
            == Some(wallpaper_id)
        {
            matched.push(idx + 1);
        }
    }
    if matched.is_empty() {
        None
    } else if monitors.len() > 1 && matched.len() == monitors.len() {
        Some("ALL".to_string())
    } else if matched.len() == 1 {
        Some(format!("M{}", matched[0]))
    } else {
        Some(
            matched
                .iter()
                .map(|i| format!("M{i}"))
                .collect::<Vec<_>>()
                .join("+"),
        )
    }
}

pub fn resolve_apply_target(selected_monitor_key: &str, layout_mode: LayoutMode) -> MonitorTarget {
    match layout_mode {
        LayoutMode::PerDisplay => {
            if selected_monitor_key.is_empty() {
                MonitorTarget::Primary
            } else {
                MonitorTarget::Monitor(selected_monitor_key.to_string())
            }
        }
        LayoutMode::Span | LayoutMode::Clone => MonitorTarget::All,
    }
}
