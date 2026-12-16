//! Audio Visualizer Widget — 6 Direct2D Modes:
//! - `SpectrumBars` (`348×100dp`)
//! - `MirroredWave` (`348×100dp`)
//! - `NeonArc` (`348×100dp`)
//! - `LiquidOrbit` (`212×212dp`) — 360° symmetrical radial orb + glowing orbital ring
//! - `RibbonEqualizer` (`348×104dp`) — smooth dual-layered flowing aurora frequency ribbon
//! - `HorizonSkyline` (`348×104dp`) — editorial mountain/skyline silhouette + luminous horizon & mirror reflection

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use rwe_core::{
    AudioVisualizerMode, AudioVisualizerWidgetConfig, DesktopWidgetInstanceConfig,
    DesktopWidgetStyle,
};
use rwe_win_desktop::AudioSpectrumSnapshot;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT};
use windows_numerics::Vector2;

use super::canvas::{
    COL_GOOD_GREEN, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE, DesktopD2dCanvas, TextAlign, rgba_f,
};
use super::theme::{WidgetPalette, draw_styled_card_chrome, with_alpha};
use super::WidgetHitZone;

pub const fn base_size_dip(cfg: &AudioVisualizerWidgetConfig) -> (f32, f32) {
    match cfg.mode {
        AudioVisualizerMode::LiquidOrbit => (212.0, 212.0),
        AudioVisualizerMode::RibbonEqualizer | AudioVisualizerMode::HorizonSkyline => (348.0, 104.0),
        AudioVisualizerMode::SpectrumBars
        | AudioVisualizerMode::MirroredWave
        | AudioVisualizerMode::NeonArc => (348.0, 100.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &AudioVisualizerWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    audio: &AudioSpectrumSnapshot,
    peak_caps: &[f32; 32],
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

    let pad = 14.0;
    let inner_w = w_dip - pad * 2.0;

    // Header row: status dot + mode label + silent/active indicator
    let dot_col = if audio.active && !audio.is_silent {
        COL_GOOD_GREEN
    } else {
        COL_TEXT_SUBTLE
    };
    let dot = D2D1_ELLIPSE {
        point: Vector2::new(pad + 4.0, 17.0),
        radiusX: 3.0,
        radiusY: 3.0,
    };
    if let Ok(db) = canvas.solid_brush(dot_col) {
        unsafe {
            canvas.dc_rt.FillEllipse(&dot, &db);
        }
    }
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        cfg.mode.display_label(),
        pad + 12.0,
        10.0,
        (inner_w - 72.0).max(60.0),
        14.0,
        TextAlign::Leading,
        true,
        palette.secondary,
        minimal,
    );
    let status_txt = if audio.active && !audio.is_silent {
        "LIVE"
    } else if cfg.mode == AudioVisualizerMode::LiquidOrbit {
        "IDLE"
    } else {
        "SILENT · 0 FPS"
    };
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        status_txt,
        pad + inner_w - 100.0,
        10.0,
        100.0,
        14.0,
        TextAlign::Trailing,
        false,
        COL_TEXT_SUBTLE,
        minimal,
    );

    let viz_rect = D2D_RECT_F {
        left: pad,
        top: 28.0,
        right: pad + inner_w,
        bottom: h_dip - 12.0,
    };

    if audio.is_silent || !audio.active {
        draw_silent_baseline(canvas, viz_rect, cfg.mode, palette, minimal);
        return Vec::new();
    }

    let count = usize::from(cfg.bar_count.clamp(16, 32));
    match cfg.mode {
        AudioVisualizerMode::SpectrumBars => {
            draw_spectrum_bars(canvas, viz_rect, &audio.bands_32, peak_caps, count, palette);
        }
        AudioVisualizerMode::MirroredWave => {
            draw_mirrored_wave(canvas, viz_rect, &audio.bands_32, count, palette);
        }
        AudioVisualizerMode::NeonArc => {
            draw_neon_arc(canvas, viz_rect, &audio.bands_32, count, palette, minimal);
        }
        AudioVisualizerMode::LiquidOrbit => {
            draw_liquid_orbit(
                canvas,
                viz_rect,
                &audio.bands_32,
                peak_caps,
                count,
                audio_energy,
                palette,
                minimal,
            );
        }
        AudioVisualizerMode::RibbonEqualizer => {
            draw_ribbon_equalizer(canvas, viz_rect, &audio.bands_32, count, palette);
        }
        AudioVisualizerMode::HorizonSkyline => {
            draw_horizon_skyline(canvas, viz_rect, &audio.bands_32, count, palette);
        }
    }

    Vec::new()
}

fn draw_silent_baseline(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    mode: AudioVisualizerMode,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let mid_y = (rect.top + rect.bottom) * 0.5;
    let cx = (rect.left + rect.right) * 0.5;
    match mode {
        AudioVisualizerMode::NeonArc => {
            let base_y = rect.bottom - 4.0;
            canvas.draw_arc(
                cx,
                base_y,
                28.0,
                -PI,
                0.0,
                2.0,
                with_alpha(palette.secondary, 0.26),
            );
            canvas.draw_aura_diamond(cx, base_y - 10.0, 7.5, palette, minimal);
        }
        AudioVisualizerMode::LiquidOrbit => {
            let cy = (rect.top + rect.bottom) * 0.5;
            let ring = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: 38.0,
                radiusY: 38.0,
            };
            if let Ok(rb) = canvas.solid_brush(with_alpha(palette.secondary, 0.28)) {
                unsafe {
                    canvas.dc_rt.DrawEllipse(&ring, &rb, 1.8, None);
                }
            }
            canvas.draw_aura_diamond(cx, cy, 12.0, palette, minimal);
        }
        AudioVisualizerMode::HorizonSkyline => {
            let horizon_y = 68.0f32.clamp(rect.top + 16.0, rect.bottom - 10.0);
            draw_horizon_baseline(canvas, rect.left, rect.right, horizon_y, palette, 0.55);
            // Gentle calm mountain silhouette preview in silent state
            let idle_pts = [
                Vector2::new(rect.left + 28.0, horizon_y),
                Vector2::new(cx - 56.0, horizon_y - 8.0),
                Vector2::new(cx - 18.0, horizon_y - 16.0),
                Vector2::new(cx + 12.0, horizon_y - 10.0),
                Vector2::new(cx + 46.0, horizon_y - 14.0),
                Vector2::new(rect.right - 28.0, horizon_y),
            ];
            if let Ok(poly) = canvas.polygon_geometry(&idle_pts)
                && let Ok(fill) = canvas.vertical_gradient(
                    horizon_y - 16.0,
                    horizon_y,
                    with_alpha(palette.secondary, 0.22),
                    with_alpha(palette.primary, 0.02),
                )
            {
                unsafe {
                    canvas.dc_rt.FillGeometry(&poly, &fill, None);
                }
            }
        }
        AudioVisualizerMode::SpectrumBars
        | AudioVisualizerMode::MirroredWave
        | AudioVisualizerMode::RibbonEqualizer => {
            if let Ok(b) = canvas.solid_brush(with_alpha(palette.secondary, 0.26)) {
                let y = if mode == AudioVisualizerMode::MirroredWave {
                    mid_y
                } else {
                    rect.bottom - 2.0
                };
                unsafe {
                    canvas.dc_rt.DrawLine(
                        Vector2::new(rect.left, y),
                        Vector2::new(rect.right, y),
                        &b,
                        2.0,
                        Some(&canvas.round_stroke),
                    );
                }
            }
        }
    }
}

fn sample_band(bands: &[f32; 32], idx: usize, count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let mapped = (idx * 32) / count.max(1);
    bands[mapped.min(31)].clamp(0.0, 1.0)
}

fn draw_spectrum_bars(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    peaks: &[f32; 32],
    count: usize,
    palette: &WidgetPalette,
) {
    let w = (rect.right - rect.left).max(1.0);
    let h = (rect.bottom - rect.top).max(1.0);
    let gap = 3.0f32;
    let bar_w = ((w - gap * ((count - 1) as f32)) / (count as f32)).max(2.0);
    let Ok(bar_grad) =
        canvas.vertical_gradient(rect.top, rect.bottom, palette.secondary, palette.primary)
    else {
        return;
    };
    let Ok(cap_brush) = canvas.solid_brush(rgba_f(240, 250, 255, 0.94)) else {
        return;
    };

    for i in 0..count {
        let val = sample_band(bands, i, count);
        let peak = sample_band(peaks, i, count).max(val);
        let x0 = rect.left + (i as f32) * (bar_w + gap);
        let x1 = x0 + bar_w;
        let bh = (val * h).max(2.5);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x0,
                top: rect.bottom - bh,
                right: x1,
                bottom: rect.bottom,
            },
            radiusX: (bar_w * 0.35).min(3.0),
            radiusY: (bar_w * 0.35).min(3.0),
        };
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&rr, &bar_grad);
        }

        let cap_y = (rect.bottom - peak * h - 3.0).clamp(rect.top, rect.bottom - 2.0);
        let cap_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x0,
                top: cap_y,
                right: x1,
                bottom: cap_y + 2.0,
            },
            radiusX: 1.0,
            radiusY: 1.0,
        };
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&cap_rr, &cap_brush);
        }
    }
}

fn draw_mirrored_wave(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    count: usize,
    palette: &WidgetPalette,
) {
    let w = (rect.right - rect.left).max(1.0);
    let half_h = (rect.bottom - rect.top).max(2.0) * 0.5;
    let mid_y = rect.top + half_h;
    let step_x = w / ((count.saturating_sub(1)).max(1) as f32);

    let mut top_pts = Vec::with_capacity(count);
    let mut bot_pts = Vec::with_capacity(count);
    for i in 0..count {
        let amp = sample_band(bands, i, count).max(0.04) * (half_h - 2.0);
        let x = rect.left + (i as f32) * step_x;
        top_pts.push(Vector2::new(x, mid_y - amp));
        bot_pts.push(Vector2::new(x, mid_y + amp));
    }

    unsafe {
        if let Ok(geom) = canvas.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = geom.Open()
        {
            sink.BeginFigure(top_pts[0], D2D1_FIGURE_BEGIN_FILLED);
            for &p in &top_pts[1..] {
                sink.AddLine(p);
            }
            for &p in bot_pts.iter().rev() {
                sink.AddLine(p);
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok()
                && let Ok(grad) = canvas.horizontal_gradient(
                    rect.left,
                    rect.right,
                    with_alpha(palette.primary, 0.55),
                    with_alpha(palette.secondary, 0.55),
                )
            {
                canvas.dc_rt.FillGeometry(&geom, &grad, None);
            }
        }

        if let Ok(stroke_brush) = canvas.solid_brush(palette.secondary) {
            for curve in [&top_pts, &bot_pts] {
                if let Ok(lg) = canvas.d2d_factory.CreatePathGeometry()
                    && let Ok(sink) = lg.Open()
                {
                    sink.BeginFigure(curve[0], D2D1_FIGURE_BEGIN_HOLLOW);
                    for &p in &curve[1..] {
                        sink.AddLine(p);
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        canvas.dc_rt.DrawGeometry(
                            &lg,
                            &stroke_brush,
                            1.8,
                            Some(&canvas.round_stroke),
                        );
                    }
                }
            }
        }

        if let Ok(cl) = canvas.solid_brush(rgba_f(241, 245, 255, 0.25)) {
            canvas.dc_rt.DrawLine(
                Vector2::new(rect.left, mid_y),
                Vector2::new(rect.right, mid_y),
                &cl,
                1.0,
                None,
            );
        }
    }
}

fn draw_neon_arc(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    count: usize,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let cx = (rect.left + rect.right) * 0.5;
    let base_y = rect.bottom - 3.0;
    let inner_r = 22.0f32;
    let max_ray = (rect.bottom - rect.top - inner_r - 4.0).clamp(16.0, 38.0);

    canvas.draw_arc(
        cx,
        base_y,
        inner_r,
        -PI,
        0.0,
        1.8,
        with_alpha(palette.secondary, 0.45),
    );

    let Ok(ray_brush) =
        canvas.vertical_gradient(rect.top, base_y, COL_TEXT_PRIMARY, palette.primary)
    else {
        return;
    };

    for i in 0..count {
        let t = (i as f32) / ((count.saturating_sub(1)).max(1) as f32);
        let angle = -PI + t * PI;
        let val = sample_band(bands, i, count).max(0.08);
        let r0 = inner_r + 2.5;
        let r1 = r0 + val * max_ray;
        let p0 = Vector2::new(cx + r0 * angle.cos(), base_y + r0 * angle.sin());
        let p1 = Vector2::new(cx + r1 * angle.cos(), base_y + r1 * angle.sin());
        unsafe {
            canvas
                .dc_rt
                .DrawLine(p0, p1, &ray_brush, 2.4, Some(&canvas.round_stroke));
        }
    }

    canvas.draw_aura_diamond(cx, base_y - 10.0, 8.0, palette, minimal);
}

#[allow(clippy::too_many_arguments)]
fn draw_liquid_orbit(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    peaks: &[f32; 32],
    count: usize,
    audio_energy: f32,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let avail_r = ((rect.right - rect.left).min(rect.bottom - rect.top) * 0.5).max(40.0);
    let inner_r = (avail_r * 0.42 + audio_energy * 4.5).clamp(28.0, 46.0);
    let max_bar = (avail_r - inner_r - 8.0).clamp(16.0, 44.0);

    // Ambient radial core glow pulsing with bass
    if let Ok(core_glow) = canvas.radial_gradient(
        Vector2::new(cx, cy),
        inner_r * 1.45,
        inner_r * 1.45,
        with_alpha(palette.primary, 0.22 + audio_energy * 0.22),
        with_alpha(palette.primary, 0.0),
    ) {
        let ell = D2D1_ELLIPSE {
            point: Vector2::new(cx, cy),
            radiusX: inner_r * 1.45,
            radiusY: inner_r * 1.45,
        };
        unsafe {
            canvas.dc_rt.FillEllipse(&ell, &core_glow);
        }
    }

    // Glowing inner orbital ring
    let orb = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: inner_r,
        radiusY: inner_r,
    };
    if let Ok(ring_glow) = canvas.solid_brush(with_alpha(palette.glow, 0.28 + audio_energy * 0.25))
    {
        unsafe {
            canvas.dc_rt.DrawEllipse(&orb, &ring_glow, 4.0, None);
        }
    }
    if let Ok(ring_core) = canvas.solid_brush(with_alpha(palette.secondary, 0.85)) {
        unsafe {
            canvas.dc_rt.DrawEllipse(&orb, &ring_core, 1.5, None);
        }
    }

    // 360° symmetrical radial spectrum bars + smooth peak dots
    let ray_count = (count * 2).clamp(32, 64);
    let half = ray_count / 2;
    let Ok(bar_grad) = canvas.radial_gradient(
        Vector2::new(cx, cy),
        inner_r + max_bar,
        inner_r + max_bar,
        palette.primary,
        palette.secondary,
    ) else {
        return;
    };
    let peak_brush = canvas.solid_brush(rgba_f(244, 250, 255, 0.92)).ok();

    for i in 0..ray_count {
        // Mirror around vertical axis for organic symmetry
        let sym_idx = if i < half { i } else { ray_count - 1 - i };
        let val = sample_band(bands, sym_idx, half).max(0.06);
        let peak = sample_band(peaks, sym_idx, half).max(val);

        let angle = -FRAC_PI_2 + (i as f32) * (TAU / (ray_count as f32));
        let cos_a = angle.cos();
        let sin_a = angle.sin();

        let r0 = inner_r + 3.0;
        let r1 = r0 + val * max_bar;
        let p0 = Vector2::new(cx + r0 * cos_a, cy + r0 * sin_a);
        let p1 = Vector2::new(cx + r1 * cos_a, cy + r1 * sin_a);
        unsafe {
            canvas
                .dc_rt
                .DrawLine(p0, p1, &bar_grad, 2.2, Some(&canvas.round_stroke));
        }

        if let Some(pb) = peak_brush.as_ref() {
            let rp = (r0 + peak * max_bar + 3.0).min(avail_r - 1.5);
            let dot = D2D1_ELLIPSE {
                point: Vector2::new(cx + rp * cos_a, cy + rp * sin_a),
                radiusX: 1.3,
                radiusY: 1.3,
            };
            unsafe {
                canvas.dc_rt.FillEllipse(&dot, pb);
            }
        }
    }

    // Sora Aura crystal diamond centered inside the orbital ring
    canvas.draw_aura_diamond(cx, cy, 11.0 + audio_energy * 2.0, palette, minimal);
}

fn draw_ribbon_equalizer(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    count: usize,
    palette: &WidgetPalette,
) {
    let w = (rect.right - rect.left).max(1.0);
    let h = (rect.bottom - rect.top).max(1.0);
    let n = count.clamp(16, 32);
    let step_x = w / ((n.saturating_sub(1)).max(1) as f32);

    // Back aurora layer (softly smoothed & shifted)
    let mut back_pts = Vec::with_capacity(n);
    let mut front_pts = Vec::with_capacity(n);
    for i in 0..n {
        let v = sample_band(bands, i, n);
        let prev = sample_band(bands, i.saturating_sub(1), n);
        let next = sample_band(bands, (i + 1).min(n - 1), n);
        let smooth_front = (v * 0.60 + (prev + next) * 0.20).clamp(0.03, 1.0);
        let smooth_back = (prev * 0.45 + v * 0.35 + next * 0.20).clamp(0.03, 1.0) * 0.78;
        let x = rect.left + (i as f32) * step_x;
        front_pts.push(Vector2::new(x, rect.bottom - smooth_front * (h - 4.0) - 2.0));
        back_pts.push(Vector2::new(x, rect.bottom - smooth_back * (h - 6.0) - 2.0));
    }

    // Draw back ribbon (translucent primary aura)
    draw_smooth_ribbon_layer(
        canvas,
        rect,
        &back_pts,
        with_alpha(palette.primary, 0.36),
        with_alpha(palette.primary, 0.02),
        with_alpha(palette.primary, 0.65),
        1.2,
    );

    // Draw front ribbon (bright secondary aurora + crisp luminous crest)
    draw_smooth_ribbon_layer(
        canvas,
        rect,
        &front_pts,
        with_alpha(palette.secondary, 0.42),
        with_alpha(palette.primary, 0.04),
        palette.secondary,
        2.0,
    );
}

fn draw_smooth_ribbon_layer(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    pts: &[Vector2],
    fill_top: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    fill_bot: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    stroke_col: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F,
    stroke_w: f32,
) {
    if pts.len() < 2 {
        return;
    }
    unsafe {
        // 1. Filled smooth bezier wave under crest
        if let Ok(area) = canvas.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = area.Open()
        {
            sink.BeginFigure(Vector2::new(rect.left, rect.bottom), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pts[0]);
            add_smooth_cubic_segments(&sink, pts);
            sink.AddLine(Vector2::new(rect.right, rect.bottom));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok()
                && let Ok(grad) = canvas.vertical_gradient(rect.top, rect.bottom, fill_top, fill_bot)
            {
                canvas.dc_rt.FillGeometry(&area, &grad, None);
            }
        }

        // 2. Crisp glowing top crest stroke
        if let Ok(crest) = canvas.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = crest.Open()
        {
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            add_smooth_cubic_segments(&sink, pts);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok()
                && let Ok(sb) = canvas.solid_brush(stroke_col)
            {
                canvas
                    .dc_rt
                    .DrawGeometry(&crest, &sb, stroke_w, Some(&canvas.round_stroke));
            }
        }
    }
}

unsafe fn add_smooth_cubic_segments(
    sink: &windows::Win32::Graphics::Direct2D::ID2D1GeometrySink,
    pts: &[Vector2],
) {
    for pair in pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let mid_x = (p0.x + p1.x) * 0.5;
        let seg = D2D1_BEZIER_SEGMENT {
            point1: Vector2::new(mid_x, p0.y),
            point2: Vector2::new(mid_x, p1.y),
            point3: p1,
        };
        unsafe {
            sink.AddBezier(&seg);
        }
    }
}

fn draw_horizon_baseline(
    canvas: &DesktopD2dCanvas,
    x0: f32,
    x1: f32,
    y: f32,
    palette: &WidgetPalette,
    alpha: f32,
) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: with_alpha(palette.primary, 0.0),
        },
        D2D1_GRADIENT_STOP {
            position: 0.14,
            color: with_alpha(palette.secondary, alpha),
        },
        D2D1_GRADIENT_STOP {
            position: 0.86,
            color: with_alpha(palette.secondary, alpha),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: with_alpha(palette.primary, 0.0),
        },
    ];
    if let Ok(grad) =
        canvas.linear_gradient_stops(Vector2::new(x0, y), Vector2::new(x1, y), &stops)
    {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(x0, y),
                Vector2::new(x1, y),
                &grad,
                1.4,
                Some(&canvas.round_stroke),
            );
        }
    }
}

/// Editorial `HorizonSkyline` (`348×104dp`):
/// Sharp mountain/skyline silhouette polygon rising off a crisp luminous horizontal baseline
/// (`y = 68dp`), filled with translucent vertical gradient (`secondary -> primary -> transparent`),
/// bright `1.5dp` crest stroke, and soft faded 30% mirror reflection below the horizon line.
fn draw_horizon_skyline(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    bands: &[f32; 32],
    count: usize,
    palette: &WidgetPalette,
) {
    let n = count.clamp(16, 32);
    let w = (rect.right - rect.left).max(1.0);
    let horizon_y = 68.0f32.clamp(rect.top + 18.0, rect.bottom - 12.0);
    let up_h = (horizon_y - rect.top).max(12.0);
    let down_h = (rect.bottom - horizon_y).max(10.0);
    let step_x = w / ((n + 1) as f32);

    let mut upper_pts = Vec::with_capacity(n + 2);
    let mut lower_pts = Vec::with_capacity(n + 2);
    upper_pts.push(Vector2::new(rect.left, horizon_y));
    lower_pts.push(Vector2::new(rect.left, horizon_y));

    for i in 0..n {
        let t = (i as f32 + 1.0) / ((n + 1) as f32);
        // Gentle cosine envelope near left/right borders so skyline rises naturally from horizon
        let edge_taper = (t * PI).sin().powf(0.45);
        let raw = sample_band(bands, i, n);
        let amp = (raw * edge_taper).clamp(0.04, 1.0);
        let x = rect.left + (i as f32 + 1.0) * step_x;
        upper_pts.push(Vector2::new(x, horizon_y - amp * (up_h - 2.0)));
        lower_pts.push(Vector2::new(x, horizon_y + amp * (down_h - 2.0) * 0.85));
    }

    upper_pts.push(Vector2::new(rect.right, horizon_y));
    lower_pts.push(Vector2::new(rect.right, horizon_y));

    unsafe {
        // 1. Upper mountain/skyline translucent polygon fill (secondary -> primary -> transparent)
        if let Ok(up_geom) = canvas.polygon_geometry(&upper_pts) {
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: with_alpha(palette.secondary, 0.64),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.55,
                    color: with_alpha(palette.primary, 0.34),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: with_alpha(palette.primary, 0.04),
                },
            ];
            if let Ok(grad) = canvas.linear_gradient_stops(
                Vector2::new(0.0, rect.top),
                Vector2::new(0.0, horizon_y),
                &stops,
            ) {
                canvas.dc_rt.FillGeometry(&up_geom, &grad, None);
            }
        }

        // 2. Soft faded 30% mirror reflection below the horizon line
        if let Ok(down_geom) = canvas.polygon_geometry(&lower_pts)
            && let Ok(refl_grad) = canvas.vertical_gradient(
                horizon_y,
                rect.bottom,
                with_alpha(palette.secondary, 0.24),
                with_alpha(palette.primary, 0.0),
            )
        {
            canvas.dc_rt.FillGeometry(&down_geom, &refl_grad, None);
        }

        // 3. Soft reflection crest stroke (30% opacity)
        if let Ok(refl_crest) = canvas.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = refl_crest.Open()
        {
            sink.BeginFigure(lower_pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            for &p in &lower_pts[1..] {
                sink.AddLine(p);
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok()
                && let Ok(rb) = canvas.solid_brush(with_alpha(palette.secondary, 0.28))
            {
                canvas
                    .dc_rt
                    .DrawGeometry(&refl_crest, &rb, 0.9, Some(&canvas.round_stroke));
            }
        }

        // 4. Crisp 1.5dp bright skyline crest stroke above horizon
        if let Ok(crest_geom) = canvas.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = crest_geom.Open()
        {
            sink.BeginFigure(upper_pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            for &p in &upper_pts[1..] {
                sink.AddLine(p);
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok()
                && let Ok(cb) = canvas.solid_brush(with_alpha(palette.secondary, 0.96))
            {
                canvas
                    .dc_rt
                    .DrawGeometry(&crest_geom, &cb, 1.5, Some(&canvas.round_stroke));
            }
        }
    }

    // 5. Crisp luminous horizontal horizon baseline
    draw_horizon_baseline(canvas, rect.left, rect.right, horizon_y, palette, 0.88);
}
