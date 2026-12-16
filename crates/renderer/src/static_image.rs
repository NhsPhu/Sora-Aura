//! Zero-CPU-retention static image renderer (`StaticImageBackend`) with automatic oversized
//! image downscaling, alignment (`Cover`/`Contain`/`Stretch`/`Center`), multi-monitor Span
//! `uv_rect` slicing, color grading, and `0 FPS` idle sleep (`architecture.md` §2 & §4.2).

use std::path::PathBuf;

use image::imageops::FilterType;
use rwe_core::{Alignment, GpuPreference, PlaybackOverride};
use tracing::debug;

use crate::backend::{FrameContext, MonitorBackend, RenderOutcome, RendererError};
use crate::d3d11_surface::D3D11Surface;

/// Draw rectangle in virtual canvas pixels computed from source dimensions, viewport dimensions,
/// `uv_rect` span slice, and [`Alignment`] + pan offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawRect {
    pub canvas_w: f32,
    pub canvas_h: f32,
    pub draw_x: f32,
    pub draw_y: f32,
    pub draw_w: f32,
    pub draw_h: f32,
}

/// Computes virtual canvas dimensions and image placement rectangle for `alignment`, pan offsets
/// `position_x`/`position_y` (`-1.0..=1.0`), and Span `uv_rect` (`[u0, v0, u1, v1]`).
#[allow(clippy::too_many_arguments)]
pub fn compute_draw_rect(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    alignment: Alignment,
    position_x: f32,
    position_y: f32,
    uv_rect: [f32; 4],
) -> DrawRect {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let dw = dst_w.max(1) as f32;
    let dh = dst_h.max(1) as f32;

    let span_w = (uv_rect[2] - uv_rect[0]).abs().max(1e-4);
    let span_h = (uv_rect[3] - uv_rect[1]).abs().max(1e-4);
    let canvas_w = dw / span_w;
    let canvas_h = dh / span_h;

    let px = position_x.clamp(-1.0, 1.0);
    let py = position_y.clamp(-1.0, 1.0);

    let (draw_w, draw_h) = match alignment {
        Alignment::Stretch => (canvas_w, canvas_h),
        Alignment::Cover => {
            let scale = (canvas_w / sw).max(canvas_h / sh);
            (sw * scale, sh * scale)
        }
        Alignment::Contain => {
            let scale = (canvas_w / sw).min(canvas_h / sh);
            (sw * scale, sh * scale)
        }
        Alignment::Center => (sw, sh),
    };

    let slack_x = canvas_w - draw_w;
    let slack_y = canvas_h - draw_h;
    let draw_x = slack_x * 0.5 * (1.0 + px);
    let draw_y = slack_y * 0.5 * (1.0 + py);

    DrawRect {
        canvas_w,
        canvas_h,
        draw_x,
        draw_y,
        draw_w,
        draw_h,
    }
}

/// Computes the target pre-downscale size for oversized source images before GPU upload.
///
/// Images larger than the scaled draw target are automatically downscaled to eliminate excess
/// RAM and aliasing while preserving exact aspect ratio and Span resolution.
pub fn compute_auto_downscale_size(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    alignment: Alignment,
    uv_rect: [f32; 4],
) -> (u32, u32) {
    let sw = src_w.max(1);
    let sh = src_h.max(1);
    if alignment == Alignment::Center {
        return (sw, sh);
    }

    let rect = compute_draw_rect(sw, sh, dst_w, dst_h, alignment, 0.0, 0.0, uv_rect);
    let target_w = (rect.draw_w.ceil() as u32).max(1);
    let target_h = (rect.draw_h.ceil() as u32).max(1);

    // Only shrink oversized images; never waste memory upscaling before bilinear sampling.
    if target_w < sw || target_h < sh {
        (target_w.min(sw), target_h.min(sh))
    } else {
        (sw, sh)
    }
}

/// Applies brightness, contrast, saturation, and hue rotation (Rodrigues rotation around luma
/// axis) to a single normalized `[0.0..=1.0]` RGB triplet.
#[inline]
pub fn grade_rgb(
    r: f32,
    g: f32,
    b: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    hue_deg: f32,
) -> [f32; 3] {
    // 1. Brightness
    let mut cr = r * brightness;
    let mut cg = g * brightness;
    let mut cb = b * brightness;

    // 2. Contrast around mid-grey 0.5
    cr = (cr - 0.5) * contrast + 0.5;
    cg = (cg - 0.5) * contrast + 0.5;
    cb = (cb - 0.5) * contrast + 0.5;

    // 3. Saturation (Rec.709 luminance)
    let luma = 0.2126 * cr + 0.7152 * cg + 0.0722 * cb;
    cr = luma + (cr - luma) * saturation;
    cg = luma + (cg - luma) * saturation;
    cb = luma + (cb - luma) * saturation;

    // 4. Hue rotation around unit axis k = (1, 1, 1) / sqrt(3)
    if hue_deg.abs() > 1e-4 {
        let rad = hue_deg.to_radians();
        let cos_a = rad.cos();
        let sin_a = rad.sin();
        let inv_sqrt3 = 0.577_350_26_f32;
        let k_dot_v = (cr + cg + cb) * inv_sqrt3;
        let one_minus_cos = 1.0 - cos_a;

        let cross_r = inv_sqrt3 * (cb - cg);
        let cross_g = inv_sqrt3 * (cr - cb);
        let cross_b = inv_sqrt3 * (cg - cr);

        // Rodrigues' rotation formula: v' = v*cos(a) + (k x v)*sin(a) + k*(k.v)*(1 - cos(a))
        // matches R -> G -> B positive rotation (+120 deg rotates red to green).
        let nr = cr * cos_a + cross_r * sin_a + inv_sqrt3 * k_dot_v * one_minus_cos;
        let ng = cg * cos_a + cross_g * sin_a + inv_sqrt3 * k_dot_v * one_minus_cos;
        let nb = cb * cos_a + cross_b * sin_a + inv_sqrt3 * k_dot_v * one_minus_cos;
        cr = nr;
        cg = ng;
        cb = nb;
    }

    [cr.clamp(0.0, 1.0), cg.clamp(0.0, 1.0), cb.clamp(0.0, 1.0)]
}

#[inline]
fn is_identity_grade(ov: &PlaybackOverride) -> bool {
    (ov.brightness - 1.0).abs() < 1e-4
        && (ov.contrast - 1.0).abs() < 1e-4
        && (ov.saturation - 1.0).abs() < 1e-4
        && ov.hue_deg.abs() < 1e-4
}

/// Composes a tightly packed RGBA8 source image (`src_w × src_h`) into an exact `dst_w × dst_h`
/// BGRA8 output buffer with alignment, Span `uv_rect`, auto-downscaling, and color grading.
pub fn compose_rgba_to_bgra(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    ov: &PlaybackOverride,
    uv_rect: [f32; 4],
) -> Vec<u8> {
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let mut out = vec![0u8; (dw as usize) * (dh as usize) * 4];
    compose_rgba_to_bgra_into(src_rgba, src_w, src_h, dw, dh, ov, uv_rect, &mut out);
    out
}

/// In-place variant of [`compose_rgba_to_bgra`] writing into a caller-provided `dst_w * dst_h * 4`
/// BGRA8 buffer (reusable across animation frames to avoid reallocations).
#[allow(clippy::too_many_arguments)]
pub fn compose_rgba_to_bgra_into(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    ov: &PlaybackOverride,
    uv_rect: [f32; 4],
    dst_bgra: &mut [u8],
) {
    let dw = dst_w.max(1);
    let dh = dst_h.max(1);
    let sw = src_w.max(1);
    let sh = src_h.max(1);

    if src_rgba.len() < (sw as usize) * (sh as usize) * 4
        || dst_bgra.len() < (dw as usize) * (dh as usize) * 4
    {
        return;
    }

    // Auto-downscale oversized inputs when shrinking significantly (> 1.5x) for crisp anti-aliasing.
    let (down_w, down_h) = compute_auto_downscale_size(sw, sh, dw, dh, ov.alignment, uv_rect);
    let downscaled_buf;
    let (sample_src, sample_w, sample_h): (&[u8], u32, u32) =
        if down_w.saturating_mul(3) < sw.saturating_mul(2)
            || down_h.saturating_mul(3) < sh.saturating_mul(2)
        {
            if let Some(img) = image::RgbaImage::from_raw(sw, sh, src_rgba.to_vec()) {
                let resized = image::imageops::resize(&img, down_w, down_h, FilterType::Triangle);
                downscaled_buf = resized.into_raw();
                (&downscaled_buf, down_w, down_h)
            } else {
                (src_rgba, sw, sh)
            }
        } else {
            (src_rgba, sw, sh)
        };

    let draw = compute_draw_rect(
        sw,
        sh,
        dw,
        dh,
        ov.alignment,
        ov.position_x,
        ov.position_y,
        uv_rect,
    );

    let identity_grade = is_identity_grade(ov);
    let u0 = uv_rect[0];
    let v0 = uv_rect[1];
    let du = uv_rect[2] - uv_rect[0];
    let dv = uv_rect[3] - uv_rect[1];

    let sample_wf = sample_w as f32;
    let sample_hf = sample_h as f32;
    let max_sx = (sample_w - 1) as i32;
    let max_sy = (sample_h - 1) as i32;
    let stride = sample_w as usize * 4;

    let inv_dw = 1.0 / (dw as f32);
    let inv_dh = 1.0 / (dh as f32);
    let inv_draw_w = 1.0 / draw.draw_w.max(1e-5);
    let inv_draw_h = 1.0 / draw.draw_h.max(1e-5);

    for y in 0..dh {
        let cv = v0 + ((y as f32 + 0.5) * inv_dh) * dv;
        let cy = cv * draw.canvas_h;
        let sv = (cy - draw.draw_y) * inv_draw_h;

        let row_out = (y as usize) * (dw as usize) * 4;
        if !(0.0..1.0).contains(&sv) {
            // Pure black opaque OLED-friendly letterbox row
            for x in 0..dw as usize {
                let o = row_out + x * 4;
                dst_bgra[o] = 0;
                dst_bgra[o + 1] = 0;
                dst_bgra[o + 2] = 0;
                dst_bgra[o + 3] = 255;
            }
            continue;
        }

        let fy = (sv * sample_hf - 0.5).clamp(0.0, max_sy as f32);
        let y0 = fy.floor() as i32;
        let y1 = (y0 + 1).min(max_sy);
        let wy = fy - (y0 as f32);
        let inv_wy = 1.0 - wy;
        let row0 = (y0 as usize) * stride;
        let row1 = (y1 as usize) * stride;

        for x in 0..dw {
            let cu = u0 + ((x as f32 + 0.5) * inv_dw) * du;
            let cx = cu * draw.canvas_w;
            let su = (cx - draw.draw_x) * inv_draw_w;
            let o = row_out + (x as usize) * 4;

            if !(0.0..1.0).contains(&su) {
                dst_bgra[o] = 0;
                dst_bgra[o + 1] = 0;
                dst_bgra[o + 2] = 0;
                dst_bgra[o + 3] = 255;
                continue;
            }

            let fx = (su * sample_wf - 0.5).clamp(0.0, max_sx as f32);
            let x0 = fx.floor() as i32;
            let x1 = (x0 + 1).min(max_sx);
            let wx = fx - (x0 as f32);
            let inv_wx = 1.0 - wx;

            let i00 = row0 + (x0 as usize) * 4;
            let i10 = row0 + (x1 as usize) * 4;
            let i01 = row1 + (x0 as usize) * 4;
            let i11 = row1 + (x1 as usize) * 4;

            let w00 = inv_wx * inv_wy;
            let w10 = wx * inv_wy;
            let w01 = inv_wx * wy;
            let w11 = wx * wy;

            let rf = (sample_src[i00] as f32 * w00
                + sample_src[i10] as f32 * w10
                + sample_src[i01] as f32 * w01
                + sample_src[i11] as f32 * w11)
                * (1.0 / 255.0);
            let gf = (sample_src[i00 + 1] as f32 * w00
                + sample_src[i10 + 1] as f32 * w10
                + sample_src[i01 + 1] as f32 * w01
                + sample_src[i11 + 1] as f32 * w11)
                * (1.0 / 255.0);
            let bf = (sample_src[i00 + 2] as f32 * w00
                + sample_src[i10 + 2] as f32 * w10
                + sample_src[i01 + 2] as f32 * w01
                + sample_src[i11 + 2] as f32 * w11)
                * (1.0 / 255.0);

            let [r, g, b] = if identity_grade {
                [rf, gf, bf]
            } else {
                grade_rgb(
                    rf,
                    gf,
                    bf,
                    ov.brightness,
                    ov.contrast,
                    ov.saturation,
                    ov.hue_deg,
                )
            };

            dst_bgra[o] = (b * 255.0 + 0.5) as u8;
            dst_bgra[o + 1] = (g * 255.0 + 0.5) as u8;
            dst_bgra[o + 2] = (r * 255.0 + 0.5) as u8;
            dst_bgra[o + 3] = 255;
        }
    }
}

/// Decodes a static image file and produces an auto-downscaled `dst_w × dst_h` BGRA8 frame,
/// dropping the decoded source image immediately before returning.
pub fn decode_and_compose_static_file(
    path: &std::path::Path,
    dst_w: u32,
    dst_h: u32,
    ov: &PlaybackOverride,
    uv_rect: [f32; 4],
) -> Result<Vec<u8>, RendererError> {
    let reader = image::ImageReader::open(path)?
        .with_guessed_format()
        .map_err(|e| RendererError::MediaDecode(format!("guess image format failed: {e}")))?;
    let dyn_img = reader
        .decode()
        .map_err(|e| RendererError::MediaDecode(format!("decode static image failed: {e}")))?;

    let src_w = dyn_img.width();
    let src_h = dyn_img.height();
    let (down_w, down_h) =
        compute_auto_downscale_size(src_w, src_h, dst_w, dst_h, ov.alignment, uv_rect);

    // Pre-downscale oversized DynamicImage before converting to RGBA8 so peak CPU memory
    // stays minimal even for 4K/8K photos.
    let prepared = if down_w < src_w || down_h < src_h {
        debug!(
            src_w,
            src_h, down_w, down_h, "Auto-downscaling oversized static image to monitor viewport"
        );
        dyn_img.resize_exact(down_w, down_h, FilterType::Triangle)
    } else {
        dyn_img
    };

    let rgba = prepared.to_rgba8();
    let (rw, rh) = rgba.dimensions();
    let bgra = compose_rgba_to_bgra(rgba.as_raw(), rw, rh, dst_w, dst_h, ov, uv_rect);
    // `rgba` and `prepared` drop right here, keeping steady-state RAM minimal.
    Ok(bgra)
}

/// D3D11 static wallpaper backend: decodes & auto-downscales once, uploads 1 frame to GPU,
/// drops CPU pixel buffers immediately, and sleeps at `0 FPS` (`IdleNoRedraw`) until dirty.
pub struct StaticImageBackend {
    surface: Option<D3D11Surface>,
    path: PathBuf,
    width: u32,
    height: u32,
    override_cfg: PlaybackOverride,
    last_uv_rect: [f32; 4],
    dirty: bool,
    paused: bool,
    has_presented: bool,
}

impl StaticImageBackend {
    pub fn new(
        hwnd: isize,
        width: u32,
        height: u32,
        path: PathBuf,
        override_cfg: PlaybackOverride,
        gpu_pref: GpuPreference,
    ) -> Result<Self, RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        let surface = D3D11Surface::new(hwnd, w, h, gpu_pref, false)?;
        Ok(Self {
            surface: Some(surface),
            path,
            width: w,
            height: h,
            override_cfg: override_cfg.clamped(),
            last_uv_rect: [0.0, 0.0, 1.0, 1.0],
            dirty: true,
            paused: false,
            has_presented: false,
        })
    }
}

impl MonitorBackend for StaticImageBackend {
    fn backend_label(&self) -> &'static str {
        "Static D3D11"
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return Ok(());
        }
        if let Some(surface) = &mut self.surface {
            surface.resize(w, h)?;
        }
        self.width = w;
        self.height = h;
        self.dirty = true;
        Ok(())
    }

    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError> {
        let clamped = ov.clone().clamped();
        let visual_changed = clamped.alignment != self.override_cfg.alignment
            || (clamped.position_x - self.override_cfg.position_x).abs() > 1e-4
            || (clamped.position_y - self.override_cfg.position_y).abs() > 1e-4
            || (clamped.brightness - self.override_cfg.brightness).abs() > 1e-4
            || (clamped.contrast - self.override_cfg.contrast).abs() > 1e-4
            || (clamped.saturation - self.override_cfg.saturation).abs() > 1e-4
            || (clamped.hue_deg - self.override_cfg.hue_deg).abs() > 1e-4;
        self.override_cfg = clamped;
        if visual_changed {
            self.dirty = true;
        }
        Ok(())
    }

    fn apply_property(
        &mut self,
        _key: &str,
        _value: &serde_json::Value,
    ) -> Result<(), RendererError> {
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), RendererError> {
        self.paused = paused;
        Ok(())
    }

    fn tick_and_present(&mut self, ctx: &FrameContext) -> Result<RenderOutcome, RendererError> {
        if self.paused {
            return Ok(RenderOutcome::IdleNoRedraw);
        }

        if (ctx.uv_rect[0] - self.last_uv_rect[0]).abs() > 1e-5
            || (ctx.uv_rect[1] - self.last_uv_rect[1]).abs() > 1e-5
            || (ctx.uv_rect[2] - self.last_uv_rect[2]).abs() > 1e-5
            || (ctx.uv_rect[3] - self.last_uv_rect[3]).abs() > 1e-5
        {
            self.last_uv_rect = ctx.uv_rect;
            self.dirty = true;
        }

        if !self.dirty && self.has_presented {
            return Ok(RenderOutcome::IdleNoRedraw);
        }

        let Some(surface) = self.surface.as_mut() else {
            return Ok(RenderOutcome::IdleNoRedraw);
        };

        let bgra = decode_and_compose_static_file(
            &self.path,
            self.width,
            self.height,
            &self.override_cfg,
            self.last_uv_rect,
        )?;
        let outcome = surface.upload_and_present_bgra(&bgra, self.width, self.height, 1)?;
        // Drop CPU frame buffer immediately after GPU upload to keep RAM < 22 MB.
        drop(bgra);

        if outcome == RenderOutcome::Presented {
            self.dirty = false;
            self.has_presented = true;
        }
        Ok(outcome)
    }

    fn stop_and_free_memory(mut self: Box<Self>) {
        self.surface = None;
    }

    fn vram_usage_bytes(&self) -> u64 {
        self.surface
            .as_ref()
            .map(D3D11Surface::query_adapter_vram_bytes)
            .unwrap_or(0)
    }
}
