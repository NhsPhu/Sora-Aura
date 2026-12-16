//! Reusable Sora Aura widgets adhering strictly to `ThemePalette` tokens:
//! zero hardcoded hex colors, zero backdrop blur, zero card drop shadows, crisp 1px borders,
//! and zero-bloat GPU vertex-color gradient meshes for primary CTAs.

use egui::epaint::{Mesh, RectShape, Shadow, Vertex, WHITE_UV};
use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Frame, IconData, Margin, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2,
    vec2,
};
use rwe_core::WallpaperKind;

use crate::icons::{Icon, icon_for_kind, paint_icon};
use crate::theme::{StudioTheme, ThemePalette};

/// Official embedded 256x256 RGBA Sora Aura logo PNG used for window icon, sidebar, and About card.
pub const SORA_AURA_LOGO_PNG: &[u8] = include_bytes!("../../../assets/icons/sora_aura_256.png");

/// Decodes the embedded Sora Aura PNG logo into `(rgba, width, height)`.
pub fn decode_sora_aura_logo_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(SORA_AURA_LOGO_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    let rgba = img.into_raw();
    if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    Some((rgba, width, height))
}

/// Builds native window `egui::IconData` from the embedded 256x256 Sora Aura PNG logo.
pub fn load_sora_aura_icon_data() -> Option<IconData> {
    let (rgba, width, height) = decode_sora_aura_logo_rgba()?;
    Some(IconData {
        rgba,
        width,
        height,
    })
}

/// Uploads the embedded Sora Aura logo once into an `egui::TextureHandle` (`TextureOptions::LINEAR`).
pub fn load_sora_aura_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let (rgba, width, height) = decode_sora_aura_logo_rgba()?;
    let color_image = ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba);
    Some(ctx.load_texture("sora_aura_brand_logo", color_image, TextureOptions::LINEAR))
}

/// Paints the real Sora Aura logo badge clipped to `corner_radius` with a subtle Ice Cyan glow ring.
/// Falls back cleanly to the vector emblem if `logo_tex` is unavailable.
pub fn paint_sora_aura_logo(
    painter: &egui::Painter,
    rect: Rect,
    p: &ThemePalette,
    logo_tex: Option<&TextureHandle>,
    corner_radius: CornerRadius,
) {
    let halo_radius = CornerRadius::same(corner_radius.nw.saturating_add(2));
    // Soft outer Ice Cyan ambient glow ring (zero blur, pure crisp concentric geometry)
    painter.rect_filled(
        rect.expand(1.5),
        halo_radius,
        with_token_alpha(p.accent_cyan, if p.is_dark { 38 } else { 22 }),
    );
    painter.rect_filled(rect, corner_radius, p.surface_sunken);

    if let Some(tex) = logo_tex {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.add(Shape::Rect(
            RectShape::filled(rect, corner_radius, Color32::WHITE).with_texture(tex.id(), uv),
        ));
    } else {
        paint_aura_emblem(painter, rect.shrink(2.0), p);
    }

    painter.rect_stroke(
        rect,
        corner_radius,
        Stroke::new(
            1.0,
            with_token_alpha(p.accent_cyan, if p.is_dark { 150 } else { 110 }),
        ),
        StrokeKind::Inside,
    );
}

/// Returns `color` with its alpha channel replaced (strictly preserving token RGB).
#[inline]
pub fn with_token_alpha(color: Color32, alpha: u8) -> Color32 {
    let [r, g, b, _] = color.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// Grouped section panel container (`surface_section` `#0F131D`, `1px border` `#1E2433`, `14px` radius, `Shadow::NONE`).
pub fn card_frame(p: &ThemePalette, studio: &StudioTheme, padding: i8) -> Frame {
    Frame::new()
        .fill(p.surface_section)
        .stroke(Stroke::new(studio.hairline(), p.border_card))
        .corner_radius(CornerRadius::same(studio.tokens.radius.lg.saturating_add(2)))
        .inner_margin(Margin::same(padding))
        .shadow(Shadow::NONE)
}

/// Luminous Dark OLED studio card: `card_frame` + whisper-thin 1px Ice Cyan top specular hairline
/// (`rgba(140, 231, 255, 0.14)` in Dark mode) painted cleanly inside the card's top rim.
pub fn studio_card<R>(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    padding: i8,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let resp = card_frame(p, studio, padding).show(ui, add_contents);
    if ui.is_rect_visible(resp.response.rect) {
        let r = resp.response.rect;
        let inset = f32::from(studio.tokens.radius.lg.saturating_add(2));
        if r.width() > inset * 2.5 {
            let sheen = if p.is_dark {
                with_token_alpha(p.accent_cyan, 36)
            } else {
                with_token_alpha(p.on_accent, 180)
            };
            ui.painter().line_segment(
                [pos2(r.left() + inset, r.top() + 1.0), pos2(r.right() - inset, r.top() + 1.0)],
                Stroke::new(1.0, sheen),
            );
        }
    }
    resp
}

/// Unified flagship Studio page header across all 7 views:
/// crisp `22px` semibold title + muted subtitle + right-aligned action toolbar/pills +
/// whisper-thin Ice-Cyan-to-Border horizontal gradient hairline divider.
pub fn studio_page_header(
    ui: &mut Ui,
    p: &ThemePalette,
    title: &str,
    subtitle: &str,
    add_right: impl FnOnce(&mut Ui),
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(RichText::new(title).size(22.0).strong().color(p.text));
            if !subtitle.is_empty() {
                ui.label(RichText::new(subtitle).size(12.5).color(p.text_muted));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            add_right(ui);
        });
    });
    ui.add_space(4.0);
    gradient_hairline_divider(ui, p);
}

/// Whisper-thin 1px horizontal divider with subtle Ice Cyan luminous start fading into `palette.border`.
pub fn gradient_hairline_divider(ui: &mut Ui, p: &ThemePalette) {
    let avail = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 2.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let y = rect.center().y;
        let painter = ui.painter();
        let accent_end = (rect.left() + avail * 0.28).min(rect.right());
        let accent_col = if p.is_dark {
            with_token_alpha(p.accent_sky, 110)
        } else {
            with_token_alpha(p.accent, 90)
        };
        painter.line_segment([pos2(rect.left(), y), pos2(accent_end, y)], Stroke::new(1.0, accent_col));
        painter.line_segment(
            [pos2(accent_end, y), pos2(rect.right(), y)],
            Stroke::new(1.0, p.border),
        );
    }
}

/// Paints the fallback luminous Sora Aura diamond brand mark with soft concentric radial cyan rings
/// (zero blur, pure crisp vector geometry).
pub fn paint_aura_emblem(painter: &egui::Painter, rect: Rect, p: &ThemePalette) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    // Soft concentric radial halo rings
    painter.circle_filled(c, r * 1.12, with_token_alpha(p.accent, if p.is_dark { 36 } else { 24 }));
    painter.circle_filled(c, r * 0.86, p.accent_subtle);
    painter.circle_stroke(c, r * 0.84, Stroke::new(1.0, p.accent_royal));
    // Crisp 4-point luminous diamond core
    let outer = r * 0.64;
    let diamond = vec![
        pos2(c.x, c.y - outer),
        pos2(c.x + outer, c.y),
        pos2(c.x, c.y + outer),
        pos2(c.x - outer, c.y),
    ];
    painter.add(Shape::convex_polygon(diamond, p.accent, Stroke::NONE));
    let inner = r * 0.34;
    let core = vec![
        pos2(c.x, c.y - inner),
        pos2(c.x + inner, c.y),
        pos2(c.x, c.y + inner),
        pos2(c.x - inner, c.y),
    ];
    painter.add(Shape::convex_polygon(core, p.accent_cyan, Stroke::NONE));
}

/// Refined sidebar navigation rail item:
/// smooth `8px` rounded hover pill, glowing 3px vertical Electric-Blue-to-Ice-Cyan accent bar
/// on the left when active + soft translucent blue tint fill (`rgba(41, 108, 255, 0.16)`).
#[allow(clippy::too_many_arguments)]
pub fn nav_rail_item(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Icon,
    active: bool,
    compact: bool,
) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Nav: {label}"),
        )
    });
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let radius = studio.radius_md();
        let bg = if active {
            if p.is_dark {
                with_token_alpha(p.focus_ring, 42)
            } else {
                p.accent_subtle
            }
        } else if resp.hovered() {
            p.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        let fg = if active {
            p.on_accent_subtle
        } else if resp.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        painter.rect_filled(rect, radius, bg);
        if active {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(studio.hairline(), with_token_alpha(p.accent_sky, if p.is_dark { 115 } else { 150 })),
                StrokeKind::Inside,
            );
            // Glowing 3px vertical Electric-Blue-to-Ice-Cyan accent pill bar on left edge
            let bar = Rect::from_min_size(
                pos2(rect.left() + 2.0, rect.top() + 7.0),
                vec2(studio.tokens.border_width.active_bar, rect.height() - 14.0),
            );
            paint_gradient_rounded_rect(painter, bar, 2.0, p.accent_cyan, p.accent);
        }
        if compact {
            paint_icon(
                painter,
                Rect::from_center_size(rect.center(), vec2(18.0, 18.0)),
                icon,
                fg,
            );
        } else {
            paint_icon(
                painter,
                Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(16.0, 16.0)),
                icon,
                fg,
            );
            painter.text(
                pos2(rect.left() + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(13.5),
                fg,
            );
        }
    }
    if compact {
        resp.on_hover_text(label)
    } else {
        resp
    }
}

/// Prominent glowing toggle pill for global Lock Layout (`Icon::Lock` / `Icon::Unlock`).
#[allow(clippy::too_many_arguments)]
pub fn lock_toggle_pill(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    locked: bool,
    label: &str,
    a11y_label: &str,
    tooltip: &str,
) -> Response {
    let icon = if locked { Icon::Lock } else { Icon::Unlock };
    let font = FontId::proportional(13.0);
    let fg = if locked {
        p.on_warning_subtle
    } else {
        p.text
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = vec2(galley.size().x + 40.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), a11y_label));

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let rad = studio.radius_pill();
        let (fill, stroke, text_col) = if locked {
            (
                p.warning_subtle,
                Stroke::new(1.5, p.warning),
                p.on_warning_subtle,
            )
        } else if resp.hovered() {
            (
                p.surface_hover,
                Stroke::new(1.0, p.accent_sky),
                p.text,
            )
        } else {
            (
                p.surface_elevated,
                Stroke::new(studio.hairline(), p.border_strong),
                p.text_secondary,
            )
        };
        painter.rect_filled(rect, rad, fill);
        painter.rect_stroke(rect, rad, stroke, StrokeKind::Inside);
        if locked && p.is_dark {
            // Subtle warm top specular sheen when locked
            painter.line_segment(
                [
                    pos2(rect.left() + 14.0, rect.top() + 1.5),
                    pos2(rect.right() - 14.0, rect.top() + 1.5),
                ],
                Stroke::new(1.0, with_token_alpha(p.warning, 95)),
            );
        }
        let ic_rect = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(14.0, 14.0));
        paint_icon(painter, ic_rect, icon, text_col);
        painter.galley(
            pos2(rect.left() + 29.0, rect.center().y - galley.size().y * 0.5),
            galley,
            text_col,
        );
    }

    resp.on_hover_text(tooltip)
}

/// Elevated panel/modal frame (`surface_elevated`, `1px border_strong`).
pub fn modal_frame(p: &ThemePalette, studio: &StudioTheme) -> Frame {
    Frame::new()
        .fill(p.surface_elevated)
        .stroke(Stroke::new(studio.hairline(), p.border_strong))
        .corner_radius(studio.radius_lg())
        .inner_margin(Margin::same(16))
        .shadow(studio.tokens.shadow.modal_rust.to_egui_shadow())
}

/// Linearly interpolates two opaque `Color32` colors.
fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab, aa] = a.to_array();
    let [br, bg, bb, ba] = b.to_array();
    let lerp = |x: u8, y: u8| -> u8 { (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(lerp(ar, br), lerp(ag, bg), lerp(ab, bb), lerp(aa, ba))
}

/// Paints a zero-bloat GPU vertex-color diagonal gradient inside a rounded rectangle
/// (21 vertices / 20 triangles — zero blur, zero extra render passes, crisp corners).
pub fn paint_gradient_rounded_rect(
    painter: &egui::Painter,
    rect: Rect,
    radius: f32,
    start_col: Color32,
    end_col: Color32,
) {
    let w = rect.width();
    let h = rect.height();
    if w <= 0.5 || h <= 0.5 {
        return;
    }
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let color_at = |pt: egui::Pos2| -> Color32 {
        let u = ((pt.x - rect.left()) / w).clamp(0.0, 1.0);
        let v = ((pt.y - rect.top()) / h).clamp(0.0, 1.0);
        lerp_color(start_col, end_col, u * 0.65 + v * 0.35)
    };

    let mut mesh = Mesh::default();
    let center = rect.center();
    mesh.vertices.push(Vertex {
        pos: center,
        uv: WHITE_UV,
        color: color_at(center),
    });

    const SEGMENTS: usize = 4;
    let corners = [
        // Top-right: -PI/2 -> 0
        (
            pos2(rect.right() - r, rect.top() + r),
            -std::f32::consts::FRAC_PI_2,
            0.0_f32,
        ),
        // Bottom-right: 0 -> PI/2
        (
            pos2(rect.right() - r, rect.bottom() - r),
            0.0_f32,
            std::f32::consts::FRAC_PI_2,
        ),
        // Bottom-left: PI/2 -> PI
        (
            pos2(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        // Top-left: PI -> 3*PI/2
        (
            pos2(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            std::f32::consts::PI * 1.5,
        ),
    ];

    for (cc, a0, a1) in corners {
        for i in 0..=SEGMENTS {
            let frac = (i as f32) / (SEGMENTS as f32);
            let angle = a0 + (a1 - a0) * frac;
            let pt = pos2(cc.x + angle.cos() * r, cc.y + angle.sin() * r);
            mesh.vertices.push(Vertex {
                pos: pt,
                uv: WHITE_UV,
                color: color_at(pt),
            });
        }
    }

    let perimeter_len = (mesh.vertices.len() - 1) as u32;
    for i in 0..perimeter_len {
        let next = (i + 1) % perimeter_len;
        mesh.indices.push(0);
        mesh.indices.push(1 + i);
        mesh.indices.push(1 + next);
    }

    painter.add(Shape::mesh(mesh));
}

/// Primary Sora Aura Blue CTA button with GPU vertex-color gradient
/// (`#286BFF` -> `#0053DB` resting, `#2DB7F2` hover border, `#0053DB` -> `#003EA8` pressed, `#FFFFFF` text).
pub fn primary_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Option<Icon>,
) -> Response {
    let font = FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, p.on_accent);
    let icon_w = if icon.is_some() { 15.0 + 6.0 } else { 0.0 };
    let desired = vec2(galley.size().x + icon_w + 22.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));

    if ui.is_rect_visible(rect) {
        let (grad_start, grad_end, stroke) = if response.is_pointer_button_down_on() {
            (
                p.accent_pressed,
                p.accent_royal,
                Stroke::new(studio.hairline(), p.accent_royal),
            )
        } else if response.hovered() {
            (
                p.accent,
                p.accent_hover,
                Stroke::new(studio.hairline(), p.accent_sky),
            )
        } else {
            (
                p.accent,
                p.accent_pressed,
                Stroke::new(studio.hairline(), p.accent_hover),
            )
        };
        let painter = ui.painter();
        let radius = studio.radius_md();
        paint_gradient_rounded_rect(
            painter,
            rect,
            f32::from(studio.tokens.radius.md),
            grad_start,
            grad_end,
        );
        // Subtle 1px top inner specular highlight on primary gradient CTA
        if rect.width() > 20.0 {
            painter.line_segment(
                [
                    pos2(rect.left() + 8.0, rect.top() + 1.0),
                    pos2(rect.right() - 8.0, rect.top() + 1.0),
                ],
                Stroke::new(1.0, with_token_alpha(p.on_accent, 56)),
            );
        }
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
        if response.has_focus() {
            painter.rect_stroke(
                rect.expand(1.5),
                radius,
                Stroke::new(studio.focus_width(), p.focus_ring),
                StrokeKind::Outside,
            );
        }

        let mut text_x = rect.left() + 11.0;
        if let Some(ic) = icon {
            let icon_rect = Rect::from_center_size(
                pos2(rect.left() + 11.0 + 7.5, rect.center().y),
                vec2(14.0, 14.0),
            );
            paint_icon(painter, icon_rect, ic, p.on_accent);
            text_x += 20.0;
        }
        painter.galley(
            pos2(text_x, rect.center().y - galley.size().y * 0.5),
            galley,
            p.on_accent,
        );
    }

    response
}

/// Secondary studio button (`#202633` Elevated Dark, `1px #444852` Steel Border, `#EBEDFB` Cool White text).
pub fn secondary_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Option<Icon>,
) -> Response {
    styled_button(
        ui,
        p.surface_elevated,
        p.surface_hover,
        p.surface_section,
        p.text,
        p.text,
        Stroke::new(studio.hairline(), p.border_strong),
        Stroke::new(studio.hairline(), p.accent_sky),
        studio.radius_md(),
        label,
        icon,
        30.0,
    )
}

/// Ghost button (transparent resting fill, `surface_hover` on hover).
pub fn ghost_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Option<Icon>,
    height: f32,
) -> Response {
    styled_button(
        ui,
        Color32::TRANSPARENT,
        p.surface_hover,
        p.surface_elevated,
        p.text_secondary,
        p.text,
        Stroke::NONE,
        Stroke::NONE,
        studio.radius_sm(),
        label,
        icon,
        height,
    )
}

/// Destructive Coral Alert button (`#FF716C` Coral accent on subtle dark tint, solid fill on hover).
pub fn danger_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Option<Icon>,
) -> Response {
    if p.is_dark {
        styled_button(
            ui,
            p.danger_subtle,
            p.danger_fill,
            p.danger_fill,
            p.danger,
            p.on_danger_fill,
            Stroke::new(studio.hairline(), p.danger),
            Stroke::new(studio.hairline(), p.danger),
            studio.radius_sm(),
            label,
            icon,
            30.0,
        )
    } else {
        styled_button(
            ui,
            p.danger_fill,
            p.danger,
            p.danger_fill,
            p.on_danger_fill,
            p.on_danger_fill,
            Stroke::NONE,
            Stroke::NONE,
            studio.radius_sm(),
            label,
            icon,
            30.0,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn styled_button(
    ui: &mut Ui,
    bg: Color32,
    bg_hover: Color32,
    bg_press: Color32,
    fg: Color32,
    fg_hover: Color32,
    stroke: Stroke,
    stroke_hover: Stroke,
    radius: CornerRadius,
    label: &str,
    icon: Option<Icon>,
    height: f32,
) -> Response {
    let font = FontId::proportional(13.0);
    let measure = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), fg);
    let icon_w = if icon.is_some() { 15.0 + 6.0 } else { 0.0 };
    let desired = vec2(measure.size().x + icon_w + 20.0, height);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));

    if ui.is_rect_visible(rect) {
        let is_pressed = response.is_pointer_button_down_on();
        let is_hovered = response.hovered();
        let fill = if is_pressed {
            bg_press
        } else if is_hovered {
            bg_hover
        } else {
            bg
        };
        let active_fg = if is_hovered || is_pressed { fg_hover } else { fg };
        let active_stroke = if is_hovered { stroke_hover } else { stroke };

        let painter = ui.painter();
        painter.rect_filled(rect, radius, fill);
        if active_stroke != Stroke::NONE {
            painter.rect_stroke(rect, radius, active_stroke, StrokeKind::Inside);
        }
        let mut text_x = rect.left() + 10.0;
        if let Some(ic) = icon {
            let icon_rect = Rect::from_center_size(
                pos2(rect.left() + 10.0 + 7.5, rect.center().y),
                vec2(14.0, 14.0),
            );
            paint_icon(painter, icon_rect, ic, active_fg);
            text_x += 20.0;
        }
        let galley = painter.layout_no_wrap(label.to_string(), font, active_fg);
        painter.galley(
            pos2(text_x, rect.center().y - galley.size().y * 0.5),
            galley,
            active_fg,
        );
    }

    response
}

/// Standalone square icon button with accessible tooltip (`>= 24x24` hit rect).
pub fn icon_button(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    icon: Icon,
    active: bool,
    size: f32,
    tooltip: &str,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), tooltip));
    if ui.is_rect_visible(rect) {
        let fill = if active {
            p.accent_subtle
        } else if response.hovered() {
            p.surface_hover
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if active {
            Stroke::new(studio.hairline(), p.accent_royal)
        } else if response.hovered() {
            Stroke::new(studio.hairline(), p.accent_sky)
        } else {
            Stroke::NONE
        };
        let fg = if active {
            p.on_accent_subtle
        } else if response.hovered() {
            p.text
        } else {
            p.text_secondary
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_sm(), fill);
        if stroke != Stroke::NONE {
            painter.rect_stroke(rect, studio.radius_sm(), stroke, StrokeKind::Inside);
        }
        let icon_rect = Rect::from_center_size(rect.center(), vec2(15.0, 15.0));
        paint_icon(painter, icon_rect, icon, fg);
    }
    response.on_hover_text(tooltip)
}

/// Interactive filter toggle pill chip (`All`, `Video`, `Shader`, `Animated`, `Image`).
pub fn filter_chip(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    label: &str,
    icon: Option<Icon>,
    selected: bool,
) -> Response {
    let fg = if selected {
        p.on_accent_subtle
    } else {
        p.text_secondary
    };
    let font = FontId::proportional(13.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let icon_w = if icon.is_some() { 14.0 + 5.0 } else { 0.0 };
    let desired = vec2(galley.size().x + icon_w + 18.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));

    if ui.is_rect_visible(rect) {
        let (fill, stroke, text_col) = if selected {
            (
                p.accent_subtle,
                Stroke::new(studio.hairline(), p.accent_royal),
                p.on_accent_subtle,
            )
        } else if response.hovered() {
            (
                p.surface_hover,
                Stroke::new(studio.hairline(), p.accent_sky),
                p.text,
            )
        } else {
            (
                p.surface_elevated,
                Stroke::new(studio.hairline(), p.border_card),
                p.text_secondary,
            )
        };
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_pill(), fill);
        painter.rect_stroke(rect, studio.radius_pill(), stroke, StrokeKind::Inside);
        let mut x = rect.left() + 9.0;
        if let Some(ic) = icon {
            let ic_rect =
                Rect::from_center_size(pos2(x + 6.5, rect.center().y), vec2(13.0, 13.0));
            paint_icon(painter, ic_rect, ic, text_col);
            x += 18.0;
        }
        painter.text(
            pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(13.0),
            text_col,
        );
    }

    response
}

/// Static opaque wallpaper type badge (`Video`, `Shader`, `Animated`, `Image`) — icon + label.
pub fn paint_type_badge(
    painter: &egui::Painter,
    top_left: egui::Pos2,
    kind: WallpaperKind,
    p: &ThemePalette,
    studio: &StudioTheme,
) -> Rect {
    let (bg, fg) = p.kind_badge_colors(kind);
    let label = kind.badge_label();
    let font = FontId::proportional(11.5);
    let galley = painter.layout_no_wrap(label.to_string(), font, fg);
    let rect = Rect::from_min_size(top_left, vec2(galley.size().x + 26.0, 20.0));

    painter.rect_filled(rect, studio.radius_xs(), bg);
    painter.rect_stroke(
        rect,
        studio.radius_xs(),
        Stroke::new(1.0, p.accent_royal),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(
        pos2(rect.left() + 11.0, rect.center().y),
        vec2(12.0, 12.0),
    );
    paint_icon(painter, icon_rect, icon_for_kind(kind), fg);
    painter.galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    rect
}

/// Inline status pill (`icon + text + semantic subtle background`).
pub fn status_pill(
    ui: &mut Ui,
    studio: &StudioTheme,
    icon: Icon,
    label: &str,
    bg: Color32,
    fg: Color32,
) {
    let font = FontId::proportional(12.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let desired = vec2(galley.size().x + 28.0, 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, studio.radius_pill(), bg);
        painter.rect_stroke(
            rect,
            studio.radius_pill(),
            Stroke::new(0.75, with_token_alpha(fg, 58)),
            StrokeKind::Inside,
        );
        let ic_rect = Rect::from_center_size(
            pos2(rect.left() + 11.0, rect.center().y),
            vec2(12.0, 12.0),
        );
        paint_icon(painter, ic_rect, icon, fg);
        painter.galley(
            pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
            galley,
            fg,
        );
    }
}

/// Sora Aura `36x20px` pill toggle switch (`design-system.md` §6.6).
pub fn toggle_switch(ui: &mut Ui, p: &ThemePalette, value: &mut bool, label: &str) -> Response {
    let desired = vec2(36.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, label)
    });
    if ui.is_rect_visible(rect) {
        let radius = CornerRadius::same(10);
        let painter = ui.painter();
        if *value {
            paint_gradient_rounded_rect(painter, rect, 10.0, p.accent, p.accent_sky);
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.0, with_token_alpha(p.accent_cyan, 165)),
                StrokeKind::Inside,
            );
        } else {
            painter.rect_filled(rect, radius, p.surface_elevated);
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(1.0, if response.hovered() { p.accent_sky } else { p.border_input }),
                StrokeKind::Inside,
            );
        }

        let thumb_x = if *value {
            rect.right() - 10.0
        } else {
            rect.left() + 10.0
        };
        let thumb_col = if *value { p.on_accent } else { p.text_secondary };
        let thumb_center = pos2(thumb_x, rect.center().y);
        painter.circle_filled(thumb_center, 6.5, thumb_col);
        if *value {
            painter.circle_stroke(
                thumb_center,
                6.5,
                Stroke::new(0.75, with_token_alpha(p.accent_cyan, 120)),
            );
        }
    }
    response
}

/// Segmented control (`surface_section` container, Midnight Blue active item, Ice Cyan text).
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    current: &mut T,
    items: &[(T, &str, Option<Icon>)],
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(p.surface_sunken)
        .stroke(Stroke::new(studio.hairline(), p.border_card))
        .corner_radius(studio.radius_md())
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for &(val, label, icon) in items {
                    let selected = *current == val;
                    let fg = if selected {
                        p.on_accent_subtle
                    } else {
                        p.text_secondary
                    };
                    let font = FontId::proportional(12.5);
                    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
                    let icon_w = if icon.is_some() { 14.0 + 4.0 } else { 0.0 };
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(galley.size().x + icon_w + 14.0, 26.0),
                        Sense::click(),
                    );
                    if ui.is_rect_visible(rect) {
                        let painter = ui.painter();
                        if selected {
                            painter.rect_filled(rect, studio.radius_xs(), p.accent_subtle);
                            painter.rect_stroke(
                                rect,
                                studio.radius_xs(),
                                Stroke::new(studio.hairline(), p.accent_royal),
                                StrokeKind::Inside,
                            );
                        } else if resp.hovered() {
                            painter.rect_filled(rect, studio.radius_xs(), p.surface_hover);
                        }
                        let mut x = rect.left() + 7.0;
                        if let Some(ic) = icon {
                            let ic_rect = Rect::from_center_size(
                                pos2(x + 6.0, rect.center().y),
                                vec2(12.0, 12.0),
                            );
                            paint_icon(painter, ic_rect, ic, fg);
                            x += 17.0;
                        }
                        painter.galley(
                            pos2(x, rect.center().y - galley.size().y * 0.5),
                            galley,
                            fg,
                        );
                    }
                    if resp.clicked() && !selected {
                        *current = val;
                        changed = true;
                    }
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label)
                    });
                }
            });
        });
    changed
}

/// Compact Periwinkle section eyebrow heading used inside Inspector, Monitors, Performance, and Settings cards.
pub fn section_heading(ui: &mut Ui, p: &ThemePalette, title: &str) {
    ui.label(
        RichText::new(title.to_uppercase())
            .size(11.5)
            .strong()
            .color(p.accent_eyebrow),
    );
}

/// Accessible collapsible section header for Inspector panels (semantic `Role::Button`, unique UIA name).
pub fn collapsible_section_header(
    ui: &mut Ui,
    p: &ThemePalette,
    studio: &StudioTheme,
    title: &str,
    expanded: &mut bool,
    badge: Option<&str>,
) -> Response {
    let w = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    if resp.clicked() {
        *expanded = !*expanded;
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Section: {title}"),
        )
    });

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if resp.hovered() {
            painter.rect_filled(rect, studio.radius_xs(), p.surface_hover);
        }
        let chevron = if *expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let ic_rect = Rect::from_center_size(
            pos2(rect.left() + 10.0, rect.center().y),
            vec2(12.0, 12.0),
        );
        paint_icon(painter, ic_rect, chevron, p.accent_sky);
        painter.text(
            pos2(rect.left() + 22.0, rect.center().y),
            Align2::LEFT_CENTER,
            title.to_uppercase(),
            FontId::proportional(11.5),
            p.accent_eyebrow,
        );
        if let Some(hint) = badge {
            painter.text(
                pos2(rect.right() - 6.0, rect.center().y),
                Align2::RIGHT_CENTER,
                hint,
                FontId::monospace(11.0),
                p.text_muted,
            );
        }
    }

    resp
}

/// Draws a labeled key/value row in tabular monospace (Mist Gray key + Ice/Sky Telemetry Accent value).
pub fn mono_kv_row(ui: &mut Ui, p: &ThemePalette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.5).color(p.text_muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .monospace()
                    .size(12.5)
                    .color(p.accent_text),
            );
        });
    });
}

/// Helper to draw an empty 1px horizontal divider using `palette.border`.
pub fn hairline_divider(ui: &mut Ui, p: &ThemePalette) {
    let avail = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.left(), rect.center().y),
            pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0, p.border),
    );
}
