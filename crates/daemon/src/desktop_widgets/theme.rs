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

/// Resolves one of the 6 curated Sora Aura refined widget accent palettes
/// (calm, pearl-satin luxury tones — zero harsh AI neon).
pub const fn resolve_widget_palette(theme: WidgetAccentTheme) -> WidgetPalette {
    match theme {
        WidgetAccentTheme::AuraIce => WidgetPalette {
            primary: rgba_f(91, 135, 245, 1.0),      // #5B87F5 Soft Sapphire
            secondary: rgba_f(207, 224, 255, 1.0),   // #CFE0FF Mist Pearl
            glow: rgba_f(139, 180, 255, 0.85),       // #8BB4FF Soft Sky
            subtle_tint: rgba_f(91, 135, 245, 0.14),
        },
        WidgetAccentTheme::CyberViolet => WidgetPalette {
            primary: rgba_f(139, 124, 246, 1.0),     // #8B7CF6 Soft Iris
            secondary: rgba_f(223, 200, 255, 1.0),   // #DFC8FF Lilac Silk
            glow: rgba_f(183, 166, 250, 0.85),       // #B7A6FA Violet Mist
            subtle_tint: rgba_f(139, 124, 246, 0.14),
        },
        WidgetAccentTheme::EmeraldPulse => WidgetPalette {
            primary: rgba_f(52, 168, 127, 1.0),      // #34A87F Calm Jade
            secondary: rgba_f(167, 240, 211, 1.0),   // #A7F0D3 Mint Dew
            glow: rgba_f(108, 214, 174, 0.85),       // #6CD6AE Seafoam
            subtle_tint: rgba_f(52, 168, 127, 0.14),
        },
        WidgetAccentTheme::SolarAmber => WidgetPalette {
            primary: rgba_f(224, 142, 69, 1.0),      // #E08E45 Amber Honey
            secondary: rgba_f(250, 217, 150, 1.0),   // #FAD996 Soft Gold
            glow: rgba_f(240, 183, 106, 0.85),       // #F0B76A Sunlit Peach
            subtle_tint: rgba_f(224, 142, 69, 0.14),
        },
        WidgetAccentTheme::CrimsonRose => WidgetPalette {
            primary: rgba_f(217, 92, 122, 1.0),      // #D95C7A Velvet Rose
            secondary: rgba_f(251, 196, 208, 1.0),   // #FBC4D0 Blush Petal
            glow: rgba_f(238, 143, 164, 0.85),       // #EE8FA4 Soft Coral
            subtle_tint: rgba_f(217, 92, 122, 0.14),
        },
        WidgetAccentTheme::MonochromeFrost => WidgetPalette {
            primary: rgba_f(158, 166, 184, 1.0),     // #9EA6B8 Cool Titanium
            secondary: rgba_f(244, 246, 250, 1.0),   // #F4F6FA Pure Snow
            glow: rgba_f(216, 222, 233, 0.85),       // #D8DEE9 Satin Silver
            subtle_tint: rgba_f(158, 166, 184, 0.12),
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
    let bg_alpha = (f32::from(opacity) / 255.0).clamp(0.12, 0.94);
    let r = (radius + 2.0).min(h * 0.46);
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 1.0,
            top: 1.0,
            right: w - 1.0,
            bottom: h - 1.0,
        },
        radiusX: r,
        radiusY: r,
    };

    // 1. Calm smoked neutral graphite glass base (zero harsh navy tint)
    if let Ok(bg_grad) = canvas.vertical_gradient(
        0.0,
        h,
        rgba_f(24, 26, 32, (bg_alpha * 0.92).min(0.95)),
        rgba_f(15, 17, 21, (bg_alpha * 0.96).min(0.97)),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&outer_rr, &bg_grad);
        }
    }

    // 2. Clipped satin glass refraction sheen + whisper-soft accent warmth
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

            // Top-half satin glass reflection
            if let Ok(top_sheen) = canvas.vertical_gradient(
                0.0,
                (h * 0.42).max(20.0),
                rgba_f(255, 255, 255, 0.075),
                rgba_f(255, 255, 255, 0.0),
            ) {
                canvas.dc_rt.FillRectangle(&outer_rr.rect, &top_sheen);
            }
            // Delicate ambient accent pool in upper-left
            if let Ok(pool) = canvas.radial_gradient(
                Vector2::new(w * 0.16, h * 0.08),
                w * 0.65,
                h * 0.72,
                with_alpha(palette.primary, 0.09),
                with_alpha(palette.primary, 0.0),
            ) {
                canvas.dc_rt.FillRectangle(&outer_rr.rect, &pool);
            }

            canvas.dc_rt.PopLayer();
            let mut params = params;
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    // 3. Delicate inner top-edge glass bevel (white 14% -> transparent)
    let inner_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 2.0,
            top: 2.0,
            right: w - 2.0,
            bottom: h - 2.0,
        },
        radiusX: (r - 1.0).max(4.0),
        radiusY: (r - 1.0).max(4.0),
    };
    if let Ok(sheen) = canvas.vertical_gradient(
        1.5,
        (h * 0.36).max(20.0),
        rgba_f(255, 255, 255, 0.16),
        rgba_f(255, 255, 255, 0.0),
    ) {
        unsafe {
            canvas.dc_rt.DrawRoundedRectangle(&inner_rr, &sheen, 0.85, None);
        }
    }

    // 4. Crisp 1px frosted light-source border (white 20% top-left -> 6% bottom-right)
    let rim_stops = if alert_pulse > 0.01 {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: with_alpha(palette.secondary, (0.40 + alert_pulse * 0.55).min(1.0)),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.primary, (0.30 + alert_pulse * 0.50).min(1.0)),
            },
        ]
    } else if hovered {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba_f(255, 255, 255, 0.38),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.secondary, 0.32),
            },
        ]
    } else {
        [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: rgba_f(255, 255, 255, 0.21),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: rgba_f(255, 255, 255, 0.06),
            },
        ]
    };
    let stroke_w = if alert_pulse > 0.01 { 1.8 } else { 1.0 };
    if let Ok(rim_brush) =
        canvas.linear_gradient_stops(Vector2::new(0.0, 0.0), Vector2::new(w, h), &rim_stops)
    {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&outer_rr, &rim_brush, stroke_w, None);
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

    // 3-pass refined satin luminous halo (calm & polished, never harsh neon)
    if let Ok(outer_glow) = canvas.horizontal_gradient(
        inset,
        w - inset,
        with_alpha(palette.primary, (0.09 * halo_mult).min(0.28)),
        with_alpha(palette.secondary, (0.09 * halo_mult).min(0.28)),
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &outer_glow, 3.6, None);
        }
    }
    if let Ok(mid_glow) = canvas.horizontal_gradient(
        inset,
        w - inset,
        with_alpha(palette.primary, (0.20 * halo_mult).min(0.50)),
        with_alpha(palette.secondary, (0.20 * halo_mult).min(0.50)),
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &mid_glow, 1.9, None);
        }
    }
    if let Ok(crisp_core) = canvas.linear_gradient_stops(
        Vector2::new(inset, inset),
        Vector2::new(w - inset, h - inset),
        &[
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: with_alpha(palette.secondary, 0.72),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: with_alpha(palette.primary, 0.64),
            },
        ],
    ) {
        unsafe {
            canvas
                .dc_rt
                .DrawRoundedRectangle(&core_rr, &crisp_core, 1.05, None);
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
