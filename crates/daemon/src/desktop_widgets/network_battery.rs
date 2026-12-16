//! Network & Battery Widget — 2 Bespoke Direct2D Templates:
//! - `DualDeck` (`264×138dp`) — real-time ↓/↑ throughput + mini sparkline + session totals + battery
//! - `SlimCapsule` (`284×58dp`) — ultra-clean single-row capsule with live rates + battery pill

use rwe_core::{
    DesktopWidgetInstanceConfig, DesktopWidgetStyle, NetworkBatteryTemplate,
    NetworkBatteryWidgetConfig, SystemMetricsSnapshot,
};
use rwe_win_desktop::{format_bytes_rate, format_bytes_total, format_duration_hm};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows_numerics::Vector2;

use super::canvas::{
    COL_CRIT_CORAL, COL_GOOD_GREEN, COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE,
    COL_WARN_AMBER, DesktopD2dCanvas, TextAlign,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::WidgetHitZone;

pub const fn base_size_dip(cfg: &NetworkBatteryWidgetConfig) -> (f32, f32) {
    match cfg.template {
        NetworkBatteryTemplate::DualDeck => (264.0, 138.0),
        NetworkBatteryTemplate::SlimCapsule => (284.0, 58.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &NetworkBatteryWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    metrics: &SystemMetricsSnapshot,
    net_down_history: &[f32],
    net_up_history: &[f32],
    card_hovered: bool,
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
        NetworkBatteryTemplate::DualDeck => render_dual_deck(
            canvas,
            cfg,
            palette,
            metrics,
            net_down_history,
            net_up_history,
            w_dip,
            minimal,
        ),
        NetworkBatteryTemplate::SlimCapsule => {
            render_slim_capsule(canvas, palette, metrics, w_dip, h_dip, minimal);
        }
    }

    Vec::new()
}

#[allow(clippy::too_many_arguments)]
fn render_dual_deck(
    canvas: &DesktopD2dCanvas,
    cfg: &NetworkBatteryWidgetConfig,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    net_down_history: &[f32],
    net_up_history: &[f32],
    w_dip: f32,
    minimal: bool,
) {
    let pad = 14.0;
    let inner_w = w_dip - pad * 2.0;
    let half_w = inner_w * 0.5;

    // 1. Network ↓ Download & ↑ Upload Real-Time Speeds
    canvas.draw_arrow_down(pad + 5.0, 22.0, 4.5, palette.secondary);
    let dn_str = format_bytes_rate(metrics.net_down_bps);
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &dn_str,
        pad + 14.0,
        14.0,
        half_w - 16.0,
        16.0,
        TextAlign::Leading,
        true,
        palette.secondary,
        minimal,
    );

    canvas.draw_arrow_up(pad + half_w + 5.0, 22.0, 4.5, palette.glow);
    let up_str = format_bytes_rate(metrics.net_up_bps);
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &up_str,
        pad + half_w + 14.0,
        14.0,
        half_w - 14.0,
        16.0,
        TextAlign::Leading,
        true,
        palette.glow,
        minimal,
    );

    // 2. Dual-Series Mini Sparkline (auto-scaled to recent peak, min 128 KB/s)
    if cfg.show_graph {
        let peak_dn = net_down_history.iter().copied().fold(0.0f32, f32::max);
        let peak_up = net_up_history.iter().copied().fold(0.0f32, f32::max);
        let scale_max = peak_dn.max(peak_up).max(128.0 * 1024.0);
        let graph_rect = D2D_RECT_F {
            left: pad,
            top: 35.0,
            right: pad + inner_w,
            bottom: 65.0,
        };
        canvas.draw_sparkline(
            graph_rect,
            net_down_history,
            scale_max,
            palette.secondary,
            with_alpha(palette.secondary, 0.24),
            with_alpha(palette.primary, 0.02),
        );
        canvas.draw_sparkline(
            graph_rect,
            net_up_history,
            scale_max,
            palette.primary,
            with_alpha(palette.primary, 0.16),
            with_alpha(palette.primary, 0.0),
        );
    }

    // 3. Optional Session Totals (`Session: ↓ X · ↑ Y`)
    if cfg.show_session_totals {
        let sess_y = if cfg.show_graph { 68.0 } else { 42.0 };
        let sess_txt = format!(
            "Session  ↓ {}  ·  ↑ {}",
            format_bytes_total(metrics.net_session_rx_bytes),
            format_bytes_total(metrics.net_session_tx_bytes)
        );
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            &sess_txt,
            pad,
            sess_y,
            inner_w,
            14.0,
            TextAlign::Leading,
            true,
            COL_TEXT_SUBTLE,
            minimal,
        );
    }

    // 4. Divider + Battery Section
    canvas.draw_divider(pad, 87.0, pad + inner_w, palette, minimal);

    canvas.draw_battery_glyph(
        pad,
        98.0,
        24.0,
        12.0,
        metrics.battery_percent,
        metrics.battery_charging,
        metrics.on_ac_power,
    );

    if let Some(pct) = metrics.battery_percent {
        let pct_str = format!("{pct}%");
        let status_str = if metrics.battery_charging {
            "Charging · AC".to_string()
        } else if metrics.on_ac_power {
            "Plugged In · AC".to_string()
        } else if let Some(rem) = metrics.battery_life_secs {
            format!("{} left", format_duration_hm(rem))
        } else {
            "On Battery".to_string()
        };

        let bat_col = if metrics.battery_charging {
            COL_GOOD_GREEN
        } else if pct <= 20 {
            COL_CRIT_CORAL
        } else if pct <= 40 {
            COL_WARN_AMBER
        } else {
            palette.secondary
        };

        canvas.draw_text_str(
            &canvas.fmt_body_12,
            &pct_str,
            pad + 30.0,
            95.0,
            42.0,
            18.0,
            TextAlign::Leading,
            false,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            &status_str,
            pad + 74.0,
            96.0,
            inner_w - 74.0,
            16.0,
            TextAlign::Trailing,
            true,
            if metrics.battery_charging {
                COL_GOOD_GREEN
            } else {
                COL_TEXT_MUTED
            },
            minimal,
        );

        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: pad,
                top: 118.0,
                right: pad + inner_w,
                bottom: 123.0,
            },
            f32::from(pct.min(100)) / 100.0,
            palette.primary,
            bat_col,
            minimal,
        );
    } else {
        canvas.draw_text_str(
            &canvas.fmt_body_12,
            "Desktop AC",
            pad + 30.0,
            95.0,
            100.0,
            18.0,
            TextAlign::Leading,
            false,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            "No Battery Detected",
            pad + 120.0,
            96.0,
            inner_w - 120.0,
            16.0,
            TextAlign::Trailing,
            true,
            COL_TEXT_SUBTLE,
            minimal,
        );
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: pad,
                top: 118.0,
                right: pad + inner_w,
                bottom: 123.0,
            },
            1.0,
            palette.primary,
            COL_GOOD_GREEN,
            minimal,
        );
    }
}

fn render_slim_capsule(
    canvas: &DesktopD2dCanvas,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let pad = 14.0;
    let div_x = w_dip * 0.54;

    // Left half: Stacked ↓ and ↑ live throughput
    let dn_str = format_bytes_rate(metrics.net_down_bps);
    let up_str = format_bytes_rate(metrics.net_up_bps);

    canvas.draw_arrow_down(pad + 4.0, 19.0, 4.0, palette.secondary);
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &dn_str,
        pad + 14.0,
        11.0,
        div_x - pad - 20.0,
        16.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );

    canvas.draw_arrow_up(pad + 4.0, 39.0, 4.0, palette.glow);
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &up_str,
        pad + 14.0,
        31.0,
        div_x - pad - 20.0,
        16.0,
        TextAlign::Leading,
        true,
        COL_TEXT_MUTED,
        minimal,
    );

    // Subtle vertical hairline divider
    if let Ok(db) = canvas.solid_brush(with_alpha(palette.secondary, 0.18)) {
        let x_snap = div_x.floor() + 0.5;
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(x_snap, 11.0),
                Vector2::new(x_snap, h_dip - 11.0),
                &db,
                1.0,
                None,
            );
        }
    }

    // Right half: Battery glyph + % + remaining time / AC status
    let rx = div_x + 12.0;
    let rw = (w_dip - rx - pad).max(60.0);
    canvas.draw_battery_glyph(
        rx,
        14.0,
        22.0,
        11.0,
        metrics.battery_percent,
        metrics.battery_charging,
        metrics.on_ac_power,
    );

    if let Some(pct) = metrics.battery_percent {
        canvas.draw_text_str(
            &canvas.fmt_body_12,
            &format!("{pct}%"),
            rx + 28.0,
            11.0,
            rw - 28.0,
            16.0,
            TextAlign::Leading,
            false,
            COL_TEXT_PRIMARY,
            minimal,
        );
        let sub = if metrics.battery_charging {
            "Charging".to_string()
        } else if metrics.on_ac_power {
            "AC Power".to_string()
        } else if let Some(rem) = metrics.battery_life_secs {
            format!("{} left", format_duration_hm(rem))
        } else {
            "Battery".to_string()
        };
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            &sub,
            rx,
            32.0,
            rw,
            14.0,
            TextAlign::Leading,
            true,
            if metrics.battery_charging {
                COL_GOOD_GREEN
            } else {
                COL_TEXT_MUTED
            },
            minimal,
        );
    } else {
        canvas.draw_text_str(
            &canvas.fmt_body_12,
            "AC Power",
            rx + 28.0,
            11.0,
            rw - 28.0,
            16.0,
            TextAlign::Leading,
            true,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            "Desktop",
            rx,
            32.0,
            rw,
            14.0,
            TextAlign::Leading,
            true,
            COL_TEXT_SUBTLE,
            minimal,
        );
    }
}
