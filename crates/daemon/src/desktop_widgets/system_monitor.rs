//! System Monitor Widget — 4 Bespoke Direct2D Templates:
//! - `SparklineDeck` (`276×164dp`) — CPU%, RAM GB/%, GPU VRAM/FPS + 60-sample sparklines
//! - `RadialGauges` (`288×132dp`) — 3 precision 270° cockpit radial arc gauges (CPU, RAM, GPU)
//! - `CompactTelemetry` (`284×62dp`) — slim horizontal telemetry deck with hairline dividers
//! - `EditorialHud` (`228×148dp`) — sleek vertical typographic CPU/RAM/GPU stack with hairline rules

use std::f32::consts::PI;

use rwe_core::{
    DaemonTelemetry, DesktopWidgetInstanceConfig, DesktopWidgetStyle, SystemMetricsSnapshot,
    SystemMonitorTemplate, SystemMonitorWidgetConfig,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1Brush};
use windows_core::Interface;
use windows_numerics::Vector2;

use super::canvas::{
    COL_CRIT_CORAL, COL_GOOD_GREEN, COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE,
    COL_WARN_AMBER, DesktopD2dCanvas, TextAlign, rgba_f,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::WidgetHitZone;

pub const fn base_size_dip(cfg: &SystemMonitorWidgetConfig) -> (f32, f32) {
    match cfg.template {
        SystemMonitorTemplate::SparklineDeck => (276.0, 164.0),
        SystemMonitorTemplate::RadialGauges => (288.0, 132.0),
        SystemMonitorTemplate::CompactTelemetry => (284.0, 62.0),
        SystemMonitorTemplate::EditorialHud => (228.0, 148.0),
    }
}

#[inline]
fn themed_threshold(ratio: f32, palette: &WidgetPalette) -> D2D1_COLOR_F {
    if ratio > 0.90 {
        COL_CRIT_CORAL
    } else if ratio > 0.75 {
        COL_WARN_AMBER
    } else {
        palette.secondary
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &SystemMonitorWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
    cpu_history: &[f32],
    ram_history: &[f32],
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
        SystemMonitorTemplate::SparklineDeck => render_sparkline_deck(
            canvas,
            cfg,
            palette,
            metrics,
            telemetry,
            cpu_history,
            ram_history,
            w_dip,
            minimal,
        ),
        SystemMonitorTemplate::RadialGauges => {
            render_radial_gauges(canvas, palette, metrics, telemetry, w_dip, h_dip, minimal);
        }
        SystemMonitorTemplate::CompactTelemetry => {
            render_compact_telemetry(canvas, palette, metrics, telemetry, w_dip, h_dip, minimal);
        }
        SystemMonitorTemplate::EditorialHud => {
            render_editorial_hud(canvas, palette, metrics, telemetry, w_dip, h_dip, minimal);
        }
    }

    Vec::new()
}

#[allow(clippy::too_many_arguments)]
fn render_sparkline_deck(
    canvas: &DesktopD2dCanvas,
    cfg: &SystemMonitorWidgetConfig,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
    cpu_history: &[f32],
    ram_history: &[f32],
    w_dip: f32,
    minimal: bool,
) {
    let pad = 14.0;
    let inner_w = w_dip - pad * 2.0;

    // 1. Header: Live Status Dot + "SYSTEM MONITOR"
    let dot = D2D1_ELLIPSE {
        point: Vector2::new(pad + 4.0, 20.0),
        radiusX: 3.2,
        radiusY: 3.2,
    };
    if let Ok(db) = canvas.solid_brush(COL_GOOD_GREEN) {
        unsafe {
            canvas.dc_rt.FillEllipse(&dot, &db);
        }
    }
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        "SYSTEM MONITOR",
        pad + 12.0,
        13.0,
        130.0,
        14.0,
        TextAlign::Leading,
        false,
        palette.secondary,
        minimal,
    );

    // 2. CPU Section
    let cpu_pct = metrics.cpu_percent.clamp(0.0, 100.0);
    let cpu_ratio = cpu_pct / 100.0;
    let cpu_col = themed_threshold(cpu_ratio, palette);

    let cpu_y = 33.0;
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        "CPU",
        pad,
        cpu_y,
        40.0,
        14.0,
        TextAlign::Leading,
        false,
        COL_TEXT_MUTED,
        minimal,
    );
    let cpu_val = format!("{:.0}%", cpu_pct.round());
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &cpu_val,
        pad + inner_w - 50.0,
        cpu_y - 1.0,
        50.0,
        15.0,
        TextAlign::Trailing,
        false,
        cpu_col,
        minimal,
    );
    canvas.draw_progress_bar(
        D2D_RECT_F {
            left: pad,
            top: cpu_y + 16.0,
            right: pad + inner_w,
            bottom: cpu_y + 20.0,
        },
        cpu_ratio,
        palette.primary,
        cpu_col,
        minimal,
    );

    if cfg.show_sparklines {
        canvas.draw_sparkline(
            D2D_RECT_F {
                left: pad,
                top: cpu_y + 23.0,
                right: pad + inner_w,
                bottom: cpu_y + 44.0,
            },
            cpu_history,
            100.0,
            cpu_col,
            with_alpha(palette.secondary, 0.28),
            with_alpha(palette.primary, 0.02),
        );
    }

    // 3. RAM Section
    let ram_pct = f32::from(metrics.ram_percent.min(100));
    let ram_ratio = ram_pct / 100.0;
    let ram_col = themed_threshold(ram_ratio, palette);

    let ram_y = if cfg.show_sparklines { 84.0 } else { 68.0 };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        "RAM",
        pad,
        ram_y,
        40.0,
        14.0,
        TextAlign::Leading,
        false,
        COL_TEXT_MUTED,
        minimal,
    );
    let used_gb = (metrics.ram_used_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let total_gb = (metrics.ram_total_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let ram_val = if total_gb > 0.1 {
        format!("{used_gb:.1} / {total_gb:.0} GB ({:.0}%)", ram_pct)
    } else {
        format!("{:.0}%", ram_pct)
    };
    canvas.draw_text_str(
        &canvas.fmt_mono_11,
        &ram_val,
        pad + 42.0,
        ram_y - 1.0,
        inner_w - 42.0,
        15.0,
        TextAlign::Trailing,
        true,
        ram_col,
        minimal,
    );
    canvas.draw_progress_bar(
        D2D_RECT_F {
            left: pad,
            top: ram_y + 16.0,
            right: pad + inner_w,
            bottom: ram_y + 20.0,
        },
        ram_ratio,
        palette.primary,
        ram_col,
        minimal,
    );

    if cfg.show_sparklines {
        canvas.draw_sparkline(
            D2D_RECT_F {
                left: pad,
                top: ram_y + 23.0,
                right: pad + inner_w,
                bottom: ram_y + 44.0,
            },
            ram_history,
            100.0,
            palette.glow,
            with_alpha(palette.glow, 0.24),
            with_alpha(palette.primary, 0.02),
        );
    }

    // 4. Optional GPU VRAM & Wallpaper FPS Footer
    if cfg.show_gpu_vram {
        canvas.draw_divider(pad, 136.0, pad + inner_w, palette, minimal);
        let max_fps = telemetry
            .monitors
            .iter()
            .map(|m| m.fps)
            .fold(0.0f32, f32::max);
        let vram_mb = telemetry.vram_bytes / (1024 * 1024);
        let gpu_text = if vram_mb == 0 && max_fps < 0.5 {
            "Wallpaper GPU: IDLE (0 FPS)".to_string()
        } else {
            format!("VRAM {vram_mb} MB  ·  Wallpaper {max_fps:.0} FPS")
        };
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            &gpu_text,
            pad,
            141.0,
            inner_w,
            16.0,
            TextAlign::Leading,
            true,
            if vram_mb == 0 && max_fps < 0.5 {
                COL_TEXT_SUBTLE
            } else {
                COL_TEXT_PRIMARY
            },
            minimal,
        );
    }
}

fn render_radial_gauges(
    canvas: &DesktopD2dCanvas,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let pad = 14.0;
    let inner_w = w_dip - pad * 2.0;

    // Header bar
    let dot = D2D1_ELLIPSE {
        point: Vector2::new(pad + 4.0, 18.0),
        radiusX: 3.0,
        radiusY: 3.0,
    };
    if let Ok(db) = canvas.solid_brush(COL_GOOD_GREEN) {
        unsafe {
            canvas.dc_rt.FillEllipse(&dot, &db);
        }
    }
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        "SYSTEM TELEMETRY",
        pad + 12.0,
        11.0,
        150.0,
        14.0,
        TextAlign::Leading,
        false,
        palette.secondary,
        minimal,
    );

    let max_fps = telemetry
        .monitors
        .iter()
        .map(|m| m.fps)
        .fold(0.0f32, f32::max);
    let fps_badge = if max_fps < 0.5 {
        "0 FPS".to_string()
    } else {
        format!("{max_fps:.0} FPS")
    };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        &fps_badge,
        w_dip - pad - 60.0,
        11.0,
        60.0,
        14.0,
        TextAlign::Trailing,
        false,
        COL_TEXT_SUBTLE,
        minimal,
    );

    let cpu_ratio = (metrics.cpu_percent / 100.0).clamp(0.0, 1.0);
    let ram_ratio = (f32::from(metrics.ram_percent.min(100)) / 100.0).clamp(0.0, 1.0);
    let vram_mb = telemetry.vram_bytes / (1024 * 1024);
    let gpu_ratio = if telemetry.gpu_percent > 0.5 {
        (telemetry.gpu_percent / 100.0).clamp(0.0, 1.0)
    } else {
        (vram_mb as f32 / 1024.0).clamp(0.0, 1.0)
    };
    let gpu_val_str = if telemetry.gpu_percent > 0.5 {
        format!("{:.0}%", telemetry.gpu_percent.round())
    } else if vram_mb > 0 {
        format!("{vram_mb}M")
    } else {
        "IDLE".to_string()
    };

    let gauges = [
        ("CPU", format!("{:.0}%", metrics.cpu_percent.round()), cpu_ratio),
        ("RAM", format!("{}%", metrics.ram_percent.min(100)), ram_ratio),
        ("GPU", gpu_val_str, gpu_ratio),
    ];

    let col_w = inner_w / 3.0;
    let gauge_cy = 72.0;
    let gauge_r = 31.0;
    let start_rad = 0.75 * PI; // 135° (bottom-left)
    let sweep_full = 1.5 * PI; // 270° open-bottom cockpit arc

    for (i, (label, val_txt, ratio)) in gauges.iter().enumerate() {
        let cx = pad + col_w * (i as f32 + 0.5);

        // Dark glass track arc
        canvas.draw_arc(
            cx,
            gauge_cy,
            gauge_r,
            start_rad,
            start_rad + sweep_full,
            5.0,
            if minimal {
                rgba_f(10, 14, 23, 0.55)
            } else {
                rgba_f(255, 255, 255, 0.10)
            },
        );

        let end_col = themed_threshold(*ratio, palette);
        let active_sweep = (*ratio).clamp(0.02, 1.0) * sweep_full;
        if let Ok(grad) = canvas.horizontal_gradient(
            cx - gauge_r,
            cx + gauge_r,
            palette.primary,
            end_col,
        ) && let Ok(base_b) = grad.cast::<ID2D1Brush>()
        {
            canvas.draw_arc_with_brush(
                cx,
                gauge_cy,
                gauge_r,
                start_rad,
                start_rad + active_sweep,
                5.0,
                &base_b,
            );
        }

        // Bright glowing tip dot at the end of the active arc
        let tip_ang = start_rad + active_sweep;
        let tip_x = cx + gauge_r * tip_ang.cos();
        let tip_y = gauge_cy + gauge_r * tip_ang.sin();
        if let Ok(glow_b) = canvas.solid_brush(with_alpha(end_col, 0.36)) {
            let halo = D2D1_ELLIPSE {
                point: Vector2::new(tip_x, tip_y),
                radiusX: 5.0,
                radiusY: 5.0,
            };
            unsafe {
                canvas.dc_rt.FillEllipse(&halo, &glow_b);
            }
        }
        if let Ok(core_b) = canvas.solid_brush(COL_TEXT_PRIMARY) {
            let dot = D2D1_ELLIPSE {
                point: Vector2::new(tip_x, tip_y),
                radiusX: 2.2,
                radiusY: 2.2,
            };
            unsafe {
                canvas.dc_rt.FillEllipse(&dot, &core_b);
            }
        }

        // Centered tabular readout
        canvas.draw_text_str(
            &canvas.fmt_title_15,
            val_txt,
            cx - gauge_r + 4.0,
            gauge_cy - 10.0,
            (gauge_r - 4.0) * 2.0,
            20.0,
            TextAlign::Center,
            false,
            COL_TEXT_PRIMARY,
            minimal,
        );

        // Crisp caption underneath
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            label,
            cx - 32.0,
            h_dip - 24.0,
            64.0,
            14.0,
            TextAlign::Center,
            false,
            COL_TEXT_MUTED,
            minimal,
        );
    }
}

fn render_compact_telemetry(
    canvas: &DesktopD2dCanvas,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let pad = 12.0;
    let inner_w = w_dip - pad * 2.0;
    let col_w = inner_w / 3.0;

    let cpu_pct = metrics.cpu_percent.clamp(0.0, 100.0);
    let ram_pct = f32::from(metrics.ram_percent.min(100));
    let used_gb = (metrics.ram_used_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let ram_str = if metrics.ram_total_bytes > 0 {
        format!("{used_gb:.1} GB")
    } else {
        format!("{ram_pct:.0}%")
    };

    let max_fps = telemetry
        .monitors
        .iter()
        .map(|m| m.fps)
        .fold(0.0f32, f32::max);
    let vram_mb = telemetry.vram_bytes / (1024 * 1024);
    let gpu_str = if max_fps >= 0.5 {
        format!("{max_fps:.0} FPS")
    } else if vram_mb > 0 {
        format!("{vram_mb} MB")
    } else {
        "IDLE".to_string()
    };
    let gpu_ratio = if max_fps >= 0.5 {
        (max_fps / 60.0).clamp(0.1, 1.0)
    } else if vram_mb > 0 {
        (vram_mb as f32 / 1024.0).clamp(0.1, 1.0)
    } else {
        0.0
    };

    let cols = [
        ("CPU", format!("{cpu_pct:.0}%"), cpu_pct / 100.0),
        ("RAM", ram_str, ram_pct / 100.0),
        ("GPU", gpu_str, gpu_ratio),
    ];

    for (i, (label, val, ratio)) in cols.iter().enumerate() {
        let x0 = pad + (i as f32) * col_w;
        if i > 0
            && let Ok(div_b) = canvas.solid_brush(with_alpha(palette.secondary, 0.16))
        {
            let x_snap = x0.floor() + 0.5;
            unsafe {
                canvas.dc_rt.DrawLine(
                    Vector2::new(x_snap, 11.0),
                    Vector2::new(x_snap, h_dip - 11.0),
                    &div_b,
                    1.0,
                    None,
                );
            }
        }

        let cell_pad = 7.0;
        let cw = col_w - cell_pad * 2.0;
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            label,
            x0 + cell_pad,
            9.0,
            cw,
            13.0,
            TextAlign::Leading,
            false,
            COL_TEXT_MUTED,
            minimal,
        );
        let val_col = themed_threshold(*ratio, palette);
        canvas.draw_text_str(
            &canvas.fmt_mono_11,
            val,
            x0 + cell_pad,
            24.0,
            cw,
            18.0,
            TextAlign::Leading,
            true,
            COL_TEXT_PRIMARY,
            minimal,
        );
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: x0 + cell_pad,
                top: h_dip - 12.0,
                right: x0 + cell_pad + cw,
                bottom: h_dip - 9.0,
            },
            *ratio,
            palette.primary,
            val_col,
            minimal,
        );
    }
}

/// `EditorialHud` (`228×148dp`):
/// Sleek vertical ultra-clean typographic CPU / RAM / GPU stack with thin left vertical accent
/// rail, right-aligned big tabular figures, and whisper-thin 2dp accent underlines.
fn render_editorial_hud(
    canvas: &DesktopD2dCanvas,
    palette: &WidgetPalette,
    metrics: &SystemMetricsSnapshot,
    telemetry: &DaemonTelemetry,
    w_dip: f32,
    h_dip: f32,
    minimal: bool,
) {
    let rail_x = 14.0;
    let body_x = 24.0;
    let pad_r = 16.0;
    let body_w = (w_dip - body_x - pad_r).max(120.0);

    // 1. Thin left vertical gradient accent rail + bright top dot node
    if let Ok(rail_grad) = canvas.vertical_gradient(
        16.0,
        h_dip - 16.0,
        palette.secondary,
        with_alpha(palette.primary, 0.36),
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(rail_x, 16.0),
                Vector2::new(rail_x, h_dip - 16.0),
                &rail_grad,
                2.0,
                Some(&canvas.round_stroke),
            );
        }
    }
    if let Ok(dot_b) = canvas.solid_brush(palette.secondary) {
        let dot = D2D1_ELLIPSE {
            point: Vector2::new(rail_x, 18.0),
            radiusX: 2.6,
            radiusY: 2.6,
        };
        unsafe {
            canvas.dc_rt.FillEllipse(&dot, &dot_b);
        }
    }

    // 2. Build 3 stacked editorial rows: CPU, RAM, GPU
    let cpu_pct = metrics.cpu_percent.clamp(0.0, 100.0);
    let cpu_ratio = cpu_pct / 100.0;

    let ram_pct = f32::from(metrics.ram_percent.min(100));
    let ram_ratio = ram_pct / 100.0;
    let used_gb = (metrics.ram_used_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let total_gb = (metrics.ram_total_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let ram_sub = if total_gb > 0.1 {
        format!("{used_gb:.1} / {total_gb:.0} GB")
    } else {
        "MEMORY".to_string()
    };

    let max_fps = telemetry
        .monitors
        .iter()
        .map(|m| m.fps)
        .fold(0.0f32, f32::max);
    let vram_mb = telemetry.vram_bytes / (1024 * 1024);
    let (gpu_val, gpu_sub, gpu_ratio) = if telemetry.gpu_percent > 0.5 {
        (
            format!("{:.0}%", telemetry.gpu_percent.round()),
            format!("{vram_mb} MB VRAM"),
            (telemetry.gpu_percent / 100.0).clamp(0.0, 1.0),
        )
    } else if max_fps >= 0.5 {
        (
            format!("{max_fps:.0} FPS"),
            format!("{vram_mb} MB VRAM"),
            (max_fps / 60.0).clamp(0.1, 1.0),
        )
    } else if vram_mb > 0 {
        (
            format!("{vram_mb}M"),
            "VRAM".to_string(),
            (vram_mb as f32 / 1024.0).clamp(0.08, 1.0),
        )
    } else {
        ("IDLE".to_string(), "0 FPS".to_string(), 0.04)
    };

    let rows = [
        ("C P U", "PROCESSOR".to_string(), format!("{:.0}%", cpu_pct.round()), cpu_ratio),
        ("R A M", ram_sub, format!("{:.0}%", ram_pct), ram_ratio),
        ("G P U", gpu_sub, gpu_val, gpu_ratio),
    ];

    let start_y = 14.0;
    let row_step = 40.0;

    for (i, (label, sub, value, ratio)) in rows.iter().enumerate() {
        let y = start_y + (i as f32) * row_step;
        let accent_col = themed_threshold(*ratio, palette);

        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            label,
            body_x,
            y + 2.0,
            78.0,
            14.0,
            TextAlign::Leading,
            false,
            palette.secondary,
            true,
        );
        canvas.draw_text_str(
            &canvas.fmt_small_10_5,
            sub,
            body_x,
            y + 16.0,
            92.0,
            14.0,
            TextAlign::Leading,
            true,
            if minimal {
                rgba_f(206, 218, 238, 0.86)
            } else {
                COL_TEXT_SUBTLE
            },
            minimal,
        );

        // Right-aligned big tabular figure
        canvas.draw_text_str(
            &canvas.fmt_hero_26,
            value,
            body_x + 76.0,
            y - 2.0,
            body_w - 76.0,
            30.0,
            TextAlign::Trailing,
            true,
            if *ratio > 0.75 {
                accent_col
            } else {
                COL_TEXT_PRIMARY
            },
            true,
        );

        // Whisper-thin 2dp accent underline hairline
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: body_x,
                top: y + 32.0,
                right: body_x + body_w,
                bottom: y + 34.0,
            },
            *ratio,
            palette.primary,
            accent_col,
            minimal,
        );
    }
}
