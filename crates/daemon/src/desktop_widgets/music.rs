//! Desktop Music Widget — 5 Bespoke Direct2D Templates:
//! - `GlassCard` (`304×96dp`) — album art + metadata + progress + transport controls
//! - `VinylSpin` (`320×104dp`) — album sleeve + smoothly rotating vinyl disc + controls
//! - `CompactPill` (`284×54dp`) — ultra-slim single-row pill + bottom progress hairline
//! - `SpectrumDeck` (`316×146dp`) — live WASAPI spectrum bars rising seamlessly off the top of a sleek card
//! - `EditorialLine` (`312×106dp`) — minimalist borderless timeline + centered uppercase title + delicate controls

use std::f32::consts::PI;

use rwe_core::{
    DesktopMediaAction, DesktopWidgetInstanceConfig, DesktopWidgetStyle, MusicTemplate,
    MusicWidgetConfig,
};
use rwe_win_desktop::SmtcSnapshot;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT};
use windows_numerics::Vector2;

use super::canvas::{
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, COL_TEXT_SUBTLE, DesktopD2dCanvas, TextAlign,
    dip_rect_to_phys, rgba_f,
};
use super::theme::{
    WidgetPalette, draw_styled_card_chrome, draw_styled_card_chrome_at, with_alpha,
};
use super::{WidgetActionKind, WidgetHitZone};

pub const fn base_size_dip(cfg: &MusicWidgetConfig) -> (f32, f32) {
    match cfg.template {
        MusicTemplate::GlassCard => (304.0, 96.0),
        MusicTemplate::VinylSpin => (320.0, 104.0),
        MusicTemplate::CompactPill => (284.0, 54.0),
        MusicTemplate::SpectrumDeck => (316.0, 146.0),
        MusicTemplate::EditorialLine => (312.0, 106.0),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    audio_bands: &[f32; 32],
    audio_silent: bool,
    smtc: &SmtcSnapshot,
    dpi: u32,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let (w_dip, h_dip) = base_size_dip(cfg);
    let minimal = inst.style == DesktopWidgetStyle::MinimalFloating;

    // `SpectrumDeck` draws its card chrome ONLY on the lower 98dp sub-rect so the top 48dp
    // stays open and transparent for live spectrum bars rising directly off the card's top rim!
    if cfg.template != MusicTemplate::SpectrumDeck {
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
    }

    match cfg.template {
        MusicTemplate::GlassCard => render_glass_card(
            canvas,
            inst,
            cfg,
            palette,
            smtc,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
        MusicTemplate::VinylSpin => render_vinyl_spin(
            canvas,
            inst,
            cfg,
            palette,
            anim_t,
            smtc,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
        MusicTemplate::CompactPill => render_compact_pill(
            canvas,
            inst,
            cfg,
            palette,
            smtc,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
        MusicTemplate::SpectrumDeck => render_spectrum_deck(
            canvas,
            inst,
            cfg,
            palette,
            anim_t,
            audio_energy,
            audio_bands,
            audio_silent,
            smtc,
            w_dip,
            h_dip,
            dpi,
            minimal,
            card_hovered,
            hovered_zone,
        ),
        MusicTemplate::EditorialLine => render_editorial_line(
            canvas,
            inst,
            cfg,
            palette,
            smtc,
            w_dip,
            h_dip,
            dpi,
            minimal,
            hovered_zone,
        ),
    }
}

fn resolve_track_labels(smtc: &SmtcSnapshot) -> (&str, &str) {
    if smtc.has_session {
        let t = if smtc.title.trim().is_empty() {
            "Unknown Track"
        } else {
            smtc.title.as_str()
        };
        let a = if smtc.artist.trim().is_empty() {
            "Media Session Active"
        } else {
            smtc.artist.as_str()
        };
        (t, a)
    } else {
        ("No media playing", "Open Spotify, YouTube, or VLC")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_glass_card(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    smtc: &SmtcSnapshot,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 14.0;
    let art_size = 64.0;
    let art_rect = D2D_RECT_F {
        left: pad,
        top: (h_dip - art_size) * 0.5,
        right: pad + art_size,
        bottom: (h_dip + art_size) * 0.5,
    };

    let content_x = if cfg.show_album_art {
        if let Some(thumb) = smtc.thumbnail_bgra.as_ref()
            && smtc.has_session
        {
            canvas.draw_bgra_rounded_bitmap(art_rect, 10.0, thumb.width, thumb.height, &thumb.bgra);
        } else {
            draw_fallback_vinyl(canvas, art_rect, palette, minimal);
        }
        art_rect.right + 12.0
    } else {
        pad
    };

    let content_w = (w_dip - content_x - pad).max(60.0);
    let (title_text, artist_text) = resolve_track_labels(smtc);

    canvas.draw_text_str(
        &canvas.fmt_title_15,
        title_text,
        content_x,
        11.0,
        content_w,
        20.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        artist_text,
        content_x,
        30.0,
        content_w,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(210, 222, 240, 0.92)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if cfg.show_progress {
        let ratio = if smtc.has_session && smtc.duration_secs > 0.5 {
            (smtc.position_secs / smtc.duration_secs) as f32
        } else {
            0.0
        };
        let bar_y = if cfg.show_controls { 51.0 } else { 62.0 };
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: content_x,
                top: bar_y,
                right: content_x + content_w,
                bottom: bar_y + 3.5,
            },
            ratio,
            palette.primary,
            palette.secondary,
            minimal,
        );
        if !cfg.show_controls {
            let pos_str = format_mm_ss(smtc.position_secs);
            let dur_str = format_mm_ss(smtc.duration_secs);
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &pos_str,
                content_x,
                bar_y + 7.0,
                50.0,
                13.0,
                TextAlign::Leading,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &dur_str,
                content_x + content_w - 50.0,
                bar_y + 7.0,
                50.0,
                13.0,
                TextAlign::Trailing,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
        }
    }

    if cfg.show_controls {
        let cy = 73.5;
        let btn_r = 12.5;
        let play_r = 14.0;
        let cx_play = content_x + content_w * 0.5;
        let cx_prev = cx_play - 34.0;
        let cx_next = cx_play + 34.0;

        if cfg.show_progress && smtc.has_session && smtc.duration_secs > 0.5 {
            let pos_str = format_mm_ss(smtc.position_secs);
            let dur_str = format_mm_ss(smtc.duration_secs);
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &pos_str,
                content_x,
                67.0,
                40.0,
                13.0,
                TextAlign::Leading,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &dur_str,
                content_x + content_w - 40.0,
                67.0,
                40.0,
                13.0,
                TextAlign::Trailing,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
        }

        draw_transport_buttons(
            canvas,
            inst,
            palette,
            smtc.is_playing,
            dpi,
            minimal,
            hovered_zone,
            [(cx_prev, cy, btn_r, DesktopMediaAction::Prev, false),
             (cx_play, cy, play_r, DesktopMediaAction::PlayPause, true),
             (cx_next, cy, btn_r, DesktopMediaAction::Next, false)],
            &mut zones,
        );
    }

    zones
}

#[allow(clippy::too_many_arguments)]
fn render_vinyl_spin(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    smtc: &SmtcSnapshot,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 14.0;

    let content_x = if cfg.show_album_art {
        let sleeve_sz = 66.0;
        let sleeve_top = (h_dip - sleeve_sz) * 0.5;
        let sleeve_rect = D2D_RECT_F {
            left: pad,
            top: sleeve_top,
            right: pad + sleeve_sz,
            bottom: sleeve_top + sleeve_sz,
        };

        // Smoothly rotating Vinyl Record peeking out from behind the album sleeve
        let vinyl_r = 30.0;
        let vinyl_cx = sleeve_rect.right + 4.0;
        let vinyl_cy = h_dip * 0.5;
        let angle = if smtc.is_playing { anim_t * 1.1 } else { 0.0 };
        draw_spinning_vinyl_disc(canvas, vinyl_cx, vinyl_cy, vinyl_r, angle, palette);

        // Album sleeve on top of the left side of the vinyl
        if let Some(thumb) = smtc.thumbnail_bgra.as_ref()
            && smtc.has_session
        {
            canvas.draw_bgra_rounded_bitmap(
                sleeve_rect,
                9.0,
                thumb.width,
                thumb.height,
                &thumb.bgra,
            );
        } else {
            draw_fallback_sleeve(canvas, sleeve_rect, palette, minimal);
        }

        // Crisp subtle rim around sleeve
        let sleeve_rr = windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
            rect: sleeve_rect,
            radiusX: 9.0,
            radiusY: 9.0,
        };
        if let Ok(sr) = canvas.solid_brush(with_alpha(palette.secondary, 0.34)) {
            unsafe {
                canvas.dc_rt.DrawRoundedRectangle(&sleeve_rr, &sr, 1.0, None);
            }
        }

        vinyl_cx + vinyl_r + 12.0
    } else {
        pad
    };

    let content_w = (w_dip - content_x - pad).max(72.0);
    let (title_text, artist_text) = resolve_track_labels(smtc);

    canvas.draw_text_str(
        &canvas.fmt_title_15,
        title_text,
        content_x,
        14.0,
        content_w,
        20.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        artist_text,
        content_x,
        34.0,
        content_w,
        15.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(216, 228, 244, 0.92)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if cfg.show_progress {
        let ratio = if smtc.has_session && smtc.duration_secs > 0.5 {
            (smtc.position_secs / smtc.duration_secs) as f32
        } else {
            0.0
        };
        let bar_y = if cfg.show_controls { 55.0 } else { 68.0 };
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: content_x,
                top: bar_y,
                right: content_x + content_w,
                bottom: bar_y + 3.5,
            },
            ratio,
            palette.primary,
            palette.secondary,
            minimal,
        );
    }

    if cfg.show_controls {
        let cy = 78.0;
        let btn_r = 12.0;
        let play_r = 13.5;
        let cx_play = content_x + content_w * 0.5;
        let cx_prev = cx_play - 34.0;
        let cx_next = cx_play + 34.0;

        draw_transport_buttons(
            canvas,
            inst,
            palette,
            smtc.is_playing,
            dpi,
            minimal,
            hovered_zone,
            [(cx_prev, cy, btn_r, DesktopMediaAction::Prev, false),
             (cx_play, cy, play_r, DesktopMediaAction::PlayPause, true),
             (cx_next, cy, btn_r, DesktopMediaAction::Next, false)],
            &mut zones,
        );
    }

    zones
}

#[allow(clippy::too_many_arguments)]
fn render_compact_pill(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    smtc: &SmtcSnapshot,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 10.0;
    let cy = (h_dip - 2.0) * 0.5;

    // Circular 34dp album art on left
    let art_sz = 34.0;
    let text_x = if cfg.show_album_art {
        let art_rect = D2D_RECT_F {
            left: pad,
            top: cy - art_sz * 0.5,
            right: pad + art_sz,
            bottom: cy + art_sz * 0.5,
        };
        if let Some(thumb) = smtc.thumbnail_bgra.as_ref()
            && smtc.has_session
        {
            canvas.draw_bgra_rounded_bitmap(
                art_rect,
                art_sz * 0.5,
                thumb.width,
                thumb.height,
                &thumb.bgra,
            );
        } else {
            draw_fallback_vinyl(canvas, art_rect, palette, minimal);
        }
        art_rect.right + 10.0
    } else {
        pad + 4.0
    };

    // Compact Prev / Play-Pause / Next buttons on right
    let controls_w = if cfg.show_controls { 78.0 } else { 0.0 };
    let text_w = (w_dip - text_x - pad - controls_w).max(52.0);
    let (title_text, artist_text) = resolve_track_labels(smtc);

    canvas.draw_text_str(
        &canvas.fmt_body_12,
        title_text,
        text_x,
        8.0,
        text_w,
        18.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_label_9_5,
        artist_text,
        text_x,
        26.0,
        text_w,
        14.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(216, 228, 244, 0.90)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if cfg.show_controls {
        let cx_next = w_dip - pad - 11.0;
        let cx_play = cx_next - 26.0;
        let cx_prev = cx_play - 26.0;
        draw_transport_buttons(
            canvas,
            inst,
            palette,
            smtc.is_playing,
            dpi,
            minimal,
            hovered_zone,
            [(cx_prev, cy, 10.0, DesktopMediaAction::Prev, false),
             (cx_play, cy, 12.0, DesktopMediaAction::PlayPause, true),
             (cx_next, cy, 10.0, DesktopMediaAction::Next, false)],
            &mut zones,
        );
    }

    // Bottom 2dp accent progress hairline
    if cfg.show_progress {
        let ratio = if smtc.has_session && smtc.duration_secs > 0.5 {
            (smtc.position_secs / smtc.duration_secs) as f32
        } else {
            0.0
        };
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: 14.0,
                top: h_dip - 4.5,
                right: w_dip - 14.0,
                bottom: h_dip - 2.5,
            },
            ratio,
            palette.primary,
            palette.secondary,
            minimal,
        );
    }

    zones
}

/// `SpectrumDeck` (`316×146dp`):
/// Top `48dp` open transparent zone renders 24 crisp live WASAPI audio spectrum bars rising
/// seamlessly off the top edge of the lower `98dp` frosted/minimal music card.
#[allow(clippy::too_many_arguments)]
fn render_spectrum_deck(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    anim_t: f32,
    audio_energy: f32,
    audio_bands: &[f32; 32],
    audio_silent: bool,
    smtc: &SmtcSnapshot,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let spec_h = 48.0f32;
    let card_h = (h_dip - spec_h).max(80.0);

    // 1. Live 24-bar WASAPI audio spectrum rising off the top rim (y = 48.0 upward)
    let bar_count: usize = 24;
    let spec_pad_x = 18.0f32;
    let spec_w = (w_dip - spec_pad_x * 2.0).max(48.0);
    let gap = 3.0f32;
    let bar_w = ((spec_w - gap * ((bar_count - 1) as f32)) / (bar_count as f32)).max(2.0);
    let base_y = spec_h;
    let max_bar_h = spec_h - 5.0;

    if audio_silent {
        // Calm subtle breathing baseline silhouette when silent
        if let Ok(idle_grad) = canvas.vertical_gradient(
            base_y - 6.0,
            base_y,
            with_alpha(palette.secondary, 0.44),
            with_alpha(palette.primary, 0.14),
        ) {
            for i in 0..bar_count {
                let x0 = spec_pad_x + (i as f32) * (bar_w + gap);
                let wave = 2.4 + 1.4 * (anim_t * 1.3 + (i as f32) * 0.38).sin().abs();
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: base_y - wave,
                        right: x0 + bar_w,
                        bottom: base_y,
                    },
                    radiusX: (bar_w * 0.35).min(2.2),
                    radiusY: (bar_w * 0.35).min(2.2),
                };
                unsafe {
                    canvas.dc_rt.FillRoundedRectangle(&rr, &idle_grad);
                }
            }
        }
    } else if let Ok(bar_grad) = canvas.vertical_gradient(
        base_y - max_bar_h,
        base_y,
        palette.secondary,
        with_alpha(palette.primary, 0.88),
    ) {
        let cap_brush = canvas.solid_brush(rgba_f(245, 251, 255, 0.92)).ok();
        for i in 0..bar_count {
            let mapped = ((i * 32) / bar_count).min(31);
            let val = audio_bands[mapped].clamp(0.0, 1.0);
            let bh = (val * max_bar_h).max(3.0);
            let x0 = spec_pad_x + (i as f32) * (bar_w + gap);
            let x1 = x0 + bar_w;
            let top_y = (base_y - bh).max(2.0);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x0,
                    top: top_y,
                    right: x1,
                    bottom: base_y,
                },
                radiusX: (bar_w * 0.35).min(2.4),
                radiusY: (bar_w * 0.35).min(2.4),
            };
            unsafe {
                canvas.dc_rt.FillRoundedRectangle(&rr, &bar_grad);
            }
            if let Some(cb) = cap_brush.as_ref()
                && bh > 5.0
            {
                let tip_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x0,
                        top: top_y,
                        right: x1,
                        bottom: (top_y + 2.0).min(base_y),
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                unsafe {
                    canvas.dc_rt.FillRoundedRectangle(&tip_rr, cb);
                }
            }
        }
    }

    // Subtle luminous seam line anchoring the bars right onto the card's top rim
    if let Ok(rim) = canvas.horizontal_gradient(
        spec_pad_x,
        w_dip - spec_pad_x,
        with_alpha(palette.primary, 0.25),
        with_alpha(palette.secondary, 0.65),
    ) {
        unsafe {
            canvas.dc_rt.DrawLine(
                Vector2::new(spec_pad_x, base_y - 0.5),
                Vector2::new(w_dip - spec_pad_x, base_y - 0.5),
                &rim,
                1.2,
                Some(&canvas.round_stroke),
            );
        }
    }

    // 2. Lower 98dp music card chrome (drawn ONLY on y = 48..146!)
    draw_styled_card_chrome_at(
        canvas,
        0.0,
        spec_h,
        w_dip,
        card_h,
        inst.style,
        palette,
        inst.opacity,
        card_hovered,
        inst.surface_effect,
        anim_t,
        audio_energy,
        0.0,
    );

    // 3. Lower card content: 64dp album art + track metadata + glowing progress + controls
    let pad = 14.0;
    let art_size = 64.0;
    let art_top = spec_h + (card_h - art_size) * 0.5;
    let art_rect = D2D_RECT_F {
        left: pad,
        top: art_top,
        right: pad + art_size,
        bottom: art_top + art_size,
    };

    let content_x = if cfg.show_album_art {
        if let Some(thumb) = smtc.thumbnail_bgra.as_ref()
            && smtc.has_session
        {
            canvas.draw_bgra_rounded_bitmap(art_rect, 10.0, thumb.width, thumb.height, &thumb.bgra);
        } else {
            draw_fallback_vinyl(canvas, art_rect, palette, minimal);
        }
        art_rect.right + 12.0
    } else {
        pad
    };

    let content_w = (w_dip - content_x - pad).max(64.0);
    let (title_text, artist_text) = resolve_track_labels(smtc);

    canvas.draw_text_str(
        &canvas.fmt_title_15,
        title_text,
        content_x,
        spec_h + 11.0,
        content_w,
        20.0,
        TextAlign::Leading,
        true,
        COL_TEXT_PRIMARY,
        minimal,
    );
    canvas.draw_text_str(
        &canvas.fmt_small_10_5,
        artist_text,
        content_x,
        spec_h + 30.0,
        content_w,
        16.0,
        TextAlign::Leading,
        true,
        if minimal {
            rgba_f(216, 228, 245, 0.94)
        } else {
            COL_TEXT_MUTED
        },
        minimal,
    );

    if cfg.show_progress {
        let ratio = if smtc.has_session && smtc.duration_secs > 0.5 {
            (smtc.position_secs / smtc.duration_secs) as f32
        } else {
            0.0
        };
        let bar_y = spec_h + if cfg.show_controls { 51.0 } else { 62.0 };
        canvas.draw_progress_bar(
            D2D_RECT_F {
                left: content_x,
                top: bar_y,
                right: content_x + content_w,
                bottom: bar_y + 3.5,
            },
            ratio,
            palette.primary,
            palette.secondary,
            minimal,
        );
    }

    if cfg.show_controls {
        let cy = spec_h + 74.5;
        let btn_r = 12.0;
        let play_r = 13.5;
        let cx_play = content_x + content_w * 0.5;
        let cx_prev = cx_play - 34.0;
        let cx_next = cx_play + 34.0;

        if cfg.show_progress && smtc.has_session && smtc.duration_secs > 0.5 {
            let pos_str = format_mm_ss(smtc.position_secs);
            let dur_str = format_mm_ss(smtc.duration_secs);
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &pos_str,
                content_x,
                spec_h + 68.0,
                40.0,
                13.0,
                TextAlign::Leading,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
            canvas.draw_text_str(
                &canvas.fmt_label_9_5,
                &dur_str,
                content_x + content_w - 40.0,
                spec_h + 68.0,
                40.0,
                13.0,
                TextAlign::Trailing,
                false,
                COL_TEXT_SUBTLE,
                minimal,
            );
        }

        draw_transport_buttons(
            canvas,
            inst,
            palette,
            smtc.is_playing,
            dpi,
            minimal,
            hovered_zone,
            [
                (cx_prev, cy, btn_r, DesktopMediaAction::Prev, false),
                (cx_play, cy, play_r, DesktopMediaAction::PlayPause, true),
                (cx_next, cy, btn_r, DesktopMediaAction::Next, false),
            ],
            &mut zones,
        );
    }

    zones
}

/// `EditorialLine` (`312×106dp`):
/// Minimalist borderless timeline `mm:ss ————— mm:ss`, centered uppercase Track Title & Artist,
/// and delicate vector `Prev / Play-Pause / Next` controls with soft circular hover halos.
#[allow(clippy::too_many_arguments)]
fn render_editorial_line(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    cfg: &MusicWidgetConfig,
    palette: &WidgetPalette,
    smtc: &SmtcSnapshot,
    w_dip: f32,
    h_dip: f32,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut zones = Vec::with_capacity(3);
    let pad = 16.0;
    let inner_w = w_dip - pad * 2.0;

    // 1. Top row: `mm:ss ————— mm:ss` razor-thin luminous timeline + glowing playhead dot
    if cfg.show_progress {
        let pos_str = if smtc.has_session {
            format_mm_ss(smtc.position_secs)
        } else {
            "00:00".to_string()
        };
        let dur_str = if smtc.has_session {
            format_mm_ss(smtc.duration_secs)
        } else {
            "00:00".to_string()
        };
        let ratio = if smtc.has_session && smtc.duration_secs > 0.5 {
            (smtc.position_secs / smtc.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let row_y = 13.0;
        let ts_w = 36.0;
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            &pos_str,
            pad,
            row_y,
            ts_w,
            14.0,
            TextAlign::Leading,
            false,
            rgba_f(232, 240, 255, 0.90),
            true,
        );
        canvas.draw_text_str(
            &canvas.fmt_label_9_5,
            &dur_str,
            w_dip - pad - ts_w,
            row_y,
            ts_w,
            14.0,
            TextAlign::Trailing,
            false,
            rgba_f(210, 222, 242, 0.80),
            true,
        );

        let line_x0 = pad + ts_w + 8.0;
        let line_x1 = w_dip - pad - ts_w - 8.0;
        let line_y = row_y + 7.0;
        if let Ok(track) = canvas.solid_brush(if minimal {
            rgba_f(255, 255, 255, 0.24)
        } else {
            rgba_f(255, 255, 255, 0.16)
        }) {
            unsafe {
                canvas.dc_rt.DrawLine(
                    Vector2::new(line_x0, line_y),
                    Vector2::new(line_x1, line_y),
                    &track,
                    1.6,
                    Some(&canvas.round_stroke),
                );
            }
        }
        let head_x = line_x0 + (line_x1 - line_x0) * ratio;
        if ratio > 0.002
            && let Ok(active_grad) =
                canvas.horizontal_gradient(line_x0, head_x.max(line_x0 + 1.0), palette.primary, palette.secondary)
        {
            unsafe {
                canvas.dc_rt.DrawLine(
                    Vector2::new(line_x0, line_y),
                    Vector2::new(head_x, line_y),
                    &active_grad,
                    2.0,
                    Some(&canvas.round_stroke),
                );
            }
        }
        // Glowing playhead dot
        if let Ok(halo) = canvas.solid_brush(with_alpha(palette.secondary, 0.34)) {
            let ell = D2D1_ELLIPSE {
                point: Vector2::new(head_x, line_y),
                radiusX: 4.8,
                radiusY: 4.8,
            };
            unsafe {
                canvas.dc_rt.FillEllipse(&ell, &halo);
            }
        }
        if let Ok(core) = canvas.solid_brush(rgba_f(255, 255, 255, 0.96)) {
            let ell = D2D1_ELLIPSE {
                point: Vector2::new(head_x, line_y),
                radiusX: 2.2,
                radiusY: 2.2,
            };
            unsafe {
                canvas.dc_rt.FillEllipse(&ell, &core);
            }
        }
    }

    // 2. Centered uppercase Track Title & subtle Artist
    let (title_text, artist_text) = resolve_track_labels(smtc);
    let title_upper = title_text.to_uppercase();
    canvas.draw_glow_text_str(
        &canvas.fmt_title_15,
        &title_upper,
        pad,
        34.0,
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
        artist_text,
        pad,
        53.0,
        inner_w,
        15.0,
        TextAlign::Center,
        true,
        if minimal {
            rgba_f(222, 234, 250, 0.90)
        } else {
            COL_TEXT_MUTED
        },
        true,
    );

    // 3. Delicate centered Prev / Play-Pause / Next icons with soft circular hover halos
    if cfg.show_controls {
        let cy = h_dip - 21.0;
        let cx_play = w_dip * 0.5;
        let cx_prev = cx_play - 36.0;
        let cx_next = cx_play + 36.0;
        let specs = [
            (cx_prev, cy, 11.5f32, DesktopMediaAction::Prev, false),
            (cx_play, cy, 13.0f32, DesktopMediaAction::PlayPause, true),
            (cx_next, cy, 11.5f32, DesktopMediaAction::Next, false),
        ];

        for (cx, cy, r, action, is_play) in specs {
            let zone_idx = zones.len();
            let hov = hovered_zone == Some(zone_idx);
            let ell = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            if hov {
                if let Ok(fb) = canvas.solid_brush(with_alpha(palette.glow, 0.28)) {
                    unsafe {
                        canvas.dc_rt.FillEllipse(&ell, &fb);
                    }
                }
                if let Ok(bb) = canvas.solid_brush(with_alpha(palette.secondary, 0.72)) {
                    unsafe {
                        canvas.dc_rt.DrawEllipse(&ell, &bb, 1.1, None);
                    }
                }
            } else if is_play {
                if let Ok(fb) = canvas.solid_brush(rgba_f(255, 255, 255, 0.10)) {
                    unsafe {
                        canvas.dc_rt.FillEllipse(&ell, &fb);
                    }
                }
                if let Ok(bb) = canvas.solid_brush(with_alpha(palette.secondary, 0.36)) {
                    unsafe {
                        canvas.dc_rt.DrawEllipse(&ell, &bb, 1.0, None);
                    }
                }
            }

            let icon_col = if hov || is_play {
                rgba_f(255, 255, 255, 0.98)
            } else {
                rgba_f(230, 238, 252, 0.88)
            };
            match action {
                DesktopMediaAction::Prev => canvas.draw_prev(cx, cy, 4.2, icon_col),
                DesktopMediaAction::Next => canvas.draw_next(cx, cy, 4.2, icon_col),
                DesktopMediaAction::PlayPause => {
                    if smtc.is_playing {
                        canvas.draw_pause(cx, cy, 4.8, icon_col);
                    } else {
                        canvas.draw_play(cx + 0.6, cy, 5.0, icon_col);
                    }
                }
            }

            let rect = D2D_RECT_F {
                left: cx - r,
                top: cy - r,
                right: cx + r,
                bottom: cy + r,
            };
            let (x, y, w, h) = dip_rect_to_phys(rect, dpi, inst.scale);
            zones.push(WidgetHitZone {
                x,
                y,
                w,
                h,
                action: WidgetActionKind::Media(action),
            });
        }
    }

    zones
}

#[allow(clippy::too_many_arguments)]
fn draw_transport_buttons(
    canvas: &DesktopD2dCanvas,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    is_playing: bool,
    dpi: u32,
    minimal: bool,
    hovered_zone: Option<usize>,
    specs: [(f32, f32, f32, DesktopMediaAction, bool); 3],
    zones: &mut Vec<WidgetHitZone>,
) {
    for (cx, cy, r, action, accent) in specs {
        let zone_idx = zones.len();
        let hov = hovered_zone == Some(zone_idx);
        canvas.draw_circle_button(cx, cy, r, hov, accent, palette, minimal);
        let icon_col = if accent || hov {
            COL_TEXT_PRIMARY
        } else {
            rgba_f(220, 232, 248, 0.92)
        };
        let icon_scale = (r / 12.5).clamp(0.75, 1.15);
        match action {
            DesktopMediaAction::Prev => canvas.draw_prev(cx, cy, 4.4 * icon_scale, icon_col),
            DesktopMediaAction::Next => canvas.draw_next(cx, cy, 4.4 * icon_scale, icon_col),
            DesktopMediaAction::PlayPause => {
                if is_playing {
                    canvas.draw_pause(cx, cy, 4.8 * icon_scale, icon_col);
                } else {
                    canvas.draw_play(cx + 0.5, cy, 5.0 * icon_scale, icon_col);
                }
            }
        }
        let rect = D2D_RECT_F {
            left: cx - r,
            top: cy - r,
            right: cx + r,
            bottom: cy + r,
        };
        let (x, y, w, h) = dip_rect_to_phys(rect, dpi, inst.scale);
        zones.push(WidgetHitZone {
            x,
            y,
            w,
            h,
            action: WidgetActionKind::Media(action),
        });
    }
}

fn draw_spinning_vinyl_disc(
    canvas: &DesktopD2dCanvas,
    cx: f32,
    cy: f32,
    r: f32,
    angle: f32,
    palette: &WidgetPalette,
) {
    let disc = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: r,
        radiusY: r,
    };
    if let Ok(bg) = canvas.radial_gradient(
        Vector2::new(cx, cy),
        r,
        r,
        rgba_f(28, 32, 42, 0.98),
        rgba_f(9, 11, 16, 0.99),
    ) {
        unsafe {
            canvas.dc_rt.FillEllipse(&disc, &bg);
        }
    }

    // Concentric micro-grooves
    if let Ok(groove) = canvas.solid_brush(rgba_f(255, 255, 255, 0.08)) {
        unsafe {
            for frac in [0.92f32, 0.78, 0.64, 0.50] {
                let g = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: r * frac,
                    radiusY: r * frac,
                };
                canvas.dc_rt.DrawEllipse(&g, &groove, 0.7, None);
            }
        }
    }

    // Rotating dual-lobe specular light sheen arcs
    canvas.draw_arc(
        cx,
        cy,
        r * 0.74,
        angle,
        angle + 0.85,
        2.2,
        rgba_f(255, 255, 255, 0.22),
    );
    canvas.draw_arc(
        cx,
        cy,
        r * 0.74,
        angle + PI,
        angle + PI + 0.85,
        2.2,
        with_alpha(palette.secondary, 0.26),
    );

    // Outer subtle rim
    if let Ok(rim) = canvas.solid_brush(with_alpha(palette.secondary, 0.30)) {
        unsafe {
            canvas.dc_rt.DrawEllipse(&disc, &rim, 1.0, None);
        }
    }

    // Accent center record label
    let label_r = r * 0.34;
    let label = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: label_r,
        radiusY: label_r,
    };
    if let Ok(lg) =
        canvas.vertical_gradient(cy - label_r, cy + label_r, palette.secondary, palette.primary)
    {
        unsafe {
            canvas.dc_rt.FillEllipse(&label, &lg);
        }
    }

    // Rotating index dot on the label so spin is clearly legible
    let dot_r = label_r * 0.58;
    let idx_dot = D2D1_ELLIPSE {
        point: Vector2::new(cx + dot_r * angle.cos(), cy + dot_r * angle.sin()),
        radiusX: 1.5,
        radiusY: 1.5,
    };
    if let Ok(db) = canvas.solid_brush(rgba_f(255, 255, 255, 0.88)) {
        unsafe {
            canvas.dc_rt.FillEllipse(&idx_dot, &db);
        }
    }

    // Spindle hole
    let hole = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: 2.2,
        radiusY: 2.2,
    };
    if let Ok(hb) = canvas.solid_brush(rgba_f(8, 10, 16, 1.0)) {
        unsafe {
            canvas.dc_rt.FillEllipse(&hole, &hb);
        }
    }
}

fn draw_fallback_sleeve(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let rr = windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
        rect,
        radiusX: 9.0,
        radiusY: 9.0,
    };
    if let Ok(grad) = canvas.vertical_gradient(
        rect.top,
        rect.bottom,
        with_alpha(palette.primary, 0.42),
        rgba_f(11, 16, 28, 0.96),
    ) {
        unsafe {
            canvas.dc_rt.FillRoundedRectangle(&rr, &grad);
        }
    }
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    canvas.draw_aura_diamond(cx, cy, 11.0, palette, minimal);
}

fn draw_fallback_vinyl(
    canvas: &DesktopD2dCanvas,
    rect: D2D_RECT_F,
    palette: &WidgetPalette,
    minimal: bool,
) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let r = (rect.right - rect.left) * 0.48;

    let disc = D2D1_ELLIPSE {
        point: Vector2::new(cx, cy),
        radiusX: r,
        radiusY: r,
    };
    if let Ok(grad) = canvas.vertical_gradient(
        rect.top,
        rect.bottom,
        rgba_f(22, 33, 56, if minimal { 0.80 } else { 0.95 }),
        rgba_f(10, 15, 28, if minimal { 0.80 } else { 0.98 }),
    ) {
        unsafe {
            canvas.dc_rt.FillEllipse(&disc, &grad);
        }
    }
    if let Ok(ring) = canvas.solid_brush(with_alpha(palette.secondary, 0.28)) {
        unsafe {
            canvas.dc_rt.DrawEllipse(&disc, &ring, 1.2, None);
            let groove = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r * 0.68,
                radiusY: r * 0.68,
            };
            canvas.dc_rt.DrawEllipse(&groove, &ring, 0.8, None);
        }
    }
    canvas.draw_aura_diamond(cx, cy, (r * 0.34).clamp(6.0, 10.0), palette, minimal);
}

fn format_mm_ss(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    let mins = s / 60;
    let rem = s % 60;
    format!("{mins:02}:{rem:02}")
}
