//! Centralized Modern Visual Theme, Accent Palettes, 5 Card Styles, and 4 Surface Effects
//! for Sora Aura Rich Desktop Widgets v2 (Native Direct2D).

use rwe_core::{DesktopWidgetStyle, WidgetAccentTheme, WidgetSurfaceEffect};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE,
    D2D1_LAYER_PARAMETERS, D2D1_ROUNDED_RECT, ID2D1Geometry,
};
use windows_core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use super::canvas::{DesktopD2dCanvas, matrix_mul, matrix_translation, rgba_f};

/// Resolved RGBA accent palette for a widget instance.
#[derive(Debug, Clone, Copy)]
pub struct WidgetPalette {
    pub primary: D2D1_COLOR_F,
    pub secondary: D2D1_COLOR_F,
    pub glow: D2D1_COLOR_F,
    pub subtle_tint: D2D1_COLOR_F,
}

/// Returns a copy of `color` with its alpha channel replaced by `alpha` (`0.0..=1.0`).
#[inline]
pub const fn with_alpha(mut color: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    color.a = alpha;
    color
}

/// Resolves one of the 6 curated Sora Aura widget accent palettes.
pub const fn resolve_widget_palette(theme: WidgetAccentTheme) -> WidgetPalette {
    match theme {
        WidgetAccentTheme::AuraIce => WidgetPalette {
            primary: rgba_f(41, 108, 255, 1.0),      // #296CFF Electric Blue
            secondary: rgba_f(140, 231, 255, 1.0),   // #8CE7FF Ice Cyan
            glow: rgba_f(45, 183, 242, 0.90),        // #2DB7F2 Hover Cyan
            subtle_tint: rgba_f(41, 108, 255, 0.16), // Soft Electric tint
        },
        WidgetAccentTheme::CyberViolet => WidgetPalette {
            primary: rgba_f(124, 58, 237, 1.0),      // #7C3AED Royal Violet
            secondary: rgba_f(232, 121, 249, 1.0),   // #E879F9 Orchid Neon
            glow: rgba_f(192, 132, 252, 0.90),       // #C084FC Violet Glow
            subtle_tint: rgba_f(124, 58, 237, 0.16),
        },
        WidgetAccentTheme::EmeraldPulse => WidgetPalette {
            primary: rgba_f(5, 150, 105, 1.0),       // #059669 Emerald
            secondary: rgba_f(52, 211, 153, 1.0),    // #34D399 Mint Glow
            glow: rgba_f(16, 185, 129, 0.90),        // #10B981 Emerald Glow
            subtle_tint: rgba_f(5, 150, 105, 0.16),
        },
        WidgetAccentTheme::SolarAmber => WidgetPalette {
            primary: rgba_f(234, 88, 12, 1.0),       // #EA580C Sunset Coral
            secondary: rgba_f(251, 191, 36, 1.0),    // #FBBF24 Warm Gold
            glow: rgba_f(245, 158, 11, 0.90),        // #F59E0B Amber Glow
            subtle_tint: rgba_f(234, 88, 12, 0.16),
        },
        WidgetAccentTheme::CrimsonRose => WidgetPalette {
            primary: rgba_f(225, 29, 72, 1.0),       // #E11D48 Ruby
            secondary: rgba_f(251, 113, 133, 1.0),   // #FB7185 Rose Glow
            glow: rgba_f(244, 63, 94, 0.90),         // #F43F5E Rose Accent
            subtle_tint: rgba_f(225, 29, 72, 0.16),
        },
        WidgetAccentTheme::MonochromeFrost => WidgetPalette {
            primary: rgba_f(148, 163, 184, 1.0),     // #94A3B8 Titanium Silver
            secondary: rgba_f(248, 250, 252, 1.0),   // #F8FAFC Pure Frost White
            glow: rgba_f(226, 232, 240, 0.90),       // #E2E8F0 Frost Rim
            subtle_tint: rgba_f(148, 163, 184, 0.14),
        },
    }
}

/// Computes normalized bass + low-mid energy (`0.0..=1.0`) from the first 6 WASAPI spectrum bands.
#[inline]
pub fn compute_audio_energy(bands_32: &[f32; 32], active: bool, is_silent: bool) -> f32 {
    if !active || is_silent {
        return 0.0;
    }
    let sum: f32 = bands_32[0..6].iter().copied().sum();
    (sum / 6.0).clamp(0.0, 1.0)
}

/// Draws the modern styled card chrome translated to `(offset_x, offset_y)` of size `(w, h)`,
/// cleanly restoring the render target's previous transform afterward.
#[allow(clippy::too_many_arguments)]
pub fn draw_styled_card_chrome_at(
    canvas: &DesktopD2dCanvas,
    offset_x: f32,
    offset_y: f32,
    w: f32,
    h: f32,
    style: DesktopWidgetStyle,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
    alert_pulse: f32,
) {
    unsafe {
        let mut prev = Matrix3x2::identity();
        canvas.dc_rt.GetTransform(&mut prev);
        let tr = matrix_translation(offset_x, offset_y);
        let combined = matrix_mul(tr, prev);
        canvas.dc_rt.SetTransform(&combined);
        draw_styled_card_chrome(
            canvas,
            w,
            h,
            style,
            palette,
            opacity,
            hovered,
            effect,
            anim_t,
            audio_energy,
            alert_pulse,
        );
        canvas.dc_rt.SetTransform(&prev);
    }
}

/// Draws the modern styled card chrome (5 styles) and optional subtle surface effect overlay
/// (4 effects) in Direct2D.
#[allow(clippy::too_many_arguments)]
pub fn draw_styled_card_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    style: DesktopWidgetStyle,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
    alert_pulse: f32,
) {
    let audio_e = audio_energy.clamp(0.0, 1.0);
    let pulse = alert_pulse.clamp(0.0, 1.0);

    match style {
        DesktopWidgetStyle::MinimalFloating => {
            draw_minimal_floating_chrome(canvas, w, h, palette, effect, anim_t, audio_e, pulse);
        }
        DesktopWidgetStyle::ObsidianGlass => {
            let radius = 14.0f32.min(h * 0.45);
            draw_obsidian_glass_chrome(canvas, w, h, radius, palette, opacity, hovered, pulse);
            draw_rounded_surface_effect(
                canvas, w, h, radius, 0.5, palette, effect, anim_t, audio_e,
            );
        }
        DesktopWidgetStyle::LiquidAurora => {
            let radius = 16.0f32.min(h * 0.45);
            draw_liquid_aurora_chrome(canvas, w, h, radius, palette, opacity, hovered, pulse);
            draw_rounded_surface_effect(
                canvas, w, h, radius, 0.6, palette, effect, anim_t, audio_e,
            );
        }
        DesktopWidgetStyle::CyberHud => {
            draw_cyber_hud_chrome(
                canvas, w, h, palette, opacity, hovered, effect, anim_t, audio_e, pulse,
            );
        }
        DesktopWidgetStyle::NeonOutline => {
            let radius = 14.0f32.min(h * 0.42);
            draw_neon_outline_chrome(
                canvas, w, h, radius, palette, opacity, hovered, effect, anim_t, audio_e, pulse,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_minimal_floating_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    palette: &WidgetPalette,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
    alert_pulse: f32,
) {
    if alert_pulse > 0.01 {
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 1.0,
                top: 1.0,
                right: w - 1.0,
                bottom: h - 1.0,
            },
            radiusX: 14.0f32.min(h * 0.45),
            radiusY: 14.0f32.min(h * 0.45),
        };
        if let Ok(b) = canvas.solid_brush(with_alpha(palette.secondary, alert_pulse * 0.85)) {
            unsafe {
                canvas.dc_rt.DrawRoundedRectangle(&rr, &b, 2.0, None);
            }
        }
    }

    // Whisper-thin luminous underline accent so effects feel alive without adding a box.
    let underline_alpha = match effect {
        WidgetSurfaceEffect::None => {
            if alert_pulse > 0.05 {
                alert_pulse * 0.65
            } else {
                0.0
            }
        }
        WidgetSurfaceEffect::AudioReactiveGlow => {
            if audio_energy > 0.1 {
                (audio_energy * 0.72).clamp(0.0, 0.78)
            } else {
                0.0
            }
        }
        WidgetSurfaceEffect::BreathingGlow => {
            let wave = 0.5 + 0.5 * (anim_t * 1.6).sin();
            0.16 + wave * 0.36
        }
        WidgetSurfaceEffect::BorderShimmer => 0.52,
    };

    if underline_alpha > 0.01 {
        let pad = (w * 0.14).clamp(14.0, 36.0);
        let y = h - 2.0;
        let x0 = pad;
        let x1 = (w - pad).max(x0 + 8.0);
        let center = if effect == WidgetSurfaceEffect::BorderShimmer {
            (anim_t * 0.45).fract().clamp(0.12, 0.88)
        } else {
            0.5
        };
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: with_alpha(palette.primary, 0.0),
            },
            D2D1_GRADIENT_STOP {
                position: center,
                color: with_alpha(palette.secondary, underline_alpha),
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
                    1.6,
                    Some(&canvas.round_stroke),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_obsidian_glass_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    radius: f32,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    alert_pulse: f32,
) {
    let bg_alpha = (f32::from(opacity) / 255.0).clamp(0.10, 0.97);
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 0.5,
            top: 0.5,
            right: w - 0.5,
            bottom: h - 0.5,
        },
        radiusX: radius,
        radiusY: radius,
    };

    // Dark obsidian vertical gradient (#0A0E17 -> #111827)
    if let Ok(bg_grad) = canvas.vertical_gradient(
        0.0,
        h,
        rgba_f(10, 14, 23, bg_alpha),
        rgba_f(17, 24, 39, (bg_alpha * 0.96).min(1.0)),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&outer_rr, &bg_grad);
        }
    }

    // Subtle accent top-edge specular sheen fading downward
    let inner_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 1.5,
            top: 1.5,
            right: w - 1.5,
            bottom: h - 1.5,
        },
        radiusX: (radius - 1.0).max(4.0),
        radiusY: (radius - 1.0).max(4.0),
    };
    if let Ok(sheen) = canvas.vertical_gradient(
        1.0,
        (h * 0.42).max(24.0),
        with_alpha(palette.secondary, 0.18),
        with_alpha(palette.secondary, 0.0),
    ) {
        unsafe {
            canvas.dc_rt.DrawRoundedRectangle(&inner_rr, &sheen, 1.0, None);
        }
    }

    // Crisp 1px outer hairline border
    let border_col = if alert_pulse > 0.01 {
        with_alpha(palette.secondary, (0.35 + alert_pulse * 0.65).min(1.0))
    } else if hovered {
        with_alpha(palette.glow, 0.85)
    } else {
        with_alpha(palette.secondary, 0.22)
    };
    let stroke_w = if alert_pulse > 0.01 { 2.0 } else { 1.0 };
    if let Ok(border_brush) = canvas.solid_brush(border_col) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&outer_rr, &border_brush, stroke_w, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_liquid_aurora_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    radius: f32,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    alert_pulse: f32,
) {
    let bg_alpha = (f32::from(opacity) / 255.0).clamp(0.10, 0.94);
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 0.6,
            top: 0.6,
            right: w - 0.6,
            bottom: h - 0.6,
        },
        radiusX: radius,
        radiusY: radius,
    };

    // 1. Translucent smoked liquid glass base
    if let Ok(base) = canvas.vertical_gradient(
        0.0,
        h,
        rgba_f(14, 19, 32, (bg_alpha * 0.84).clamp(0.14, 0.88)),
        rgba_f(9, 13, 24, (bg_alpha * 0.90).clamp(0.16, 0.92)),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&outer_rr, &base);
        }
    }

    // 2. Soft dual-tone ambient aurora wash inside the glass card (clipped to rounded rect)
    unsafe {
        if let Ok(clip_rr) = canvas.d2d_factory.CreateRoundedRectangleGeometry(&outer_rr)
            && let Ok(layer) = canvas.dc_rt.CreateLayer(None)
            && let Ok(clip_geom) = clip_rr.cast::<ID2D1Geometry>()
        {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: outer_rr.rect,
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_geom)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            canvas.dc_rt.PushLayer(&params, &layer);

            // Top-left primary aurora pool (~16% alpha)
            if let Ok(rad_tl) = canvas.radial_gradient(
                Vector2::new(w * 0.14, h * 0.12),
                w * 0.72,
                h * 0.82,
                with_alpha(palette.primary, 0.18),
                with_alpha(palette.primary, 0.0),
            ) {
                canvas.dc_rt.FillRectangle(&outer_rr.rect, &rad_tl);
            }
            // Bottom-right secondary aurora pool (~15% alpha)
            if let Ok(rad_br) = canvas.radial_gradient(
                Vector2::new(w * 0.88, h * 0.90),
                w * 0.68,
                h * 0.78,
                with_alpha(palette.secondary, 0.16),
                with_alpha(palette.secondary, 0.0),
            ) {
                canvas.dc_rt.FillRectangle(&outer_rr.rect, &rad_br);
            }
            // Subtle top glass frost dome highlight
            if let Ok(top_frost) = canvas.vertical_gradient(
                0.0,
                (h * 0.34).max(18.0),
                rgba_f(255, 255, 255, 0.09),
                rgba_f(255, 255, 255, 0.0),
            ) {
                canvas.dc_rt.FillRectangle(&outer_rr.rect, &top_frost);
            }

            canvas.dc_rt.PopLayer();
            let mut params = params;
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    // 3. Double-bevel inner specular highlight (bright frost top-left fading softly to bottom-right)
    let bevel_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 1.8,
            top: 1.8,
            right: w - 1.8,
            bottom: h - 1.8,
        },
        radiusX: (radius - 1.2).max(4.0),
        radiusY: (radius - 1.2).max(4.0),
    };
    let bevel_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: rgba_f(255, 255, 255, 0.42),
        },
        D2D1_GRADIENT_STOP {
            position: 0.38,
            color: with_alpha(palette.secondary, 0.18),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: with_alpha(palette.primary, 0.04),
        },
    ];
    if let Ok(bevel_grad) = canvas.linear_gradient_stops(
        Vector2::new(0.0, 0.0),
        Vector2::new(w, h),
        &bevel_stops,
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&bevel_rr, &bevel_grad, 1.0, None);
        }
    }

    // 4. Crisp 1.2px outer luminous rim
    let rim_stops = if alert_pulse > 0.01 {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: with_alpha(palette.secondary, (0.55 + alert_pulse * 0.45).min(1.0)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.primary, (0.45 + alert_pulse * 0.45).min(1.0)),
            },
        ]
    } else if hovered {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba_f(255, 255, 255, 0.65),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.secondary, 0.72),
            },
        ]
    } else {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba_f(255, 255, 255, 0.36),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.secondary, 0.28),
            },
        ]
    };
    if let Ok(rim_grad) =
        canvas.linear_gradient_stops(Vector2::new(0.0, 0.0), Vector2::new(w, h), &rim_stops)
    {
        unsafe {
            canvas.dc_rt.DrawRoundedRectangle(
                &outer_rr,
                &rim_grad,
                if alert_pulse > 0.01 { 2.0 } else { 1.2 },
                None,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cyber_hud_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
    alert_pulse: f32,
) {
    let cut = 10.0f32.min(h * 0.28).min(w * 0.16);
    let m = 1.0;
    let pts = [
        Vector2::new(m + cut, m),
        Vector2::new(w - m - cut, m),
        Vector2::new(w - m, m + cut),
        Vector2::new(w - m, h - m - cut),
        Vector2::new(w - m - cut, h - m),
        Vector2::new(m + cut, h - m),
        Vector2::new(m, h - m - cut),
        Vector2::new(m, m + cut),
    ];

    let Ok(poly) = canvas.polygon_geometry(&pts) else {
        return;
    };

    let bg_alpha = (f32::from(opacity) / 255.0).clamp(0.12, 0.95);
    if let Ok(bg_grad) = canvas.vertical_gradient(
        0.0,
        h,
        rgba_f(9, 13, 22, bg_alpha),
        rgba_f(14, 21, 34, (bg_alpha * 0.96).min(1.0)),
    ) {
        unsafe {
            canvas.dc_rt.FillGeometry(&poly, &bg_grad, None);
        }
    }

    // Subtle micro-dot tactical grid inside (12dp spacing at 6% alpha)
    if let Ok(dot_brush) = canvas.solid_brush(with_alpha(palette.secondary, 0.065)) {
        let mut y = 12.0;
        while y < h - 8.0 {
            let mut x = 12.0;
            while x < w - 8.0 {
                // Skip dots outside chamfer corners
                let in_tl = (x - m) + (y - m) < cut + 3.0;
                let in_tr = (w - m - x) + (y - m) < cut + 3.0;
                let in_bl = (x - m) + (h - m - y) < cut + 3.0;
                let in_br = (w - m - x) + (h - m - y) < cut + 3.0;
                if !in_tl && !in_tr && !in_bl && !in_br {
                    let dot = D2D1_ELLIPSE {
                        point: Vector2::new(x, y),
                        radiusX: 0.75,
                        radiusY: 0.75,
                    };
                    unsafe {
                        canvas.dc_rt.FillEllipse(&dot, &dot_brush);
                    }
                }
                x += 12.0;
            }
            y += 12.0;
        }
    }

    // Surface effect ambient wash for Cyber HUD
    let effect_boost = match effect {
        WidgetSurfaceEffect::None => 0.0,
        WidgetSurfaceEffect::BreathingGlow => 0.5 + 0.5 * (anim_t * 1.6).sin(),
        WidgetSurfaceEffect::BorderShimmer => 0.35,
        WidgetSurfaceEffect::AudioReactiveGlow => audio_energy,
    };
    if effect_boost > 0.02
        && let Ok(wash) = canvas.vertical_gradient(
            0.0,
            h * 0.45,
            with_alpha(palette.primary, 0.14 * effect_boost),
            with_alpha(palette.primary, 0.0),
        )
    {
        unsafe {
            canvas.dc_rt.FillGeometry(&poly, &wash, None);
        }
    }

    // Crisp outer thin tactical frame
    let frame_alpha = if alert_pulse > 0.01 {
        (0.45 + alert_pulse * 0.55).min(1.0)
    } else if hovered {
        0.62
    } else {
        (0.28 + effect_boost * 0.25).min(0.85)
    };
    if let Ok(frame_brush) = canvas.solid_brush(with_alpha(palette.primary, frame_alpha)) {
        unsafe {
            canvas.dc_rt.DrawGeometry(
                &poly,
                &frame_brush,
                if alert_pulse > 0.01 { 1.8 } else { 1.0 },
                None,
            );
        }
    }

    // Optional border shimmer beam along top & bottom HUD rails
    if effect == WidgetSurfaceEffect::BorderShimmer {
        draw_shimmer_edge_lines(canvas, m + cut, w - m - cut, m, h - m, palette, anim_t);
    }

    // 4 bold luminous chamfered corner brackets in palette.secondary
    let arm = 11.0f32.min(w * 0.12).min(h * 0.22);
    let bracket_alpha = if hovered || alert_pulse > 0.01 {
        0.98
    } else {
        (0.78 + effect_boost * 0.20).min(1.0)
    };
    if let Ok(b) = canvas.solid_brush(with_alpha(palette.secondary, bracket_alpha)) {
        let corners = [
            // Top-left chamfer bracket
            [
                Vector2::new(m, m + cut + arm),
                Vector2::new(m, m + cut),
                Vector2::new(m + cut, m),
                Vector2::new(m + cut + arm, m),
            ],
            // Top-right chamfer bracket
            [
                Vector2::new(w - m - cut - arm, m),
                Vector2::new(w - m - cut, m),
                Vector2::new(w - m, m + cut),
                Vector2::new(w - m, m + cut + arm),
            ],
            // Bottom-right chamfer bracket
            [
                Vector2::new(w - m, h - m - cut - arm),
                Vector2::new(w - m, h - m - cut),
                Vector2::new(w - m - cut, h - m),
                Vector2::new(w - m - cut - arm, h - m),
            ],
            // Bottom-left chamfer bracket
            [
                Vector2::new(m + cut + arm, h - m),
                Vector2::new(m + cut, h - m),
                Vector2::new(m, h - m - cut),
                Vector2::new(m, h - m - cut - arm),
            ],
        ];
        unsafe {
            for segs in &corners {
                for pair in segs.windows(2) {
                    canvas
                        .dc_rt
                        .DrawLine(pair[0], pair[1], &b, 2.0, Some(&canvas.round_stroke));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_neon_outline_chrome(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    radius: f32,
    palette: &WidgetPalette,
    opacity: u8,
    hovered: bool,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
    alert_pulse: f32,
) {
    let inset = 2.6;
    let core_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: inset,
            top: inset,
            right: w - inset,
            bottom: h - inset,
        },
        radiusX: radius,
        radiusY: radius,
    };

    // Deep dark translucent glass core (opacity * 0.72)
    let core_alpha = ((f32::from(opacity) / 255.0) * 0.72).clamp(0.12, 0.78);
    if let Ok(core_fill) = canvas.vertical_gradient(
        inset,
        h - inset,
        rgba_f(7, 10, 18, core_alpha),
        rgba_f(11, 16, 28, (core_alpha * 1.04).min(0.84)),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&core_rr, &core_fill);
        }
    }

    let boost = match effect {
        WidgetSurfaceEffect::None => 0.0,
        WidgetSurfaceEffect::BreathingGlow => 0.5 + 0.5 * (anim_t * 1.6).sin(),
        WidgetSurfaceEffect::BorderShimmer => 0.25,
        WidgetSurfaceEffect::AudioReactiveGlow => audio_energy,
    };
    let halo_mult = (1.0 + boost * 0.55 + alert_pulse * 0.50 + if hovered { 0.22 } else { 0.0 })
        .clamp(1.0, 1.85);

    // 3-pass soft luminous neon halo: 4.5dp @ 14%, 2.4dp @ 32%, 1.2dp crisp gradient @ 92%
    if let Ok(outer_glow) = canvas.horizontal_gradient(
        inset,
        w - inset,
        with_alpha(palette.primary, (0.14 * halo_mult).min(0.45)),
        with_alpha(palette.secondary, (0.14 * halo_mult).min(0.45)),
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &outer_glow, 4.5, None);
        }
    }
    if let Ok(mid_glow) = canvas.horizontal_gradient(
        inset,
        w - inset,
        with_alpha(palette.primary, (0.32 * halo_mult).min(0.75)),
        with_alpha(palette.secondary, (0.32 * halo_mult).min(0.75)),
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &mid_glow, 2.4, None);
        }
    }
    if let Ok(crisp_core) = canvas.linear_gradient_stops(
        Vector2::new(inset, inset),
        Vector2::new(w - inset, h - inset),
        &[
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: with_alpha(palette.primary, 0.94),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.secondary, 0.94),
            },
        ],
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &crisp_core, 1.2, None);
        }
    }

    if effect == WidgetSurfaceEffect::BorderShimmer {
        draw_shimmer_edge_lines(
            canvas,
            inset + radius * 0.65,
            w - inset - radius * 0.65,
            inset,
            h - inset,
            palette,
            anim_t,
        );
    } else if effect == WidgetSurfaceEffect::AudioReactiveGlow
        && audio_energy > 0.05
        && let Ok(wash) = canvas.vertical_gradient(
            inset,
            h * 0.55,
            with_alpha(palette.secondary, 0.14 * audio_energy),
            with_alpha(palette.primary, 0.0),
        )
    {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&core_rr, &wash);
        }
    }
}

/// Applies subtle animated surface effect overlays onto rounded card styles (`ObsidianGlass` &
/// `LiquidAurora`).
#[allow(clippy::too_many_arguments)]
fn draw_rounded_surface_effect(
    canvas: &DesktopD2dCanvas,
    w: f32,
    h: f32,
    radius: f32,
    inset: f32,
    palette: &WidgetPalette,
    effect: WidgetSurfaceEffect,
    anim_t: f32,
    audio_energy: f32,
) {
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: inset,
            top: inset,
            right: w - inset,
            bottom: h - inset,
        },
        radiusX: radius,
        radiusY: radius,
    };

    match effect {
        WidgetSurfaceEffect::None => {}
        WidgetSurfaceEffect::BreathingGlow => {
            let wave = 0.5 + 0.5 * (anim_t * 1.6).sin();
            // Soft top-edge ambient aura
            if let Ok(aura) = canvas.vertical_gradient(
                inset,
                (h * 0.44).max(22.0),
                with_alpha(palette.secondary, 0.05 + wave * 0.12),
                with_alpha(palette.secondary, 0.0),
            ) {
                unsafe {
                    canvas.dc_rt.FillRoundedRectangle(&rr, &aura);
                }
            }
            // Gentle breathing rim highlight
            if let Ok(rim) = canvas.solid_brush(with_alpha(palette.secondary, 0.08 + wave * 0.24)) {
                unsafe {
                    canvas.dc_rt.DrawRoundedRectangle(&rr, &rim, 1.3, None);
                }
            }
        }
        WidgetSurfaceEffect::BorderShimmer => {
            draw_shimmer_edge_lines(
                canvas,
                inset + radius * 0.7,
                w - inset - radius * 0.7,
                inset + 0.4,
                h - inset - 0.4,
                palette,
                anim_t,
            );
        }
        WidgetSurfaceEffect::AudioReactiveGlow => {
            if audio_energy <= 0.01 {
                return;
            }
            // Inner ambient glow pulse scaled by live bass/mid energy
            if let Ok(wash) = canvas.vertical_gradient(
                inset,
                (h * 0.55).max(24.0),
                with_alpha(palette.primary, 0.18 * audio_energy),
                with_alpha(palette.secondary, 0.0),
            ) {
                unsafe {
                    canvas.dc_rt.FillRoundedRectangle(&rr, &wash);
                }
            }
            // Reactive outer halo
            if let Ok(rim) = canvas.horizontal_gradient(
                inset,
                w - inset,
                with_alpha(palette.primary, 0.55 * audio_energy),
                with_alpha(palette.secondary, 0.72 * audio_energy),
            ) {
                unsafe {
                    canvas.dc_rt.DrawRoundedRectangle(&rr, &rim, 2.0, None);
                }
            }
        }
    }
}

/// Draws a sleek sweeping specular light beam gliding along the top and bottom glass edges.
fn draw_shimmer_edge_lines(
    canvas: &DesktopD2dCanvas,
    x0: f32,
    x1: f32,
    y_top: f32,
    y_bot: f32,
    palette: &WidgetPalette,
    anim_t: f32,
) {
    if x1 <= x0 + 6.0 {
        return;
    }
    let pos_top = (anim_t * 0.45).fract();
    let pos_bot = (1.0 - pos_top).clamp(0.0, 1.0);

    for (y, center, alpha) in [(y_top, pos_top, 0.78f32), (y_bot, pos_bot, 0.42f32)] {
        let left_stop = (center - 0.22).clamp(0.0, 1.0);
        let right_stop = (center + 0.22).clamp(0.0, 1.0);
        let stops = [
            D2D1_GRADIENT_STOP {
                position: left_stop,
                color: with_alpha(palette.secondary, 0.0),
            },
            D2D1_GRADIENT_STOP {
                position: center.clamp(0.0, 1.0),
                color: with_alpha(palette.secondary, alpha),
            },
            D2D1_GRADIENT_STOP {
                position: right_stop,
                color: with_alpha(palette.secondary, 0.0),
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
                    1.6,
                    Some(&canvas.round_stroke),
                );
            }
        }
    }
}
