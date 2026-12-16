//! Clock & Calendar Widget — 8 Bespoke Direct2D Templates:
//! - `ModernCard` (`252×242dp` with calendar / `252×94dp` clock-only)
//! - `AnalogMinimal` (`212×236dp`) — luxury vector analog dial + date pill
//! - `FlipRetro` (`264×132dp` / `264×254dp` with calendar) — split-flap dark glass tiles
//! - `TypographicHero` (`220×168dp`) — editorial giant stacked HH / MM + vertical accent
//! - `EditorialPoster` (`244×138dp`) — giant heavy day + overlapping MONTH + rotated weekday
//! - `ScriptOverlap` (`256×124dp`) — translucent `HH:MM` behind luminous script Weekday + date
//! - `WideDayQuote` (`336×98dp`) — wide-tracked weekday display banner + daily/custom quote
//! - `VerticalEditorial` (`132×252dp`) — sleek vertical `YYYY · MM · DD` + `HH:MM` rail

use std::f32::consts::{FRAC_PI_2, TAU};

use chrono::{Datelike, Local, Timelike};
use rwe_core::{ClockTemplate, ClockWidgetConfig, DesktopWidgetInstanceConfig, DesktopWidgetStyle};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT};
use windows_numerics::Vector2;

use super::canvas::{
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE, DesktopD2dCanvas, TextAlign,
    dip_rect_to_phys, rgba_f,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::{WidgetActionKind, WidgetHitZone, add_months_ym, build_calendar_month_grid};

pub const fn base_size_dip(cfg: &ClockWidgetConfig) -> (f32, f32) {
    match cfg.template {
        ClockTemplate::ModernCard => {
            if cfg.show_calendar_grid {
                (252.0, 242.0)
            } else {
                (252.0, 94.0)
            }
        }
        ClockTemplate::AnalogMinimal => (212.0, 236.0),
        ClockTemplate::FlipRetro => {
            if cfg.show_calendar_grid {
                (264.0, 254.0)
            } else {
                (264.0, 132.0)
            }
        }
        ClockTemplate::TypographicHero => (220.0, 168.0),
        ClockTemplate::EditorialPoster => (244.0, 138.0),
        ClockTemplate::ScriptOverlap => (256.0, 124.0),
        ClockTemplate::WideDayQuote => (336.0, 98.0),
        ClockTemplate::VerticalEditorial => (132.0, 252.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    month_offset: i32,
    dpi: u32,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let (w_dip, h_dip) = base_size_dip(cfg);
    let minimal = inst.style == DesktopWidgetStyle::MinimalFloating;
    draw_styled_card_chrome(
        canvas,
        w_dip,
        h_dip,
        inst.style,
        palette,
        inst.opacity,
        card_hovered,
        inst.surface_effect,
        anim_t,
        audio_energy,
        0.0,
    );

    match cfg.template {
        ClockTemplate::ModernCard => render_modern_card(
            canvas,
            inst,
            cfg,
            palette,
            w_dip,
            minimal,
            month_offset,
            dpi,
            hovered_zone,
        ),
        ClockTemplate::AnalogMinimal => {
            render_analog_minimal(canvas, cfg, palette, w_dip, h_dip, minimal);
            Vec::new()
        }
        ClockTemplate::FlipRetro => render_flip_retro(
            canvas,
            inst,
            cfg,
            palette,
            w_dip,
            minimal,
            month_offset,
            dpi,
            hovered_zone,
        ),
        ClockTemplate::TypographicHero => {
            render_typographic_hero(canvas, cfg, palette, w_dip, h_dip, minimal);
            Vec::new()
        }
        ClockTemplate::EditorialPoster => {
            super::clock_editorial::render_editorial_poster(
                canvas, cfg, palette, w_dip, h_dip, minimal,
            );
            Vec::new()
        }
        ClockTemplate::ScriptOverlap => {
            super::clock_editorial::render_script_overlap(
                canvas, cfg, palette, w_dip, h_dip, minimal,
            );
            Vec::new()
        }
        ClockTemplate::WideDayQuote => {
            super::clock_editorial::render_wide_day_quote(
                canvas, cfg, palette, w_dip, h_dip, minimal,
            );
            Vec::new()
        }
        ClockTemplate::VerticalEditorial => {
            super::clock_editorial::render_vertical_editorial(
                canvas, cfg, palette, w_dip, h_dip, minimal,
            );
            Vec::new()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_modern_card(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    minimal: bool,
    month_offset: i32,
    dpi: u32,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let now = Local::now();
    let pad = 16.0;

    // 1. Large Crisp 36dp Tabular Clock + Optional Seconds + AM/PM
    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };
    let time_main = format!("{hour_disp:02}:{:02}", now.minute());
    canvas.draw_text_str(
        &canvas.fmt_hero_36,
        &time_main,
        pad,
        12.0,
        126.0,
        44.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    if cfg.show_seconds {
        let sec_str = format!(":{:02}", now.second());
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            &sec_str,
            pad + 104.0,
            24.0,
            44.0,
            22.0,
            TextAlign::Leading,
            false,
            palette.secondary,
            minimal,
        );
    }
    if let Some(tag) = ampm {
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            tag,
            w_dip - pad - 34.0,
            28.0,
            34.0,
            16.0,
            TextAlign::Trailing,
            false,
            COL_TEXT_MUTED,
            minimal,
        );
    }

    // 2. Weekday & Date Header
    let date_header = now.format("%A, %b %d, %Y").to_string();
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        &date_header,
        pad,
        58.0,
        w_dip - pad * 2.0,
        18.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(220, 232, 248, 0.94)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if !cfg.show_calendar_grid {
        return zones;
    }

    // 3. Divider + Mini Calendar Section
    canvas.draw_divider(pad, 84.0, w_dip - pad, palette, minimal);
    draw_calendar_section(
        canvas,
        inst,
        cfg,
        palette,
        &now,
        month_offset,
        pad,
        92.0,
        w_dip - pad * 2.0,
        dpi,
        minimal,
        hovered_zone,
        &mut zones,
    );
    zones
}

fn render_analog_minimal(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();
    let cx = w_dip * 0.5;
    let cy = 98.0;
    let r = 74.0;

    // Subtle frosted watch face circle
    let face = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: r,
        radiusY: r,
    };
    if let Ok(face_grad) = canvas.radial_gradient(
        Vector2::new(cx, cy - r * 0.25),
        r * 1.1,
        r * 1.1,
        with_alpha(palette.subtle_tint, if minimal { 0.34 } else { 0.24 }),
        rgba_f(8, 12, 22, if minimal { 0.42 } else { 0.36 }),
    ) {
        unsafe {
            canvas.dc_rt.FillEllipse(&face, &face_grad);
        }
    }
    if let Ok(rim) = canvas.solid_brush(with_alpha(palette.secondary, 0.30)) {
        unsafe {
            canvas.dc_rt.DrawEllipse(&face, &rim, 1.2, None);
        }
    }

    // 60 precision ticks (12 hour ticks, 4 bold accent cardinal ticks at 12/3/6/9)
    let tick_min_brush = canvas.solid_brush(rgba_f(226, 232, 240, 0.24)).ok();
    let tick_hr_brush = canvas.solid_brush(rgba_f(241, 245, 255, 0.72)).ok();
    let tick_cardinal_brush = canvas.solid_brush(palette.secondary).ok();

    for i in 0..60 {
        let ang = -FRAC_PI_2 + (i as f32) * (TAU / 60.0);
        let cos_a = ang.cos();
        let sin_a = ang.sin();
        let is_cardinal = i % 15 == 0;
        let is_hour = i % 5 == 0;

        let (inner_r, outer_r, width, brush_opt) = if is_cardinal {
            (r - 12.0, r - 3.5, 2.4, tick_cardinal_brush.as_ref())
        } else if is_hour {
            (r - 9.0, r - 3.5, 1.6, tick_hr_brush.as_ref())
        } else {
            (r - 5.5, r - 3.5, 0.9, tick_min_brush.as_ref())
        };

        if let Some(b) = brush_opt {
            let p0 = Vector2::new(cx + inner_r * cos_a, cy + inner_r * sin_a);
            let p1 = Vector2::new(cx + outer_r * cos_a, cy + outer_r * sin_a);
            unsafe {
                canvas
                    .dc_rt
                    .DrawLine(p0, p1, b, width, Some(&canvas.round_stroke));
            }
        }
    }

    // Smoothly interpolated hand angles
    let sec_f = now.second() as f32;
    let min_f = now.minute() as f32 + sec_f / 60.0;
    let hr_f = (now.hour() % 12) as f32 + min_f / 60.0;

    let hr_ang = -FRAC_PI_2 + (hr_f / 12.0) * TAU;
    let min_ang = -FRAC_PI_2 + (min_f / 60.0) * TAU;
    let sec_ang = -FRAC_PI_2 + (sec_f / 60.0) * TAU;

    // Hour hand (rounded, crisp high-contrast)
    if let Ok(hb) = canvas.solid_brush(COL_TEXT_PRIMARY) {
        let p0 = Vector2::new(cx - 8.0 * hr_ang.cos(), cy - 8.0 * hr_ang.sin());
        let p1 = Vector2::new(cx + (r * 0.50) * hr_ang.cos(), cy + (r * 0.50) * hr_ang.sin());
        unsafe {
            canvas
                .dc_rt
                .DrawLine(p0, p1, &hb, 3.6, Some(&canvas.round_stroke));
        }
    }

    // Minute hand (slender rounded)
    if let Ok(mb) = canvas.solid_brush(rgba_f(241, 245, 255, 0.92)) {
        let p0 = Vector2::new(cx - 10.0 * min_ang.cos(), cy - 10.0 * min_ang.sin());
        let p1 = Vector2::new(
            cx + (r * 0.72) * min_ang.cos(),
            cy + (r * 0.72) * min_ang.sin(),
        );
        unsafe {
            canvas
                .dc_rt
                .DrawLine(p0, p1, &mb, 2.4, Some(&canvas.round_stroke));
        }
    }

    // Slender glowing accent second hand with counterweight tail
    if cfg.show_seconds {
        let tail = Vector2::new(cx - 14.0 * sec_ang.cos(), cy - 14.0 * sec_ang.sin());
        let tip = Vector2::new(
            cx + (r * 0.80) * sec_ang.cos(),
            cy + (r * 0.80) * sec_ang.sin(),
        );
        if let Ok(glow_b) = canvas.solid_brush(with_alpha(palette.glow, 0.35)) {
            unsafe {
                canvas
                    .dc_rt
                    .DrawLine(tail, tip, &glow_b, 3.2, Some(&canvas.round_stroke));
            }
        }
        if let Ok(sb) = canvas.solid_brush(palette.secondary) {
            unsafe {
                canvas
                    .dc_rt
                    .DrawLine(tail, tip, &sb, 1.3, Some(&canvas.round_stroke));
            }
        }
    }

    // Concentric center jewel
    let outer_jewel = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: 4.5,
        radiusY: 4.5,
    };
    let inner_jewel = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: 2.0,
        radiusY: 2.0,
    };
    if let Ok(jb) = canvas.solid_brush(palette.primary) {
        unsafe {
            canvas.dc_rt.FillEllipse(&outer_jewel, &jb);
        }
    }
    if let Ok(cb) = canvas.solid_brush(COL_TEXT_PRIMARY) {
        unsafe {
            canvas.dc_rt.FillEllipse(&inner_jewel, &cb);
        }
    }

    // Clean Date Pill beneath the dial
    let pill_w = 138.0;
    let pill_h = 24.0;
    let pill_y = h_dip - pill_h - 14.0;
    let pill_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - pill_w * 0.5,
            top: pill_y,
            right: cx + pill_w * 0.5,
            bottom: pill_y + pill_h,
        },
        radiusX: 12.0,
        radiusY: 12.0,
    };
    if let Ok(pb) = canvas.solid_brush(rgba_f(10, 15, 28, if minimal { 0.62 } else { 0.50 })) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&pill_rr, &pb);
        }
    }
    if let Ok(pbr) = canvas.solid_brush(with_alpha(palette.secondary, 0.34)) {
        unsafe {
            canvas.dc_rt.DrawRoundedRectangle(&pill_rr, &pbr, 1.0, None);
        }
    }

    let date_lbl = now.format("%a · %b %d").to_string().to_uppercase();
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &date_lbl,
        pill_rr.rect.left,
        pill_y,
        pill_w,
        pill_h,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_flip_retro(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    minimal: bool,
    month_offset: i32,
    dpi: u32,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let now = Local::now();
    let pad = 16.0;

    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };

    let tile_y = 14.0;
    let tile_h = 74.0;
    let tile_w = if cfg.show_seconds { 86.0 } else { 108.0 };
    let gap = 10.0;
    let sec_badge_w = if cfg.show_seconds { 38.0 } else { 0.0 };
    let total_w = tile_w * 2.0 + gap + if cfg.show_seconds { gap + sec_badge_w } else { 0.0 };
    let start_x = ((w_dip - total_w) * 0.5).max(pad);

    let hh_rect = D2D_RECT_F {
        left: start_x,
        top: tile_y,
        right: start_x + tile_w,
        bottom: tile_y + tile_h,
    };
    let mm_rect = D2D_RECT_F {
        left: hh_rect.right + gap,
        top: tile_y,
        right: hh_rect.right + gap + tile_w,
        bottom: tile_y + tile_h,
    };

    draw_flip_tile(
        canvas,
        hh_rect,
        &format!("{hour_disp:02}"),
        ampm,
        palette,
        minimal,
    );
    draw_flip_tile(
        canvas,
        mm_rect,
        &format!("{:02}", now.minute()),
        None,
        palette,
        minimal,
    );

    // Optional mini seconds split-flap badge
    if cfg.show_seconds {
        let sec_rect = D2D_RECT_F {
            left: mm_rect.right + gap,
            top: tile_y + 18.0,
            right: mm_rect.right + gap + sec_badge_w,
            bottom: tile_y + tile_h,
        };
        let sec_rr = D2D1_ROUNDED_RECT {
            rect: sec_rect,
            radiusX: 8.0,
            radiusY: 8.0,
        };
        if let Ok(bg) = canvas.vertical_gradient(
            sec_rect.top,
            sec_rect.bottom,
            rgba_f(18, 26, 44, 0.90),
            rgba_f(10, 14, 24, 0.94),
        ) {
            unsafe {
                canvas.dc_rt.FillRoundedRectangle(&sec_rr, &bg);
            }
        }
        if let Ok(br) = canvas.solid_brush(with_alpha(palette.secondary, 0.34)) {
            unsafe {
                canvas.dc_rt.DrawRoundedRectangle(&sec_rr, &br, 1.0, None);
            }
        }
        let mid_y = (sec_rect.top + sec_rect.bottom) * 0.5;
        if let Ok(seam) = canvas.solid_brush(rgba_f(4, 6, 12, 0.72)) {
            unsafe {
                canvas.dc_rt.DrawLine(
                    Vector2::new(sec_rect.left + 2.0, mid_y),
                    Vector2::new(sec_rect.right - 2.0, mid_y),
                    &seam,
                    1.2,
                    None,
                );
            }
        }
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            &format!("{:02}", now.second()),
            sec_rect.left,
            sec_rect.top,
            sec_badge_w,
            sec_rect.bottom - sec_rect.top,
            TextAlign::Center,
            false,
            palette.secondary,
            false,
        );
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            "SEC",
            sec_rect.left,
            tile_y + 2.0,
            sec_badge_w,
            13.0,
            TextAlign::Center,
            false,
            COL_TEXT_SUBTLE,
            minimal,
        );
    }

    // Crisp weekday/date bar underneath
    let date_bar = now.format("%A  ·  %b %d, %Y").to_string().to_uppercase();
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &date_bar,
        pad,
        98.0,
        w_dip - pad * 2.0,
        18.0,
        TextAlign::Center,
        true,
        if minimal {
            rgba_f(230, 238, 250, 0.94)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if cfg.show_calendar_grid {
        canvas.draw_divider(pad, 120.0, w_dip - pad, palette, minimal);
        draw_calendar_section(
            canvas,
            inst,
            cfg,
            palette,
            &now,
            month_offset,
            pad,
            126.0,
            w_dip - pad * 2.0,
            dpi,
            minimal,
            hovered_zone,
            &mut zones,
        );
    }

    zones
}

fn draw_flip_tile(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    digits: &str,
    corner_tag: Option<&str>,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    let mid_y = rect.top + h * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect,
        radiusX: 10.0,
        radiusY: 10.0,
    };

    // Split-flap dark glass tile body
    if let Ok(bg) = canvas.vertical_gradient(
        rect.top,
        rect.bottom,
        rgba_f(20, 28, 46, if minimal { 0.86 } else { 0.92 }),
        rgba_f(10, 14, 24, if minimal { 0.90 } else { 0.96 }),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&rr, &bg);
        }
    }

    // Top-half subtle specular flap gradient
    let top_flap = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: rect.left + 1.0,
            top: rect.top + 1.0,
            right: rect.right - 1.0,
            bottom: mid_y - 0.5,
        },
        radiusX: 9.0,
        radiusY: 9.0,
    };
    if let Ok(sheen) = canvas.vertical_gradient(
        rect.top,
        mid_y,
        with_alpha(palette.secondary, 0.14),
        rgba_f(255, 255, 255, 0.02),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&top_flap, &sheen);
        }
    }

    // Tile hairline rim
    if let Ok(rim) = canvas.solid_brush(with_alpha(palette.secondary, 0.28)) {
        unsafe {
            canvas.dc_rt.DrawRoundedRectangle(&rr, &rim, 1.0, None);
        }
    }

    // Giant bold tabular digits
    canvas.draw_text_str(
        &canvas.fmt_hero_40,
        digits,
        rect.left,
        rect.top,
        w,
        h,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        false,
    );

    // Optional AM/PM corner stamp
    if let Some(tag) = corner_tag {
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            tag,
            rect.left + 6.0,
            rect.top + 5.0,
            26.0,
            12.0,
            TextAlign::Leading,
            false,
            palette.secondary,
            false,
        );
    }

    // Horizontal split seam across tile middle
    if let Ok(seam) = canvas.solid_brush(rgba_f(4, 6, 12, 0.80)) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(rect.left + 1.0, mid_y),
                Vector2::new(rect.right - 1.0, mid_y),
                &seam,
                1.6,
                None,
            );
        }
    }
    if let Ok(hi) = canvas.solid_brush(rgba_f(255, 255, 255, 0.08)) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(rect.left + 2.0, mid_y + 1.2),
                Vector2::new(rect.right - 2.0, mid_y + 1.2),
                &hi,
                0.8,
                None,
            );
        }
    }

    // Metallic hinge notches on left & right of seam
    if let Ok(hinge) = canvas.solid_brush(with_alpha(palette.secondary, 0.55)) {
        for hx in [rect.left + 1.0, rect.right - 4.0] {
            let hrr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: hx,
                    top: mid_y - 4.0,
                    right: hx + 3.0,
                    bottom: mid_y + 4.0,
                },
                radiusX: 1.0,
                radiusY: 1.0,
            };
            unsafe {
                canvas.dc_rt.FillRoundedRectangle(&hrr, &hinge);
            }
        }
    }
}

fn render_typographic_hero(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();
    let pad = 18.0;

    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };

    // Thin vertical luminous accent bar on left
    let bar_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: pad,
            top: 20.0,
            right: pad + 3.5,
            bottom: h_dip - 42.0,
        },
        radiusX: 1.75,
        radiusY: 1.75,
    };
    if let Ok(bar_grad) =
        canvas.vertical_gradient(bar_rr.rect.top, bar_rr.rect.bottom, palette.secondary, palette.primary)
    {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&bar_rr, &bar_grad);
        }
    }

    // Soft glow behind stacked HH digits
    if let Ok(hh_glow) = canvas.radial_gradient(
        Vector2::new(pad + 54.0, 44.0),
        56.0,
        34.0,
        with_alpha(palette.primary, 0.24),
        with_alpha(palette.primary, 0.0),
    ) {
        let glow_rect = D2D_RECT_F {
            left: pad + 4.0,
            top: 8.0,
            right: pad + 124.0,
            bottom: 84.0,
        };
        unsafe {
            canvas.dc_rt.FillRectangle(&glow_rect, &hh_glow);
        }
    }

    // Giant stacked HH (accent secondary) above MM (crisp Frost White)
    let hh_str = format!("{hour_disp:02}");
    let mm_str = format!("{:02}", now.minute());
    canvas.draw_text_str(
        &canvas.fmt_hero_52,
        &hh_str,
        pad + 14.0,
        12.0,
        118.0,
        56.0,
        TextAlign::Leading,
        false,
        palette.secondary,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_hero_52,
        &mm_str,
        pad + 14.0,
        62.0,
        118.0,
        56.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    // Right vertical tag column: seconds + AM/PM + weekday short tag
    let right_x = w_dip - pad - 56.0;
    if cfg.show_seconds {
        let sec_pill = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: right_x + 8.0,
                top: 24.0,
                right: w_dip - pad,
                bottom: 50.0,
            },
            radiusX: 7.0,
            radiusY: 7.0,
        };
        if let Ok(bg) = canvas.solid_brush(with_alpha(palette.primary, 0.22)) {
            unsafe {
                canvas.dc_rt.FillRoundedRectangle(&sec_pill, &bg);
            }
        }
        if let Ok(br) = canvas.solid_brush(with_alpha(palette.secondary, 0.45)) {
            unsafe {
                canvas.dc_rt.DrawRoundedRectangle(&sec_pill, &br, 1.0, None);
            }
        }
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            &format!(":{:02}", now.second()),
            sec_pill.rect.left,
            sec_pill.rect.top,
            sec_pill.rect.right - sec_pill.rect.left,
            26.0,
            TextAlign::Center,
            false,
            palette.secondary,
            minimal,
        );
    }

    if let Some(tag) = ampm {
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            tag,
            right_x,
            58.0,
            56.0,
            16.0,
            TextAlign::Trailing,
            false,
            COL_TEXT_MUTED,
            minimal,
        );
    }

    // Editorial vertical weekday abbreviation + day number badge
    let day_num = now.format("%d").to_string();
    canvas.draw_text_str(
        &canvas.fmt_hero_26,
        &day_num,
        right_x,
        78.0,
        56.0,
        30.0,
        TextAlign::Trailing,
        false,
        with_alpha(COL_TEXT_PRIMARY, 0.78),
        minimal,
    );

    // Wide-spaced uppercase date caption across the bottom
    canvas.draw_divider(pad, h_dip - 32.0, w_dip - pad, palette, minimal);
    let raw_caption = now.format("%a · %b %Y").to_string().to_uppercase();
    let spaced_caption: String = raw_caption
        .chars()
        .enumerate()
        .flat_map(|(i, ch)| {
            let mut v = Vec::with_capacity(2);
            if i > 0 {
                v.push(' ');
            }
            v.push(ch);
            v
        })
        .collect();
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &spaced_caption,
        pad,
        h_dip - 26.0,
        w_dip - pad * 2.0,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(232, 240, 252, 0.94)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_calendar_section(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    now: &chrono::DateTime<Local>,
    month_offset: i32,
    grid_x: f32,
    nav_y: f32,
    grid_w: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
    zones: &mut Vec<WidgetHitZone>,
) {
    let (disp_year, disp_month) = add_months_ym(now.year(), now.month(), month_offset);
    let month_title = format!("{} {disp_year}", month_name(disp_month));

    let nav_h = 20.0;
    let prev_rect = D2D_RECT_F {
        left: grid_x,
        top: nav_y,
        right: grid_x + 22.0,
        bottom: nav_y + nav_h,
    };
    let next_rect = D2D_RECT_F {
        left: grid_x + grid_w - 22.0,
        top: nav_y,
        right: grid_x + grid_w,
        bottom: nav_y + nav_h,
    };
    let title_rect = D2D_RECT_F {
        left: prev_rect.right + 4.0,
        top: nav_y,
        right: next_rect.left - 4.0,
        bottom: nav_y + nav_h,
    };

    // Prev button
    let prev_idx = zones.len();
    let prev_hov = hovered_zone == Some(prev_idx);
    canvas.draw_circle_button(
        (prev_rect.left + prev_rect.right) * 0.5,
        (prev_rect.top + prev_rect.bottom) * 0.5,
        9.0,
        prev_hov,
        false,
        palette,
        minimal,
    );
    canvas.draw_chevron(
        (prev_rect.left + prev_rect.right) * 0.5,
        (prev_rect.top + prev_rect.bottom) * 0.5,
        3.5,
        true,
        if prev_hov {
            palette.secondary
        } else {
            COL_TEXT_PRIMARY
        },
    );
    let (px, py, pw, ph) = dip_rect_to_phys(prev_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: px,
        y: py,
        w: pw,
        h: ph,
        action: WidgetActionKind::CalendarPrevMonth,
    });

    // Month title (click to return to current month)
    let title_idx = zones.len();
    let title_hov = hovered_zone == Some(title_idx);
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        &month_title,
        title_rect.left,
        title_rect.top,
        title_rect.right - title_rect.left,
        nav_h,
        TextAlign::Center,
        true,
        if title_hov {
            palette.secondary
        } else {
            COL_TEXT_PRIMARY
        },
        minimal,
    );
    let (tx, ty, tw, th) = dip_rect_to_phys(title_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: tx,
        y: ty,
        w: tw,
        h: th,
        action: WidgetActionKind::CalendarResetMonth,
    });

    // Next button
    let next_idx = zones.len();
    let next_hov = hovered_zone == Some(next_idx);
    canvas.draw_circle_button(
        (next_rect.left + next_rect.right) * 0.5,
        (next_rect.top + next_rect.bottom) * 0.5,
        9.0,
        next_hov,
        false,
        palette,
        minimal,
    );
    canvas.draw_chevron(
        (next_rect.left + next_rect.right) * 0.5,
        (next_rect.top + next_rect.bottom) * 0.5,
        3.5,
        false,
        if next_hov {
            palette.secondary
        } else {
            COL_TEXT_PRIMARY
        },
    );
    let (nx, ny, nw, nh) = dip_rect_to_phys(next_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: nx,
        y: ny,
        w: nw,
        h: nh,
        action: WidgetActionKind::CalendarNextMonth,
    });

    // Weekday Column Headers + 6×7 Calendar Grid
    let col_w = grid_w / 7.0;
    let weekdays = if cfg.week_starts_monday {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    } else {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    };
    let header_y = nav_y + 24.0;
    for (i, wd) in weekdays.iter().enumerate() {
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            wd,
            grid_x + (i as f32) * col_w,
            header_y,
            col_w,
            14.0,
            TextAlign::Center,
            false,
            palette.secondary,
            minimal,
        );
    }

    let grid = build_calendar_month_grid(disp_year, disp_month, cfg.week_starts_monday);
    let is_current_month = disp_year == now.year() && disp_month == now.month();
    let today_day = now.day();
    let rows_y0 = header_y + 15.0;
    let row_h = 15.6;

    for (idx, cell) in grid.cells.iter().enumerate() {
        let row = (idx / 7) as f32;
        let col = (idx % 7) as f32;
        let cx = grid_x + col * col_w;
        let cy = rows_y0 + row * row_h;
        let is_today = is_current_month && cell.in_current_month && cell.day == today_day;

        if is_today {
            let pill = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx + 3.0,
                    top: cy + 0.5,
                    right: cx + col_w - 3.0,
                    bottom: cy + row_h - 0.5,
                },
                radiusX: 6.0,
                radiusY: 6.0,
            };
            if let Ok(grad) = canvas.horizontal_gradient(
                pill.rect.left,
                pill.rect.right,
                palette.primary,
                palette.secondary,
            ) {
                unsafe {
                    canvas.dc_rt.FillRoundedRectangle(&pill, &grad);
                }
            }
        }

        let day_text = cell.day.to_string();
        let text_col = if is_today {
            rgba_f(8, 13, 24, 1.0)
        } else if cell.in_current_month {
            COL_TEXT_PRIMARY
        } else {
            COL_TEXT_SUBTLE
        };
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            &day_text,
            cx,
            cy,
            col_w,
            row_h,
            TextAlign::Center,
            false,
            text_col,
            minimal && !is_today,
        );
    }
}

const fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}
