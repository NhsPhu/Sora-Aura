//! Countdown & Pomodoro Timer Widget — 3 Bespoke Direct2D Templates:
//! - `RadialRing` (`264×152dp`) — circular arc ring + mode badge + pill controls
//! - `FocusBanner` (`300×84dp`) — wide horizontal focus bar with Pomodoro dots + linear progress
//! - `EditorialClock` (`268×122dp`) — giant translucent `MM:SS` behind luminous italic mode label + hairline progress

use std::f32::consts::{FRAC_PI_2, TAU};

use rwe_core::{
    DesktopTimerAction, DesktopWidgetInstanceConfig, DesktopWidgetStyle, TimerMode, TimerTemplate,
    TimerWidgetConfig,
};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows_numerics::Vector2;

use super::canvas::{
    COL_GOOD_GREEN, COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_WARN_AMBER, DesktopD2dCanvas, TextAlign,
    dip_rect_to_phys, rgba_f,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::{TimerRuntimeState, WidgetActionKind, WidgetHitZone};

pub const fn base_size_dip(cfg: &TimerWidgetConfig) -> (f32, f32) {
    match cfg.template {
        TimerTemplate::RadialRing => (264.0, 152.0),
        TimerTemplate::FocusBanner => (300.0, 84.0),
        TimerTemplate::EditorialClock => (268.0, 122.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &TimerWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    timer: &TimerRuntimeState,
    dpi: u32,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let (w_dip, h_dip) = base_size_dip(cfg);
    let minimal = inst.style == DesktopWidgetStyle::MinimalFloating;
    let pulse = timer.alert_pulse_alpha_at(anim_t);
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
        pulse,
    );

    match cfg.template {
        TimerTemplate::RadialRing => render_radial_ring(
            canvas,
            inst,
            palette,
            timer,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
        TimerTemplate::FocusBanner => render_focus_banner(
            canvas,
            inst,
            palette,
            timer,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
        TimerTemplate::EditorialClock => render_editorial_clock(
            canvas,
            inst,
            palette,
            timer,
            w_dip,
            h_dip,
            dpi,
            minimal,
            card_hovered,
            hovered_zone,
        ),
    }
}

fn format_timer_secs(secs: u32) -> String {
    if secs >= 3600 {
        format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_radial_ring(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    timer: &TimerRuntimeState,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 14.0;

    // 1. Left Circular Progress Ring around MM:SS readout
    let ring_cx = 64.0;
    let ring_cy = h_dip * 0.5;
    let ring_r = 46.0;

    let track_ell = D2D1_ELLIPSE {
        point: Vector2::new(ring_cx, ring_cy),
        radiusX: ring_r,
        radiusY: ring_r,
    };
    if let Ok(tb) = canvas.solid_brush(if minimal {
        rgba_f(10, 14, 23, 0.52)
    } else {
        rgba_f(255, 255, 255, 0.10)
    }) {
        unsafe {
            canvas.dc_rt.DrawEllipse(&track_ell, &tb, 5.0, None);
        }
    }

    let progress = timer.progress_ratio().clamp(0.0, 1.0);
    let arc_col = if timer.is_finished() {
        COL_GOOD_GREEN
    } else if timer.is_pomodoro_break() {
        COL_WARN_AMBER
    } else {
        palette.secondary
    };
    if progress > 0.002 {
        canvas.draw_arc(
            ring_cx,
            ring_cy,
            ring_r,
            -FRAC_PI_2,
            -FRAC_PI_2 + progress * TAU,
            5.0,
            arc_col,
        );
    }

    let secs = timer.display_secs();
    let time_str = format_timer_secs(secs);
    canvas.draw_text_str(
        if secs >= 3600 {
            &canvas.fmt_title_15
        } else {
            &canvas.fmt_hero_26
        },
        &time_str,
        ring_cx - ring_r + 6.0,
        ring_cy - 18.0,
        (ring_r - 6.0) * 2.0,
        36.0,
        TextAlign::Center,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    // 2. Right Panel: Mode Header + Status + Interactive Controls
    let rx = 126.0;
    let rw = w_dip - rx - pad;

    let mode_label = match timer.mode() {
        TimerMode::Countdown => "COUNTDOWN",
        TimerMode::Pomodoro => {
            if timer.is_pomodoro_break() {
                "POMODORO · BREAK"
            } else {
                "POMODORO · WORK"
            }
        }
        TimerMode::Stopwatch => "STOPWATCH",
    };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        mode_label,
        rx,
        24.0,
        rw,
        14.0,
        TextAlign::Leading,
        true,
        arc_col,
        minimal,
    );

    let sub_status = if timer.is_finished() {
        "Completed!"
    } else if timer.is_running() {
        "Running"
    } else {
        "Paused"
    };
    canvas.draw_text_str(
        &canvas.fmt_body_12,
        sub_status,
        rx,
        42.0,
        rw,
        18.0,
        TextAlign::Leading,
        false,
        if timer.is_finished() {
            COL_GOOD_GREEN
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    // 3. Interactive Buttons: Play/Pause, Reset, +5m
    let btn_y = 74.0;
    let btn_h = 26.0;
    let play_rect = D2D_RECT_F {
        left: rx,
        top: btn_y,
        right: rx + rw,
        bottom: btn_y + btn_h,
    };
    let play_idx = zones.len();
    let play_hov = hovered_zone == Some(play_idx);
    canvas.draw_pill_button(
        play_rect,
        if timer.is_running() { "PAUSE" } else { "START" },
        play_hov,
        true,
        palette,
        minimal,
    );
    let (px, py, pw, ph) = dip_rect_to_phys(play_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: px,
        y: py,
        w: pw,
        h: ph,
        action: WidgetActionKind::Timer(DesktopTimerAction::Toggle),
    });

    let row2_y = btn_y + btn_h + 8.0;
    let half_btn_w = (rw - 6.0) * 0.5;
    let reset_rect = D2D_RECT_F {
        left: rx,
        top: row2_y,
        right: rx + half_btn_w,
        bottom: row2_y + 24.0,
    };
    let reset_idx = zones.len();
    canvas.draw_pill_button(
        reset_rect,
        "RESET",
        hovered_zone == Some(reset_idx),
        false,
        palette,
        minimal,
    );
    let (rx0, ry0, rw0, rh0) = dip_rect_to_phys(reset_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: rx0,
        y: ry0,
        w: rw0,
        h: rh0,
        action: WidgetActionKind::Timer(DesktopTimerAction::Reset),
    });

    let add5_rect = D2D_RECT_F {
        left: rx + half_btn_w + 6.0,
        top: row2_y,
        right: rx + rw,
        bottom: row2_y + 24.0,
    };
    let add5_idx = zones.len();
    canvas.draw_pill_button(
        add5_rect,
        "+5M",
        hovered_zone == Some(add5_idx),
        false,
        palette,
        minimal,
    );
    let (ax, ay, aw, ah) = dip_rect_to_phys(add5_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: ax,
        y: ay,
        w: aw,
        h: ah,
        action: WidgetActionKind::TimerAddMinutes(5),
    });

    zones
}

#[allow(clippy::too_many_arguments)]
fn render_focus_banner(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    timer: &TimerRuntimeState,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(2);
    let pad = 16.0;

    let accent_col = if timer.is_finished() {
        COL_GOOD_GREEN
    } else if timer.is_pomodoro_break() {
        COL_WARN_AMBER
    } else {
        palette.secondary
    };

    // 1. Large tabular MM:SS on left
    let secs = timer.display_secs();
    let time_str = format_timer_secs(secs);
    canvas.draw_text_str(
        if secs >= 3600 {
            &canvas.fmt_title_15
        } else {
            &canvas.fmt_hero_26
        },
        &time_str,
        pad,
        14.0,
        96.0,
        36.0,
        TextAlign::Leading,
        false,
        COL_TEXT_PRIMARY,
        minimal,
    );

    // 2. Center column: Mode label + Pomodoro phase indicator dots
    let mid_x = pad + 98.0;
    let mid_w = 104.0;
    let mode_lbl = match timer.mode() {
        TimerMode::Countdown => "FOCUS TIMER",
        TimerMode::Pomodoro => {
            if timer.is_pomodoro_break() {
                "BREAK PHASE"
            } else {
                "FOCUS PHASE"
            }
        }
        TimerMode::Stopwatch => "STOPWATCH",
    };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        mode_lbl,
        mid_x,
        16.0,
        mid_w,
        14.0,
        TextAlign::Leading,
        true,
        accent_col,
        minimal,
    );

    // 4 sleek phase indicator dots
    let active_dots: usize = if timer.is_finished() {
        4
    } else if timer.is_pomodoro_break() {
        3
    } else if timer.is_running() {
        2
    } else {
        1
    };
    let dot_y = 38.0;
    for i in 0..4 {
        let filled = i < active_dots;
        let dx = mid_x + 4.0 + (i as f32) * 12.0;
        let dot = D2D1_ELLIPSE {
            point: Vector2::new(dx, dot_y),
            radiusX: if filled { 3.2 } else { 2.6 },
            radiusY: if filled { 3.2 } else { 2.6 },
        };
        let col = if filled {
            accent_col
        } else {
            with_alpha(palette.secondary, 0.22)
        };
        if let Ok(b) = canvas.solid_brush(col) {
            unsafe {
                canvas.dc_rt.FillEllipse(&dot, &b);
            }
        }
    }

    // 3. Right-aligned circular Play/Pause & Reset buttons
    let btn_cy = 34.0;
    let reset_r = 12.0;
    let play_r = 14.5;
    let reset_cx = w_dip - pad - reset_r;
    let play_cx = reset_cx - reset_r - play_r - 8.0;

    let play_idx = zones.len();
    let play_hov = hovered_zone == Some(play_idx);
    canvas.draw_circle_button(play_cx, btn_cy, play_r, play_hov, true, palette, minimal);
    if timer.is_running() {
        canvas.draw_pause(play_cx, btn_cy, 5.0, COL_TEXT_PRIMARY);
    } else {
        canvas.draw_play(play_cx + 0.6, btn_cy, 5.2, COL_TEXT_PRIMARY);
    }
    let play_rect = D2D_RECT_F {
        left: play_cx - play_r,
        top: btn_cy - play_r,
        right: play_cx + play_r,
        bottom: btn_cy + play_r,
    };
    let (px, py, pw, ph) = dip_rect_to_phys(play_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: px,
        y: py,
        w: pw,
        h: ph,
        action: WidgetActionKind::Timer(DesktopTimerAction::Toggle),
    });

    let reset_idx = zones.len();
    let reset_hov = hovered_zone == Some(reset_idx);
    canvas.draw_circle_button(reset_cx, btn_cy, reset_r, reset_hov, false, palette, minimal);
    canvas.draw_refresh(
        reset_cx,
        btn_cy,
        4.6,
        if reset_hov {
            palette.secondary
        } else {
            COL_TEXT_PRIMARY
        },
    );
    let reset_rect = D2D_RECT_F {
        left: reset_cx - reset_r,
        top: btn_cy - reset_r,
        right: reset_cx + reset_r,
        bottom: btn_cy + reset_r,
    };
    let (rx0, ry0, rw0, rh0) = dip_rect_to_phys(reset_rect, dpi, inst.scale);
    zones.push(WidgetHitZone {
        x: rx0,
        y: ry0,
        w: rw0,
        h: rh0,
        action: WidgetActionKind::Timer(DesktopTimerAction::Reset),
    });

    // 4. Sleek linear accent progress bar along the bottom
    let progress = timer.progress_ratio().clamp(0.0, 1.0);
    canvas.draw_progress_bar(
        D2D_RECT_F {
            left: pad,
            top: h_dip - 16.0,
            right: w_dip - pad,
            bottom: h_dip - 11.5,
        },
        progress,
        palette.primary,
        accent_col,
        minimal,
    );

    zones
}

/// `EditorialClock` (`268×122dp`):
/// Giant translucent `56dp` `MM:SS` countdown numerals behind a luminous italic mode label
/// (`Focus Session` / `Pomodoro` / `Stopwatch`), thin bottom progress hairline, and clean
/// centered `Play/Pause`, `Reset`, `+5m` controls.
#[allow(clippy::too_many_arguments)]
fn render_editorial_clock(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    timer: &TimerRuntimeState,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 16.0;
    let inner_w = w_dip - pad * 2.0;

    let accent_col = if timer.is_finished() {
        COL_GOOD_GREEN
    } else if timer.is_pomodoro_break() {
        COL_WARN_AMBER
    } else {
        palette.secondary
    };

    // 1. Giant translucent `56dp` countdown numerals in background
    let secs = timer.display_secs();
    let time_str = format_timer_secs(secs);
    let num_fmt = if secs >= 3600 {
        &canvas.fmt_hero_36
    } else {
        &canvas.fmt_poster_56
    };
    if minimal {
        canvas.draw_text_str(
            num_fmt,
            &time_str,
            pad + 1.0,
            7.5,
            inner_w,
            66.0,
            TextAlign::Center,
            false,
            rgba_f(6, 10, 20, 0.44),
            false,
        );
    }
    canvas.draw_text_str(
        num_fmt,
        &time_str,
        pad,
        5.0,
        inner_w,
        66.0,
        TextAlign::Center,
        false,
        rgba_f(238, 244, 255, 0.42),
        false,
    );

    // 2. Luminous italic/script mode label overlapping right across the center of the numerals
    let mode_script = if timer.is_finished() {
        "Completed!"
    } else {
        match timer.mode() {
            TimerMode::Countdown => "Focus Session",
            TimerMode::Pomodoro => {
                if timer.is_pomodoro_break() {
                    "Break Time"
                } else {
                    "Pomodoro"
                }
            }
            TimerMode::Stopwatch => "Stopwatch",
        }
    };
    canvas.draw_glow_text_str(
        &canvas.fmt_script_26,
        mode_script,
        pad,
        22.0,
        inner_w,
        38.0,
        TextAlign::Center,
        true,
        rgba_f(255, 255, 255, 1.0),
        accent_col,
        true,
    );

    // 3. Thin bottom progress hairline
    let progress = timer.progress_ratio().clamp(0.0, 1.0);
    canvas.draw_progress_bar(
        D2D_RECT_F {
            left: pad,
            top: 75.0,
            right: w_dip - pad,
            bottom: 77.5,
        },
        progress,
        palette.primary,
        accent_col,
        minimal,
    );

    // 4. Clean centered minimal controls: Play/Pause, Reset, +5m
    let btn_y = h_dip - 34.0;
    let btn_h = 22.0;
    let play_w = 72.0;
    let aux_w = 56.0;
    let gap = 8.0;
    let total_w = play_w + aux_w * 2.0 + gap * 2.0;
    let start_x = (w_dip - total_w) * 0.5;

    let play_rect = D2D_RECT_F {
        left: start_x,
        top: btn_y,
        right: start_x + play_w,
        bottom: btn_y + btn_h,
    };
    let reset_rect = D2D_RECT_F {
        left: play_rect.right + gap,
        top: btn_y,
        right: play_rect.right + gap + aux_w,
        bottom: btn_y + btn_h,
    };
    let add5_rect = D2D_RECT_F {
        left: reset_rect.right + gap,
        top: btn_y,
        right: reset_rect.right + gap + aux_w,
        bottom: btn_y + btn_h,
    };

    let controls = [
        (
            play_rect,
            if timer.is_running() { "PAUSE" } else { "START" },
            true,
            WidgetActionKind::Timer(DesktopTimerAction::Toggle),
        ),
        (
            reset_rect,
            "RESET",
            false,
            WidgetActionKind::Timer(DesktopTimerAction::Reset),
        ),
        (
            add5_rect,
            "+5M",
            false,
            WidgetActionKind::TimerAddMinutes(5),
        ),
    ];

    let show_bright = card_hovered || hovered_zone.is_some() || !minimal;
    for (rect, label, is_accent, action) in controls {
        let idx = zones.len();
        let hov = hovered_zone == Some(idx);
        if show_bright || hov || is_accent {
            canvas.draw_pill_button(rect, label, hov, is_accent, palette, minimal);
        } else {
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                label,
                rect.left,
                rect.top,
                rect.right - rect.left,
                btn_h,
                TextAlign::Center,
                false,
                rgba_f(226, 236, 252, 0.80),
                true,
            );
        }
        let (x, y, w, h) = dip_rect_to_phys(rect, dpi, inst.scale);
        zones.push(WidgetHitZone { x, y, w, h, action });
    }

    zones
}
