//! Weather Widget — 3 Bespoke Direct2D Templates:
//! - `ForecastCard` (`264×148dp`) — hero temp + humidity/wind/feels + 4-slot hourly strip
//! - `MinimalBadge` (`224×82dp`) — sleek compact weather badge with large vector icon & temp
//! - `EditorialWeather` (`248×116dp`) — giant translucent temp behind crisp condition, icon & city badge

use rwe_core::{
    DesktopWidgetInstanceConfig, DesktopWidgetStyle, TemperatureUnit, WeatherTemplate,
    WeatherWidgetConfig,
};
use rwe_win_desktop::{WeatherIconKind, WeatherSnapshot, celsius_to_fahrenheit};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use super::canvas::{
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE, DesktopD2dCanvas, TextAlign,
    dip_rect_to_phys, rgba_f,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::{WidgetActionKind, WidgetHitZone};

pub const fn base_size_dip(cfg: &WeatherWidgetConfig) -> (f32, f32) {
    match cfg.template {
        WeatherTemplate::ForecastCard => (264.0, 148.0),
        WeatherTemplate::MinimalBadge => (224.0, 82.0),
        WeatherTemplate::EditorialWeather => (248.0, 116.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &WeatherWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    snapshot: Option<&WeatherSnapshot>,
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
        WeatherTemplate::ForecastCard => render_forecast_card(
            canvas,
            inst,
            cfg,
            palette,
            snapshot,
            w_dip,
            dpi,
            minimal,
            card_hovered,
            hovered_zone,
        ),
        WeatherTemplate::MinimalBadge => render_minimal_badge(
            canvas,
            inst,
            cfg,
            palette,
            snapshot,
            w_dip,
            h_dip,
            dpi,
            minimal,
            card_hovered,
            hovered_zone,
        ),
        WeatherTemplate::EditorialWeather => render_editorial_weather(
            canvas,
            inst,
            cfg,
            palette,
            snapshot,
            w_dip,
            h_dip,
            dpi,
            minimal,
            card_hovered,
            hovered_zone,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_forecast_card(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &WeatherWidgetConfig,
    palette: &WidgetPalette,
    snapshot: Option<&WeatherSnapshot>,
    w_dip: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(1);
    let pad = 14.0;

    let Some(snap) = snapshot else {
        canvas.draw_weather_icon(w_dip * 0.5, 48.0, 38.0, WeatherIconKind::PartlyCloudy);
        let headline = if cfg.city_name.trim().is_empty() {
            "Weather not configured"
        } else {
            cfg.city_name.as_str()
        };
        let subline = if cfg.city_name.trim().is_empty() {
            "Select city in Widgets tab"
        } else {
            "Fetching forecast..."
        };
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            headline,
            pad,
            78.0,
            w_dip - pad * 2.0,
            20.0,
            TextAlign::Center,
            true,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            subline,
            pad,
            100.0,
            w_dip - pad * 2.0,
            16.0,
            TextAlign::Center,
            true,
            COL_TEXT_MUTED,
            minimal,
        );
        return zones;
    };

    // 1. Vector Weather Icon + Large Temp + City / Condition
    canvas.draw_weather_icon(pad + 22.0, 36.0, 38.0, snap.icon);

    let temp_val = format_temp(snap.temp_c, cfg.unit);
    canvas.draw_text_str(
        &canvas.fmt_hero_26,
        &temp_val,
        pad + 50.0,
        12.0,
        84.0,
        34.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    let city = if snap.city_name.trim().is_empty() {
        cfg.city_name.as_str()
    } else {
        snap.city_name.as_str()
    };
    let right_x = pad + 126.0;
    let right_w = w_dip - right_x - pad - 22.0;
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        city,
        right_x,
        15.0,
        right_w.max(48.0),
        16.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );
    let cond = if snap.is_cached {
        format!("{} · Cached", snap.condition_label)
    } else {
        snap.condition_label.clone()
    };
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        &cond,
        right_x,
        32.0,
        right_w.max(48.0),
        15.0,
        TextAlign::Leading,
        true,
        palette.secondary,
        minimal,
    );

    // Hover Refresh Button (top-right)
    push_refresh_button(
        canvas,
        inst,
        palette,
        w_dip - pad - 10.0,
        24.0,
        10.0,
        dpi,
        minimal,
        card_hovered,
        hovered_zone,
        &mut zones,
    );

    // 2. Compact Stats Row (Humidity · Wind · Feels)
    let feels = format_temp(snap.apparent_c, cfg.unit);
    let stats = format!(
        "Humidity {}%  ·  Wind {:.0} km/h  ·  Feels {}",
        snap.humidity_pct, snap.wind_kmh, feels
    );
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        &stats,
        pad,
        59.0,
        w_dip - pad * 2.0,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(216, 228, 245, 0.92)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    // 3. Divider + 4-Slot Hourly Forecast Strip
    canvas.draw_divider(pad, 81.0, w_dip - pad, palette, minimal);

    let slot_count = snap.hourly.len().min(4);
    if slot_count > 0 {
        let strip_w = w_dip - pad * 2.0;
        let slot_w = strip_w / (slot_count as f32);
        for (i, pt) in snap.hourly.iter().take(4).enumerate() {
            let sx = pad + (i as f32) * slot_w;
            let cx = sx + slot_w * 0.5;
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &pt.hour_label,
                sx,
                88.0,
                slot_w,
                14.0,
                TextAlign::Center,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
            canvas.draw_weather_icon(cx, 111.0, 18.0, pt.icon);
            let t = format_temp(pt.temp_c, cfg.unit);
            canvas.draw_text_str(
                &canvas.fmt_small_10_5,
                &t,
                sx,
                124.0,
                slot_w,
                15.0,
                TextAlign::Center,
                false,
                COL_TEXT_PRIMARY,
                minimal,
            );
        }
    }

    zones
}

#[allow(clippy::too_many_arguments)]
fn render_minimal_badge(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &WeatherWidgetConfig,
    palette: &WidgetPalette,
    snapshot: Option<&WeatherSnapshot>,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(1);
    let pad = 14.0;
    let cy = h_dip * 0.5;

    let Some(snap) = snapshot else {
        canvas.draw_weather_icon(pad + 22.0, cy, 36.0, WeatherIconKind::PartlyCloudy);
        let headline = if cfg.city_name.trim().is_empty() {
            "Set City"
        } else {
            cfg.city_name.as_str()
        };
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            headline,
            pad + 50.0,
            20.0,
            w_dip - pad * 2.0 - 50.0,
            20.0,
            TextAlign::Leading,
            true,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            "Open Widgets tab",
            pad + 50.0,
            42.0,
            w_dip - pad * 2.0 - 50.0,
            16.0,
            TextAlign::Leading,
            true,
            COL_TEXT_MUTED,
            minimal,
        );
        return zones;
    };

    // Large crisp vector weather icon on left
    canvas.draw_weather_icon(pad + 22.0, cy, 42.0, snap.icon);

    // Big temperature + city & condition beside it
    let temp_val = format_temp(snap.temp_c, cfg.unit);
    let text_x = pad + 54.0;
    let text_w = (w_dip - text_x - pad - 18.0).max(60.0);

    canvas.draw_text_str(
        &canvas.fmt_hero_26,
        &temp_val,
        text_x,
        10.0,
        text_w,
        32.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    let city = if snap.city_name.trim().is_empty() {
        cfg.city_name.as_str()
    } else {
        snap.city_name.as_str()
    };
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        city,
        text_x,
        42.0,
        text_w,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(232, 240, 252, 0.94)
        } else {
            COL_TEXT_PRIMARY
        },
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &snap.condition_label,
        text_x,
        59.0,
        text_w,
        13.0,
        TextAlign::Leading,
        true,
        palette.secondary,
        minimal,
    );

    // Hover Refresh button (top-right)
    push_refresh_button(
        canvas,
        inst,
        palette,
        w_dip - pad - 8.0,
        20.0,
        9.0,
        dpi,
        minimal,
        card_hovered,
        hovered_zone,
        &mut zones,
    );

    zones
}

/// `EditorialWeather` (`248×116dp`):
/// Giant translucent `74dp` temperature numeral behind overlapping crisp uppercase condition text,
/// vector weather icon, uppercase city badge, and `H: 72% · W: 11 km/h` footer.
#[allow(clippy::too_many_arguments)]
fn render_editorial_weather(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &WeatherWidgetConfig,
    palette: &WidgetPalette,
    snapshot: Option<&WeatherSnapshot>,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(1);
    let pad = 14.0;
    let inner_w = w_dip - pad * 2.0;

    let Some(snap) = snapshot else {
        canvas.draw_text_str(
            &canvas.fmt_poster_74,
            "--°",
            pad,
            4.0,
            inner_w,
            80.0,
            TextAlign::Center,
            false,
            with_alpha(palette.secondary, 0.28),
            false,
        );
        canvas.draw_weather_icon(w_dip - pad - 24.0, 28.0, 28.0, WeatherIconKind::PartlyCloudy);
        let headline = if cfg.city_name.trim().is_empty() {
            "SET CITY"
        } else {
            cfg.city_name.as_str()
        };
        canvas.draw_glow_text_str(
            &canvas.fmt_title_15,
            &headline.to_uppercase(),
            pad,
            40.0,
            inner_w,
            20.0,
            TextAlign::Center,
            true,
            rgba_f(255, 255, 255, 1.0),
            palette.secondary,
            true,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            "Select city in Widgets tab",
            pad,
            h_dip - 26.0,
            inner_w,
            16.0,
            TextAlign::Center,
            true,
            COL_TEXT_MUTED,
            minimal,
        );
        return zones;
    };

    // 1. Clean refined editorial temperature numeral on the left (zero text overlap!)
    let temp_num = match cfg.unit {
        TemperatureUnit::Celsius => format!("{:.0}°", snap.temp_c.round()),
        TemperatureUnit::Fahrenheit => format!("{:.0}°", celsius_to_fahrenheit(snap.temp_c).round()),
    };
    canvas.draw_text_str(
        &canvas.fmt_hero_40,
        &temp_num,
        pad,
        16.0,
        86.0,
        52.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        true,
    );

    // Subtle vertical hairline separating temperature from city/condition
    let sep_x = pad + 88.0;
    if let Ok(sep_brush) = canvas.solid_brush(with_alpha(palette.secondary, 0.28)) {
        unsafe {
            canvas.dc_rt.DrawLine(
                windows_numerics::Vector2::new(sep_x, 20.0),
                windows_numerics::Vector2::new(sep_x, 68.0),
                &sep_brush,
                1.0,
                None,
            );
        }
    }

    // 2. Crisp vector weather icon anchored top-right
    canvas.draw_weather_icon(w_dip - pad - 20.0, 36.0, 30.0, snap.icon);

    // 3. Cleanly stacked city & condition to the right of the hairline
    let city = if snap.city_name.trim().is_empty() {
        cfg.city_name.as_str()
    } else {
        snap.city_name.as_str()
    };
    let right_x = sep_x + 10.0;
    let right_w = (w_dip - right_x - pad - 38.0).max(56.0);
    let city_badge = city.to_uppercase();
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &city_badge,
        right_x,
        22.0,
        right_w,
        14.0,
        TextAlign::Leading,
        true,
        palette.secondary,
        true,
    );

    let cond_upper = snap.condition_label.to_uppercase();
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        &cond_upper,
        right_x,
        40.0,
        right_w,
        20.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        true,
    );

    // 4. Thin divider + `H: 72% · W: 11 km/h` editorial footer
    canvas.draw_divider(pad, 84.0, w_dip - pad, palette, minimal);
    let footer = if snap.is_cached {
        format!(
            "H: {}%  ·  W: {:.0} km/h  ·  CACHED",
            snap.humidity_pct, snap.wind_kmh
        )
    } else {
        format!("H: {}%  ·  W: {:.0} km/h", snap.humidity_pct, snap.wind_kmh)
    };
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        &footer,
        pad,
        90.0,
        inner_w,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(226, 236, 252, 0.92)
        } else {
            COL_TEXT_MUTED
        },
        true,
    );

    // 5. Hover refresh button (top-right corner)
    push_refresh_button(
        canvas,
        inst,
        palette,
        w_dip - pad - 8.0,
        14.0,
        8.5,
        dpi,
        minimal,
        card_hovered,
        hovered_zone,
        &mut zones,
    );

    zones
}

#[allow(clippy::too_many_arguments)]
fn push_refresh_button(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    cx: f32,
    cy: f32,
    r: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
    zones: &mut Vec<WidgetHitZone>,
) {
    let ref_idx = zones.len();
    let ref_hov = hovered_zone == Some(ref_idx);
    if card_hovered || ref_hov {
        canvas.draw_circle_button(cx, cy, r, ref_hov, false, palette, minimal);
        canvas.draw_refresh(
            cx,
            cy,
            r * 0.45,
            if ref_hov {
                palette.secondary
            } else {
                COL_TEXT_PRIMARY
            },
        );
    }
    let ref_rect = D2D_RECT_F {
        left: cx - r,
        top: cy - r,
        right: cx + r,
        bottom: cy + r,
    };
    let (rx, ry, rw, rh) = dip_rect_to_phys(ref_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: rx,
        y: ry,
        w: rw,
        h: rh,
        action: WidgetActionKind::WeatherRefresh,
    });
}

fn format_temp(temp_c: f32, unit: TemperatureUnit) -> String {
    match unit {
        TemperatureUnit::Celsius => format!("{:.0}°C", temp_c.round()),
        TemperatureUnit::Fahrenheit => format!("{:.0}°F", celsius_to_fahrenheit(temp_c).round()),
    }
}
