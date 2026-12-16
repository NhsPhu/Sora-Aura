//! Editorial Desktop Clock Templates (4 Magazine / Anime-Poster Typographic Layouts):
//! - `EditorialPoster` (`244×138dp`) — giant heavy day numeral + overlapping MONTH + rotated weekday + time
//! - `ScriptOverlap` (`256×124dp`) — giant translucent `HH:MM` behind luminous italic/script Weekday + date
//! - `WideDayQuote` (`336×98dp`) — wide-tracked `S  U  N  D  A  Y` display banner + subtle daily/custom quote
//! - `VerticalEditorial` (`132×252dp`) — sleek vertical `YYYY · MM · DD` + `HH:MM` + accent rail & vertical weekday

use chrono::{Datelike, Local, Timelike};
use rwe_core::ClockWidgetConfig;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows_numerics::Vector2;

use super::canvas::{
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, DesktopD2dCanvas, TextAlign, rgba_f,
};
use super::theme::{WidgetPalette, with_alpha};

const CURATED_EDITORIAL_QUOTES: [(&str, &str); 12] = [
    ("Stillness is where clarity begins.", "SORA JOURNAL"),
    ("Let every quiet hour shape something timeless.", "DAILY NOTE"),
    ("Simplicity is the sharpest form of elegance.", "STUDIO LOG"),
    ("Focus on the horizon; the noise fades behind.", "ZEN EDITION"),
    ("Craft with patience, move with intention.", "MONOGRAPH"),
    ("Light reveals what hurry overlooks.", "EDITORIAL"),
    ("Small steady steps outlast every storm.", "FIELD NOTE"),
    ("Leave space for wonder between the lines.", "SORA ARCHIVE"),
    ("Calm mind, clear canvas, bright direction.", "DAILY NOTE"),
    ("Every sunrise writes a clean first page.", "MORNING LOG"),
    ("Discipline turns fleeting sparks into constellations.", "STUDIO LOG"),
    ("Breathe in silence; build something worth keeping.", "ZEN EDITION"),
];

#[inline]
fn blend_color(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32, alpha: f32) -> D2D1_COLOR_F {
    let k = t.clamp(0.0, 1.0);
    D2D1_COLOR_F {
        r: a.r * (1.0 - k) + b.r * k,
        g: a.g * (1.0 - k) + b.g * k,
        b: a.b * (1.0 - k) + b.b * k,
        a: alpha,
    }
}

fn space_letters(text: &str, sep: &str) -> String {
    let mut out = String::with_capacity(text.len() * (1 + sep.len()));
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            out.push_str(sep);
        }
        out.push(ch);
    }
    out
}

fn format_clock_time(now: &chrono::DateTime<Local>, cfg: &ClockWidgetConfig) -> String {
    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };
    let mut s = if cfg.show_seconds {
        format!("{hour_disp:02}:{:02}:{:02}", now.minute(), now.second())
    } else {
        format!("{hour_disp:02}:{:02}", now.minute())
    };
    if let Some(tag) = ampm {
        s.push(' ');
        s.push_str(tag);
    }
    s
}

/// `EditorialPoster` (`244×138dp`):
/// Rotated `-90°` vertical weekday on left + thin vertical accent rule + giant `74dp` heavy day
/// numeral behind crisp pure-white uppercase `MONTH` + clean `HH:MM AM/PM` underneath.
pub fn render_editorial_poster(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();

    // 1. Left rotated -90° vertical spaced uppercase weekday (`S U N D A Y`)
    let weekday_spaced = space_letters(&now.format("%A").to_string().to_uppercase(), " ");
    canvas.draw_rotated_text_str(
        &canvas.fmt_label_9_5,
        &weekday_spaced,
        19.0,
        h_dip * 0.5,
        h_dip - 20.0,
        16.0,
        -90.0,
        rgba_f(236, 244, 255, 0.90),
        true,
    );

    // 2. Thin 1.5dp vertical accent gradient rule beside the weekday strip
    let rail_x = 36.5;
    if let Ok(rail_grad) = canvas.vertical_gradient(
        16.0,
        h_dip - 16.0,
        with_alpha(palette.secondary, 0.88),
        with_alpha(palette.primary, 0.50),
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(rail_x, 16.0),
                Vector2::new(rail_x, h_dip - 16.0),
                &rail_grad,
                1.5,
                Some(&canvas.round_stroke),
            );
        }
    }

    let body_x = 46.0;
    let body_w = (w_dip - body_x - 14.0).max(120.0);

    // 3. Giant 74dp heavy day numeral (`03`, `28`, `30`) in rich editorial accent/frost contrast
    let day_num = format!("{:02}", now.day());
    let giant_col = blend_color(
        rgba_f(228, 238, 255, 1.0),
        palette.secondary,
        0.38,
        if minimal { 0.52 } else { 0.44 },
    );
    // Soft dark backing shadow so the giant numeral reads cleanly over light AND dark wallpapers
    canvas.draw_text_str(
        &canvas.fmt_poster_74,
        &day_num,
        body_x + 1.5,
        8.5,
        body_w,
        86.0,
        TextAlign::Center,
        false,
        rgba_f(6, 10, 20, if minimal { 0.54 } else { 0.42 }),
        false,
    );
    canvas.draw_text_str(
        &canvas.fmt_poster_74,
        &day_num,
        body_x,
        6.0,
        body_w,
        86.0,
        TextAlign::Center,
        false,
        giant_col,
        false,
    );

    // 4. Crisp pure-white uppercase MONTH overlapping horizontally across the center of the numeral
    let month_upper = now.format("%B").to_string().to_uppercase();
    canvas.draw_glow_text_str(
        &canvas.fmt_poster_20,
        &month_upper,
        body_x,
        40.0,
        body_w,
        28.0,
        TextAlign::Center,
        true,
        rgba_f(255, 255, 255, 1.0),
        palette.primary,
        true,
    );

    // 5. Crisp tabular time directly beneath the overlapping month name
    let time_str = format_clock_time(&now, cfg);
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        &time_str,
        body_x,
        86.0,
        body_w,
        18.0,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        true,
    );

    // 6. Subtle year & hairline editorial footer
    let year_str = format!("·  {}  ·", now.year());
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &year_str,
        body_x,
        106.0,
        body_w,
        15.0,
        TextAlign::Center,
        false,
        with_alpha(palette.secondary, 0.88),
        minimal,
    );
}

/// `ScriptOverlap` (`256×124dp`):
/// Giant translucent `56dp` `HH:MM` backdrop behind luminous italic/script `Weekday` + centered
/// `DD Month YYYY` & delicate gradient underline.
pub fn render_script_overlap(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();
    let pad = 12.0;
    let inner_w = w_dip - pad * 2.0;

    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };
    let time_main = format!("{hour_disp:02}:{:02}", now.minute());

    // 1. Giant translucent `56dp` backdrop clock
    let backdrop_col = blend_color(
        rgba_f(241, 245, 255, 1.0),
        palette.secondary,
        0.24,
        0.42,
    );
    if minimal {
        canvas.draw_text_str(
            &canvas.fmt_poster_56,
            &time_main,
            pad + 1.0,
            10.5,
            inner_w,
            68.0,
            TextAlign::Center,
            false,
            rgba_f(6, 10, 20, 0.42),
            false,
        );
    }
    canvas.draw_text_str(
        &canvas.fmt_poster_56,
        &time_main,
        pad,
        8.0,
        inner_w,
        68.0,
        TextAlign::Center,
        false,
        backdrop_col,
        false,
    );

    // Optional subtle seconds or AM/PM corner tag
    if cfg.show_seconds || ampm.is_some() {
        let tag = match (cfg.show_seconds, ampm) {
            (true, Some(ap)) => format!(":{:02} {ap}", now.second()),
            (true, None) => format!(":{:02}", now.second()),
            (false, Some(ap)) => ap.to_string(),
            (false, None) => String::new(),
        };
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            &tag,
            w_dip - pad - 54.0,
            10.0,
            54.0,
            14.0,
            TextAlign::Trailing,
            false,
            with_alpha(palette.secondary, 0.85),
            minimal,
        );
    }

    // 2. Luminous italic/script Weekday overlapping across the center of `HH:MM`
    let weekday = now.format("%A").to_string();
    canvas.draw_glow_text_str(
        &canvas.fmt_script_26,
        &weekday,
        pad,
        24.0,
        inner_w,
        42.0,
        TextAlign::Center,
        true,
        rgba_f(255, 255, 255, 1.0),
        palette.secondary,
        true,
    );

    // 3. Centered date line underneath (`20 May 2026`)
    let date_line = now.format("%d %B %Y").to_string();
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        &date_line,
        pad,
        82.0,
        inner_w,
        18.0,
        TextAlign::Center,
        true,
        COL_TEXT_PRIMARY,
        true,
    );

    // 4. Delicate centered accent hairline flourish
    let line_y = h_dip - 15.0;
    let cx = w_dip * 0.5;
    let half_w = 48.0;
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: with_alpha(palette.primary, 0.0),
        },
        D2D1_GRADIENT_STOP {
            position: 0.5,
            color: with_alpha(palette.secondary, 0.78),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: with_alpha(palette.primary, 0.0),
        },
    ];
    if let Ok(grad) = canvas.linear_gradient_stops(
        Vector2::new(cx - half_w, line_y),
        Vector2::new(cx + half_w, line_y),
        &stops,
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(cx - half_w, line_y),
                Vector2::new(cx + half_w, line_y),
                &grad,
                1.4,
                Some(&canvas.round_stroke),
            );
        }
    }
}

/// `WideDayQuote` (`336×98dp`):
/// Wide-tracked uppercase `S  U  N  D  A  Y` display banner + luminous accent hairline +
/// subtle italic daily or user-defined quote & attribution underneath.
pub fn render_wide_day_quote(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    _h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();
    let pad = 16.0;
    let inner_w = w_dip - pad * 2.0;

    // 1. Wide-tracked uppercase weekday (`S  U  N  D  A  Y`)
    let wide_day = space_letters(&now.format("%A").to_string().to_uppercase(), "  ");
    canvas.draw_glow_text_str(
        &canvas.fmt_wide_22,
        &wide_day,
        pad,
        10.0,
        inner_w,
        30.0,
        TextAlign::Center,
        true,
        rgba_f(255, 255, 255, 1.0),
        palette.secondary,
        true,
    );

    // 2. Delicate hairline flourish with tiny centered accent diamond
    let line_y = 45.0;
    let cx = w_dip * 0.5;
    let span = (inner_w * 0.36).max(64.0);
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: with_alpha(palette.primary, 0.0),
        },
        D2D1_GRADIENT_STOP {
            position: 0.5,
            color: with_alpha(palette.secondary, 0.80),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: with_alpha(palette.primary, 0.0),
        },
    ];
    if let Ok(grad) = canvas.linear_gradient_stops(
        Vector2::new(cx - span, line_y),
        Vector2::new(cx + span, line_y),
        &stops,
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(cx - span, line_y),
                Vector2::new(cx + span, line_y),
                &grad,
                1.2,
                Some(&canvas.round_stroke),
            );
        }
    }
    let diamond = [
        Vector2::new(cx, line_y - 2.6),
        Vector2::new(cx + 2.6, line_y),
        Vector2::new(cx, line_y + 2.6),
        Vector2::new(cx - 2.6, line_y),
    ];
    if let Ok(geom) = canvas.polygon_geometry(&diamond)
        && let Ok(db) = canvas.solid_brush(palette.secondary)
    {
        unsafe {
            canvas.dc_rt.FillGeometry(&geom, &db, None);
        }
    }

    // 3. Custom quote (if set) or deterministic curated daily quote by `now.ordinal()`
    let custom = cfg.custom_quote.trim();
    let (quote_text, attribution) = if !custom.is_empty() {
        (custom, format_clock_time(&now, cfg))
    } else {
        let idx = (now.ordinal() as usize) % CURATED_EDITORIAL_QUOTES.len();
        let (q, attr) = CURATED_EDITORIAL_QUOTES[idx];
        (
            q,
            format!("{attr}  ·  {}", now.format("%b %d").to_string().to_uppercase()),
        )
    };

    canvas.draw_text_str(
        &canvas.fmt_quote_11,
        quote_text,
        pad,
        52.0,
        inner_w,
        18.0,
        TextAlign::Center,
        true,
        rgba_f(238, 244, 255, 0.94),
        true,
    );

    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &attribution,
        pad,
        72.0,
        inner_w,
        14.0,
        TextAlign::Center,
        true,
        if minimal {
            with_alpha(palette.secondary, 0.92)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );
}

/// `VerticalEditorial` (`132×252dp`):
/// Sleek vertical column: left vertical glowing hairline with accent node, stacked `YYYY · MM · DD`,
/// crisp divider, `HH:MM`, and rotated vertical weekday column along the right edge.
pub fn render_vertical_editorial(
    canvas: &DesktopD2dCanvas,
    cfg: &ClockWidgetConfig,
    palette: &WidgetPalette,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let now = Local::now();

    // 1. Left vertical glowing accent hairline + bright accent dot node
    let rail_x = 18.0;
    if let Ok(rail_grad) = canvas.vertical_gradient(
        18.0,
        h_dip - 18.0,
        palette.secondary,
        with_alpha(palette.primary, 0.40),
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(rail_x, 18.0),
                Vector2::new(rail_x, h_dip - 18.0),
                &rail_grad,
                1.8,
                Some(&canvas.round_stroke),
            );
        }
    }
    // Luminous accent node near top of vertical rail
    if let Ok(halo) = canvas.solid_brush(with_alpha(palette.glow, 0.35)) {
        let ell = D2D1_ELLIPSE {
            point: Vector2::new(rail_x, 26.0),
            radiusX: 5.5,
            radiusY: 5.5,
        };
        unsafe {
            canvas.dc_rt.FillEllipse(&ell, &halo);
        }
    }
    if let Ok(core) = canvas.solid_brush(palette.secondary) {
        let ell = D2D1_ELLIPSE {
            point: Vector2::new(rail_x, 26.0),
            radiusX: 2.6,
            radiusY: 2.6,
        };
        unsafe {
            canvas.dc_rt.FillEllipse(&ell, &core);
        }
    }

    // 2. Center stacked editorial date & time column
    let col_x = 26.0;
    let col_w = 72.0;

    let year_str = format!("{}", now.year());
    let month_num = format!("{:02}", now.month());
    let day_num = format!("{:02}", now.day());

    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &year_str,
        col_x,
        18.0,
        col_w,
        15.0,
        TextAlign::Center,
        false,
        COL_TEXT_MUTED,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_title_15,
        &month_num,
        col_x,
        35.0,
        col_w,
        20.0,
        TextAlign::Center,
        false,
        palette.secondary,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_poster_56,
        &day_num,
        col_x,
        54.0,
        col_w,
        62.0,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        true,
    );

    // Crisp horizontal accent rule separating Date & Time
    canvas.draw_divider(col_x + 10.0, 124.0, col_x + col_w - 10.0, palette, minimal);

    let (hour_disp, ampm) = if cfg.use_24h {
        (now.hour(), None)
    } else {
        let (is_pm, h12) = now.hour12();
        (h12, Some(if is_pm { "PM" } else { "AM" }))
    };
    let hh_str = format!("{hour_disp:02}");
    let mm_str = format!("{:02}", now.minute());

    canvas.draw_text_str(
        &canvas.fmt_hero_26,
        &hh_str,
        col_x,
        134.0,
        col_w,
        30.0,
        TextAlign::Center,
        false,
        palette.secondary,
        true,
    );
    canvas.draw_text_str(
        &canvas.fmt_hero_26,
        &mm_str,
        col_x,
        164.0,
        col_w,
        30.0,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        true,
    );

    let sub_tag = match (cfg.show_seconds, ampm) {
        (true, Some(ap)) => format!(":{:02} {ap}", now.second()),
        (true, None) => format!(":{:02}", now.second()),
        (false, Some(ap)) => ap.to_string(),
        (false, None) => now.format("%b").to_string().to_uppercase(),
    };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &sub_tag,
        col_x,
        204.0,
        col_w,
        16.0,
        TextAlign::Center,
        false,
        with_alpha(palette.secondary, 0.88),
        minimal,
    );

    // 3. Right rotated +90° vertical spaced uppercase weekday (`S U N D A Y`)
    let weekday_spaced = space_letters(&now.format("%A").to_string().to_uppercase(), " ");
    canvas.draw_rotated_text_str(
        &canvas.fmt_label_9_5,
        &weekday_spaced,
        w_dip - 16.0,
        h_dip * 0.5,
        h_dip - 28.0,
        16.0,
        90.0,
        rgba_f(226, 236, 250, 0.84),
        true,
    );
}
