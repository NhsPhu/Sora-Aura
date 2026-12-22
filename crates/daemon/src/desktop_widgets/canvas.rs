//! Shared native Direct2D + DirectWrite rendering primitives for the 7 Sora Aura Desktop Widgets.
//!
//! Design standard:
//! - Palette: Obsidian Glass (`#0A0E17` -> `#111827`), Ice Cyan specular sheen (`#8CE7FF`),
//!   Electric Blue accent (`#296CFF -> #8CE7FF`), high-contrast text (`#F1F5FF`), muted labels
//!   (`#9BA4B8`), semantic thresholds (`#7BD0FF`, `#FBBF24`, `#FF716C`, `#4ADE80`).
//! - Typography: `Segoe UI Variable Text` (fallback `Segoe UI`) + OpenType `tnum` tabular figures
//!   + `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` on premultiplied 32-bit BGRA DIB -> `UpdateLayeredWindow`.
//! - Zero emojis: all icons are anti-aliased Direct2D vector geometry.

use std::ffi::c_void;
use std::mem::size_of;

use rwe_win_desktop::WeatherIconKind;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Brush, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry, ID2D1LinearGradientBrush,
    ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_HEAVY, DWRITE_FONT_WEIGHT_LIGHT, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    IDWriteTextLayout, IDWriteTypography,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
};
use windows_core::{BOOL, Interface, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::theme::{WidgetPalette, with_alpha};

// ============================================================================
// Sora Aura Palette Helpers
// ============================================================================

#[inline]
pub const fn rgba_f(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a,
    }
}

pub const COL_TEXT_PRIMARY: D2D1_COLOR_F = rgba_f(241, 245, 255, 1.0); // #F1F5FF
pub const COL_TEXT_MUTED: D2D1_COLOR_F = rgba_f(155, 164, 184, 1.0); // #9BA4B8
pub const COL_TEXT_SUBTLE: D2D1_COLOR_F = rgba_f(122, 134, 158, 0.92);
pub const COL_ICE_CYAN: D2D1_COLOR_F = rgba_f(140, 231, 255, 1.0); // #8CE7FF
pub const COL_HOVER_CYAN: D2D1_COLOR_F = rgba_f(45, 183, 242, 1.0); // #2DB7F2
pub const COL_NORMAL_BLUE: D2D1_COLOR_F = rgba_f(123, 208, 255, 1.0); // #7BD0FF
pub const COL_WARN_AMBER: D2D1_COLOR_F = rgba_f(251, 191, 36, 1.0); // #FBBF24
pub const COL_CRIT_CORAL: D2D1_COLOR_F = rgba_f(255, 113, 108, 1.0); // #FF716C
pub const COL_GOOD_GREEN: D2D1_COLOR_F = rgba_f(74, 222, 128, 1.0); // #4ADE80
pub const COL_SUN_GOLD: D2D1_COLOR_F = rgba_f(253, 224, 71, 1.0); // #FDE047
pub const COL_MOON_SILVER: D2D1_COLOR_F = rgba_f(191, 219, 254, 1.0); // #BFDBFE

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Leading,
    Center,
    Trailing,
}

impl TextAlign {
    const fn to_dwrite(self) -> DWRITE_TEXT_ALIGNMENT {
        match self {
            Self::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
            Self::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Self::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
        }
    }
}

// ============================================================================
// Reusable 32-Bit Premultiplied Top-Down BGRA DIB Surface
// ============================================================================

/// Owned 32-bit top-down BGRA `CreateDIBSection` surface bound to Direct2D and `UpdateLayeredWindow`.
/// Dropped immediately when a widget is disabled (`0 B` RAM when off).
pub struct WidgetDib {
    pub width: i32,
    pub height: i32,
    pub dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
}

impl WidgetDib {
    pub fn new(width: i32, height: i32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.0.is_null() {
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| {
                    let _ = DeleteDC(dc);
                    format!("CreateDIBSection({w}x{h}) failed: {e}")
                })?;
            if bitmap.0.is_null() || bits.is_null() {
                let _ = DeleteDC(dc);
                return Err(format!("CreateDIBSection({w}x{h}) returned null"));
            }
            let old_obj = SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(Self {
                width: w,
                height: h,
                dc,
                bitmap,
                old_obj,
                bits: bits.cast::<u8>(),
            })
        }
    }

    pub fn ensure_size(&mut self, width: i32, height: i32) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        if self.width == w && self.height == h {
            return Ok(());
        }
        *self = Self::new(w, h)?;
        Ok(())
    }

    /// Returns the raw premultiplied BGRA8 pixel buffer (`width * height * 4` bytes).
    #[allow(dead_code)]
    pub fn pixels(&self) -> &[u8] {
        let len = (self.width.max(0) as usize) * (self.height.max(0) as usize) * 4;
        if len == 0 || self.bits.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }
}

impl Drop for WidgetDib {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.0.is_null() {
                if !self.old_obj.0.is_null() {
                    let _ = SelectObject(self.dc, self.old_obj);
                }
                if !self.bitmap.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

// ============================================================================
// Shared Direct2D + DirectWrite Canvas
// ============================================================================

pub struct DesktopD2dCanvas {
    pub d2d_factory: ID2D1Factory,
    pub dc_rt: ID2D1DCRenderTarget,
    pub dwrite: IDWriteFactory,
    pub tabular_typo: IDWriteTypography,
    pub round_stroke: ID2D1StrokeStyle,
    pub fmt_hero_52: IDWriteTextFormat,
    pub fmt_hero_40: IDWriteTextFormat,
    pub fmt_hero_36: IDWriteTextFormat,
    pub fmt_hero_26: IDWriteTextFormat,
    pub fmt_title_15: IDWriteTextFormat,
    pub fmt_body_12: IDWriteTextFormat,
    pub fmt_small_10_5: IDWriteTextFormat,
    pub fmt_label_9_5: IDWriteTextFormat,
    pub fmt_mono_11: IDWriteTextFormat,
    pub fmt_poster_74: IDWriteTextFormat,
    pub fmt_poster_56: IDWriteTextFormat,
    #[allow(dead_code)]
    pub fmt_poster_20: IDWriteTextFormat,
    pub fmt_script_26: IDWriteTextFormat,
    pub fmt_wide_22: IDWriteTextFormat,
    pub fmt_quote_11: IDWriteTextFormat,
}

impl DesktopD2dCanvas {
    pub fn create() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let dc_rt = d2d_factory
                .CreateDCRenderTarget(&rt_props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 4.0,
                ..Default::default()
            };
            let round_stroke = d2d_factory
                .CreateStrokeStyle(&stroke_props, None)
                .map_err(|e| format!("CreateStrokeStyle failed: {e}"))?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let tabular_typo = dwrite
                .CreateTypography()
                .map_err(|e| format!("CreateTypography failed: {e}"))?;
            tabular_typo
                .AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })
                .map_err(|e| format!("AddFontFeature(tnum) failed: {e}"))?;

            let font_family = if system_has_font(&dwrite, w!("Segoe UI Variable Text")) {
                w!("Segoe UI Variable Text")
            } else {
                w!("Segoe UI")
            };
            let mono_family = if system_has_font(&dwrite, w!("Cascadia Mono")) {
                w!("Cascadia Mono")
            } else {
                w!("Consolas")
            };
            let display_family = if system_has_font(&dwrite, w!("Segoe UI Variable Display")) {
                w!("Segoe UI Variable Display")
            } else {
                w!("Segoe UI")
            };
            let poster_family = if system_has_font(&dwrite, w!("Bahnschrift")) {
                w!("Bahnschrift")
            } else {
                display_family
            };
            let script_family = if system_has_font(&dwrite, w!("Segoe Script")) {
                w!("Segoe Script")
            } else if system_has_font(&dwrite, w!("Georgia")) {
                w!("Georgia")
            } else {
                w!("Segoe UI")
            };
            let quote_family = if system_has_font(&dwrite, w!("Georgia")) {
                w!("Georgia")
            } else {
                w!("Segoe UI")
            };

            let fmt_hero_52 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_BOLD, 50.0)?;
            let fmt_hero_40 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_BOLD, 38.0)?;
            let fmt_hero_36 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 36.0)?;
            let fmt_hero_26 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 26.0)?;
            let fmt_title_15 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.5)?;
            let fmt_body_12 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_MEDIUM, 12.0)?;
            let fmt_small_10_5 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_REGULAR, 10.5)?;
            let fmt_label_9_5 =
                create_text_format(&dwrite, font_family, DWRITE_FONT_WEIGHT_BOLD, 9.5)?;
            let fmt_mono_11 =
                create_text_format(&dwrite, mono_family, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.0)?;
            let fmt_poster_74 = create_text_format_styled(
                &dwrite,
                poster_family,
                DWRITE_FONT_WEIGHT_HEAVY,
                DWRITE_FONT_STYLE_NORMAL,
                74.0,
            )?;
            let fmt_poster_56 = create_text_format_styled(
                &dwrite,
                poster_family,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                56.0,
            )?;
            let fmt_poster_20 = create_text_format_styled(
                &dwrite,
                display_family,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                20.0,
            )?;
            let fmt_script_26 = create_text_format_styled(
                &dwrite,
                script_family,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_ITALIC,
                26.0,
            )?;
            let fmt_wide_22 = create_text_format_styled(
                &dwrite,
                display_family,
                DWRITE_FONT_WEIGHT_LIGHT,
                DWRITE_FONT_STYLE_NORMAL,
                22.0,
            )?;
            let fmt_quote_11 = create_text_format_styled(
                &dwrite,
                quote_family,
                DWRITE_FONT_WEIGHT_REGULAR,
                DWRITE_FONT_STYLE_ITALIC,
                11.0,
            )?;

            Ok(Self {
                d2d_factory,
                dc_rt,
                dwrite,
                tabular_typo,
                round_stroke,
                fmt_hero_52,
                fmt_hero_40,
                fmt_hero_36,
                fmt_hero_26,
                fmt_title_15,
                fmt_body_12,
                fmt_small_10_5,
                fmt_label_9_5,
                fmt_mono_11,
                fmt_poster_74,
                fmt_poster_56,
                fmt_poster_20,
                fmt_script_26,
                fmt_wide_22,
                fmt_quote_11,
            })
        }
    }

    /// Binds `dib` to the shared Direct2D render target at effective `dpi * scale`, clears to
    /// transparent premultiplied alpha, and configures grayscale text anti-aliasing.
    pub fn begin_frame(&self, dib: &WidgetDib, dpi: u32, scale: f32) -> Result<(f32, f32), String> {
        let subrect = RECT {
            left: 0,
            top: 0,
            right: dib.width,
            bottom: dib.height,
        };
        let eff_dpi = (dpi.max(96) as f32) * scale.clamp(0.75, 1.50);
        let w_dip = dib.width as f32 * 96.0 / eff_dpi;
        let h_dip = dib.height as f32 * 96.0 / eff_dpi;

        unsafe {
            self.dc_rt
                .BindDC(dib.dc, &subrect)
                .map_err(|e| format!("BindDC failed: {e}"))?;
            self.dc_rt.SetDpi(eff_dpi, eff_dpi);
            self.dc_rt.BeginDraw();
            self.dc_rt.SetTransform(&Matrix3x2::identity());
            self.dc_rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.dc_rt
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.dc_rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        Ok((w_dip, h_dip))
    }

    pub fn end_frame(&self) -> Result<(), String> {
        unsafe {
            self.dc_rt
                .EndDraw(None, None)
                .map_err(|e| format!("EndDraw failed: {e}"))
        }
    }

    // ========================================================================
    // Brushes & Geometry Builders
    // ========================================================================

    pub fn solid_brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
        unsafe {
            self.dc_rt
                .CreateSolidColorBrush(&color, None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))
        }
    }

    pub fn vertical_gradient(
        &self,
        y0: f32,
        y1: f32,
        top: D2D1_COLOR_F,
        bottom: D2D1_COLOR_F,
    ) -> Result<ID2D1LinearGradientBrush, String> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom,
            },
        ];
        unsafe {
            let stop_coll = self
                .dc_rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .map_err(|e| format!("CreateGradientStopCollection failed: {e}"))?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(0.0, y0),
                endPoint: Vector2::new(0.0, y1),
            };
            self.dc_rt
                .CreateLinearGradientBrush(&props, None, &stop_coll)
                .map_err(|e| format!("CreateLinearGradientBrush failed: {e}"))
        }
    }

    pub fn horizontal_gradient(
        &self,
        x0: f32,
        x1: f32,
        left: D2D1_COLOR_F,
        right: D2D1_COLOR_F,
    ) -> Result<ID2D1LinearGradientBrush, String> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: left,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: right,
            },
        ];
        unsafe {
            let stop_coll = self
                .dc_rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .map_err(|e| format!("CreateGradientStopCollection failed: {e}"))?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2::new(x0, 0.0),
                endPoint: Vector2::new(x1, 0.0),
            };
            self.dc_rt
                .CreateLinearGradientBrush(&props, None, &stop_coll)
                .map_err(|e| format!("CreateLinearGradientBrush failed: {e}"))
        }
    }

    pub fn linear_gradient_stops(
        &self,
        start: Vector2,
        end: Vector2,
        stops: &[D2D1_GRADIENT_STOP],
    ) -> Result<ID2D1LinearGradientBrush, String> {
        unsafe {
            let stop_coll = self
                .dc_rt
                .CreateGradientStopCollection(stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .map_err(|e| format!("CreateGradientStopCollection failed: {e}"))?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: start,
                endPoint: end,
            };
            self.dc_rt
                .CreateLinearGradientBrush(&props, None, &stop_coll)
                .map_err(|e| format!("CreateLinearGradientBrush failed: {e}"))
        }
    }

    pub fn radial_gradient(
        &self,
        center: Vector2,
        radius_x: f32,
        radius_y: f32,
        inner: D2D1_COLOR_F,
        outer: D2D1_COLOR_F,
    ) -> Result<ID2D1RadialGradientBrush, String> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: inner,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: outer,
            },
        ];
        unsafe {
            let stop_coll = self
                .dc_rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .map_err(|e| format!("CreateGradientStopCollection failed: {e}"))?;
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center,
                gradientOriginOffset: Vector2::new(0.0, 0.0),
                radiusX: radius_x.max(1.0),
                radiusY: radius_y.max(1.0),
            };
            self.dc_rt
                .CreateRadialGradientBrush(&props, None, &stop_coll)
                .map_err(|e| format!("CreateRadialGradientBrush failed: {e}"))
        }
    }

    pub fn polygon_geometry(&self, pts: &[Vector2]) -> Result<ID2D1PathGeometry, String> {
        unsafe {
            let geom = self
                .d2d_factory
                .CreatePathGeometry()
                .map_err(|e| format!("CreatePathGeometry failed: {e}"))?;
            let sink = geom.Open().map_err(|e| format!("PathGeometry::Open: {e}"))?;
            if let Some((&first, rest)) = pts.split_first() {
                sink.BeginFigure(first, D2D1_FIGURE_BEGIN_FILLED);
                for &p in rest {
                    sink.AddLine(p);
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()
                .map_err(|e| format!("GeometrySink::Close: {e}"))?;
            Ok(geom)
        }
    }

    pub fn create_text_layout(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        max_w: f32,
        max_h: f32,
        align: TextAlign,
        ellipsis: bool,
    ) -> Result<IDWriteTextLayout, String> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite
                .CreateTextLayout(&utf16, fmt, max_w.max(1.0), max_h.max(1.0))
                .map_err(|e| format!("CreateTextLayout failed: {e}"))?;
            let _ = layout.SetTextAlignment(align.to_dwrite());
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = layout.SetTypography(
                &self.tabular_typo,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: utf16.len() as u32,
                },
            );
            if ellipsis
                && let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(fmt)
            {
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = layout.SetTrimming(&trimming, &sign);
            }
            Ok(layout)
        }
    }

    // ========================================================================
    // Text, Dividers, Bars, Sparklines & Rounded Bitmaps
    // ========================================================================

    pub fn draw_text(
        &self,
        origin: Vector2,
        layout: &IDWriteTextLayout,
        color: D2D1_COLOR_F,
        minimal_shadow: bool,
    ) {
        unsafe {
            if minimal_shadow {
                if let Ok(s1) = self.solid_brush(rgba_f(0, 0, 0, 0.72)) {
                    self.dc_rt.DrawTextLayout(
                        Vector2::new(origin.x + 0.0, origin.y + 1.2),
                        layout,
                        &s1,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                if let Ok(s2) = self.solid_brush(rgba_f(0, 0, 0, 0.42)) {
                    self.dc_rt.DrawTextLayout(
                        Vector2::new(origin.x + 1.0, origin.y + 2.0),
                        layout,
                        &s2,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Ok(brush) = self.solid_brush(color) {
                self.dc_rt
                    .DrawTextLayout(origin, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_str(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        max_h: f32,
        align: TextAlign,
        ellipsis: bool,
        color: D2D1_COLOR_F,
        minimal_shadow: bool,
    ) {
        if let Ok(layout) = self.create_text_layout(fmt, text, max_w, max_h, align, ellipsis) {
            self.draw_text(Vector2::new(x, y), &layout, color, minimal_shadow);
        }
    }

    /// Draws centered text rotated by `angle_deg` around `(cx, cy)`, cleanly preserving and
    /// restoring the render target's current world transform.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rotated_text_str(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        angle_deg: f32,
        color: D2D1_COLOR_F,
        minimal_shadow: bool,
    ) {
        let Ok(layout) = self.create_text_layout(fmt, text, w, h, TextAlign::Center, false) else {
            return;
        };
        let origin = Vector2::new(cx - w * 0.5, cy - h * 0.5);
        unsafe {
            let mut prev = Matrix3x2::identity();
            self.dc_rt.GetTransform(&mut prev);
            let rot = matrix_rotation_deg(angle_deg, cx, cy);
            let combined = matrix_mul(rot, prev);
            self.dc_rt.SetTransform(&combined);
            self.draw_text(origin, &layout, color, minimal_shadow);
            self.dc_rt.SetTransform(&prev);
        }
    }

    /// Draws luminous editorial text with a soft accent halo (plus optional dark backing shadow
    /// in minimal mode) so white typography reads cleanly over bright or dark wallpapers.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glow_text_str(
        &self,
        fmt: &IDWriteTextFormat,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        max_h: f32,
        align: TextAlign,
        ellipsis: bool,
        primary_color: D2D1_COLOR_F,
        glow_color: D2D1_COLOR_F,
        minimal_shadow: bool,
    ) {
        let Ok(layout) = self.create_text_layout(fmt, text, max_w, max_h, align, ellipsis) else {
            return;
        };
        let origin = Vector2::new(x, y);
        unsafe {
            if minimal_shadow
                && let Ok(dark_halo) = self.solid_brush(rgba_f(4, 7, 15, 0.64))
            {
                for (dx, dy) in [(-0.9f32, 1.0f32), (0.9, 1.0), (0.0, 1.8)] {
                    self.dc_rt.DrawTextLayout(
                        Vector2::new(origin.x + dx, origin.y + dy),
                        &layout,
                        &dark_halo,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Ok(outer_glow) = self.solid_brush(with_alpha(glow_color, 0.22)) {
                for (dx, dy) in [(-1.5f32, 0.0f32), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)] {
                    self.dc_rt.DrawTextLayout(
                        Vector2::new(origin.x + dx, origin.y + dy),
                        &layout,
                        &outer_glow,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Ok(inner_glow) = self.solid_brush(with_alpha(glow_color, 0.34)) {
                for (dx, dy) in [(-0.7f32, -0.7f32), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7)] {
                    self.dc_rt.DrawTextLayout(
                        Vector2::new(origin.x + dx, origin.y + dy),
                        &layout,
                        &inner_glow,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Ok(primary_brush) = self.solid_brush(primary_color) {
                self.dc_rt.DrawTextLayout(
                    origin,
                    &layout,
                    &primary_brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        }
    }

    pub fn draw_divider(
        &self,
        x0: f32,
        y: f32,
        x1: f32,
        palette: &WidgetPalette,
        minimal: bool,
    ) {
        let col = if minimal {
            rgba_f(255, 255, 255, 0.20)
        } else {
            with_alpha(palette.secondary, 0.14)
        };
        if let Ok(b) = self.solid_brush(col) {
            let y_snap = y.floor() + 0.5;
            unsafe {
                self.dc_rt
                    .DrawLine(Vector2::new(x0, y_snap), Vector2::new(x1, y_snap), &b, 1.0, None);
            }
        }
    }

    pub fn draw_progress_bar(
        &self,
        rect: D2D_RECT_F,
        ratio: f32,
        start_col: D2D1_COLOR_F,
        end_col: D2D1_COLOR_F,
        minimal: bool,
    ) {
        let h = (rect.bottom - rect.top).max(1.0);
        let w = (rect.right - rect.left).max(1.0);
        let r = (h * 0.5).min(4.0);
        let track_col = if minimal {
            rgba_f(10, 14, 23, 0.55)
        } else {
            rgba_f(255, 255, 255, 0.10)
        };
        let track_rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: r,
            radiusY: r,
        };
        if let Ok(tb) = self.solid_brush(track_col) {
            unsafe {
                self.dc_rt.FillRoundedRectangle(&track_rr, &tb);
            }
        }

        let clamped = ratio.clamp(0.0, 1.0);
        if clamped <= 0.001 {
            return;
        }
        let fill_w = (w * clamped).max(h).min(w);
        let fill_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rect.left,
                top: rect.top,
                right: rect.left + fill_w,
                bottom: rect.bottom,
            },
            radiusX: r,
            radiusY: r,
        };
        if let Ok(grad) = self.horizontal_gradient(rect.left, rect.right, start_col, end_col) {
            unsafe {
                self.dc_rt.FillRoundedRectangle(&fill_rr, &grad);
            }
        }
    }

    pub fn draw_sparkline(
        &self,
        rect: D2D_RECT_F,
        samples: &[f32],
        max_val: f32,
        stroke_col: D2D1_COLOR_F,
        fill_top_col: D2D1_COLOR_F,
        fill_bot_col: D2D1_COLOR_F,
    ) {
        if samples.len() < 2 {
            return;
        }
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);
        let denom_y = max_val.max(1e-4);
        let step_x = w / ((samples.len() - 1) as f32);

        let points: Vec<Vector2> = samples
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let norm = (v / denom_y).clamp(0.0, 1.0);
                Vector2::new(rect.left + (i as f32) * step_x, rect.bottom - norm * (h - 2.0) - 1.0)
            })
            .collect();

        unsafe {
            // Area fill geometry
            if let Ok(area_geom) = self.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = area_geom.Open()
            {
                sink.BeginFigure(Vector2::new(rect.left, rect.bottom), D2D1_FIGURE_BEGIN_FILLED);
                for &pt in &points {
                    sink.AddLine(pt);
                }
                sink.AddLine(Vector2::new(rect.right, rect.bottom));
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok()
                    && let Ok(grad) =
                        self.vertical_gradient(rect.top, rect.bottom, fill_top_col, fill_bot_col)
                {
                    self.dc_rt.FillGeometry(&area_geom, &grad, None);
                }
            }

            // Crisp top polyline stroke
            if let Ok(line_geom) = self.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = line_geom.Open()
            {
                sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_HOLLOW);
                for &pt in &points[1..] {
                    sink.AddLine(pt);
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok()
                    && let Ok(stroke_brush) = self.solid_brush(stroke_col)
                {
                    self.dc_rt
                        .DrawGeometry(&line_geom, &stroke_brush, 1.5, Some(&self.round_stroke));
                }
            }
        }
    }

    pub fn draw_bgra_rounded_bitmap(
        &self,
        rect: D2D_RECT_F,
        radius: f32,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) {
        let expected = (width as usize) * (height as usize) * 4;
        if width == 0 || height == 0 || bgra.len() < expected {
            return;
        }
        // Premultiply alpha for D2D1_ALPHA_MODE_PREMULTIPLIED safety.
        let mut premul = Vec::with_capacity(expected);
        for px in bgra[..expected].as_chunks::<4>().0 {
            let a = u16::from(px[3]);
            if a == 255 {
                premul.extend_from_slice(px);
            } else {
                premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
                premul.push(px[3]);
            }
        }

        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let Ok(bmp) = self.dc_rt.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(premul.as_ptr().cast::<c_void>()),
                width * 4,
                &props,
            ) else {
                return;
            };
            let Ok(clip_rr) = self.d2d_factory.CreateRoundedRectangleGeometry(&rr) else {
                self.dc_rt.DrawBitmap(
                    &bmp,
                    Some(&rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
                return;
            };
            let Ok(layer) = self.dc_rt.CreateLayer(None) else {
                return;
            };
            let Ok(clip_geom) = clip_rr.cast::<ID2D1Geometry>() else {
                return;
            };
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect,
                geometricMask: std::mem::ManuallyDrop::new(Some(clip_geom)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.dc_rt.PushLayer(&params, &layer);
            self.dc_rt.DrawBitmap(
                &bmp,
                Some(&rect),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            self.dc_rt.PopLayer();
            // Explicitly drop ManuallyDrop fields to release COM refcount cleanly.
            let mut params = params;
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_circle_button(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        hovered: bool,
        accent: bool,
        palette: &WidgetPalette,
        minimal: bool,
    ) {
        let ell = D2D1_ELLIPSE {
            point: Vector2::new(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        let fill = if accent {
            if hovered {
                with_alpha(palette.glow, 0.94)
            } else {
                with_alpha(palette.primary, 0.88)
            }
        } else if hovered {
            with_alpha(palette.glow, 0.26)
        } else if minimal {
            rgba_f(10, 14, 23, 0.48)
        } else {
            rgba_f(255, 255, 255, 0.06)
        };
        if let Ok(fb) = self.solid_brush(fill) {
            unsafe {
                self.dc_rt.FillEllipse(&ell, &fb);
            }
        }
        let border = if hovered || accent {
            with_alpha(palette.secondary, 0.60)
        } else {
            with_alpha(palette.secondary, 0.18)
        };
        if let Ok(bb) = self.solid_brush(border) {
            unsafe {
                self.dc_rt.DrawEllipse(&ell, &bb, 1.0, None);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_pill_button(
        &self,
        rect: D2D_RECT_F,
        label: &str,
        hovered: bool,
        accent: bool,
        palette: &WidgetPalette,
        minimal: bool,
    ) {
        let h = rect.bottom - rect.top;
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: (h * 0.45).min(8.0),
            radiusY: (h * 0.45).min(8.0),
        };
        let fill = if accent {
            if hovered {
                with_alpha(palette.glow, 0.90)
            } else {
                with_alpha(palette.primary, 0.84)
            }
        } else if hovered {
            with_alpha(palette.glow, 0.26)
        } else if minimal {
            rgba_f(10, 14, 23, 0.52)
        } else {
            rgba_f(255, 255, 255, 0.07)
        };
        if let Ok(fb) = self.solid_brush(fill) {
            unsafe {
                self.dc_rt.FillRoundedRectangle(&rr, &fb);
            }
        }
        let border = if hovered || accent {
            with_alpha(palette.secondary, 0.62)
        } else {
            with_alpha(palette.secondary, 0.18)
        };
        if let Ok(bb) = self.solid_brush(border) {
            unsafe {
                self.dc_rt.DrawRoundedRectangle(&rr, &bb, 1.0, None);
            }
        }
        self.draw_text_str(
            &self.fmt_label_9_5,
            label,
            rect.left,
            rect.top,
            rect.right - rect.left,
            h,
            TextAlign::Center,
            false,
            COL_TEXT_PRIMARY,
            false,
        );
    }

    // ========================================================================
    // Crisp Anti-Aliased Vector Icons (ZERO Emojis!)
    // ========================================================================

    pub fn draw_aura_diamond(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        palette: &WidgetPalette,
        minimal: bool,
    ) {
        if !minimal && let Ok(glow) = self.solid_brush(with_alpha(palette.primary, 0.30)) {
            let halo = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: r + 3.0,
                radiusY: r + 3.0,
            };
            unsafe {
                self.dc_rt.FillEllipse(&halo, &glow);
            }
        }
        let pts = [
            Vector2::new(cx, cy - r),
            Vector2::new(cx + r, cy),
            Vector2::new(cx, cy + r),
            Vector2::new(cx - r, cy),
        ];
        if let Ok(geom) = self.polygon_geometry(&pts)
            && let Ok(grad) =
                self.vertical_gradient(cy - r, cy + r, palette.secondary, palette.primary)
        {
            unsafe {
                self.dc_rt.FillGeometry(&geom, &grad, None);
            }
        }
        let core_r = r * 0.42;
        let core_pts = [
            Vector2::new(cx, cy - core_r),
            Vector2::new(cx + core_r, cy),
            Vector2::new(cx, cy + core_r),
            Vector2::new(cx - core_r, cy),
        ];
        if let Ok(cg) = self.polygon_geometry(&core_pts)
            && let Ok(cb) = self.solid_brush(rgba_f(240, 248, 255, 0.92))
        {
            unsafe {
                self.dc_rt.FillGeometry(&cg, &cb, None);
            }
        }
    }

    pub fn draw_play(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let pts = [
            Vector2::new(cx - r * 0.65, cy - r),
            Vector2::new(cx + r * 0.95, cy),
            Vector2::new(cx - r * 0.65, cy + r),
        ];
        if let Ok(g) = self.polygon_geometry(&pts)
            && let Ok(b) = self.solid_brush(color)
        {
            unsafe {
                self.dc_rt.FillGeometry(&g, &b, None);
            }
        }
    }

    pub fn draw_pause(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        let bw = r * 0.55;
        let gap = r * 0.25;
        let left = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - gap - bw,
                top: cy - r,
                right: cx - gap,
                bottom: cy + r,
            },
            radiusX: 1.0,
            radiusY: 1.0,
        };
        let right = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + gap,
                top: cy - r,
                right: cx + gap + bw,
                bottom: cy + r,
            },
            radiusX: 1.0,
            radiusY: 1.0,
        };
        unsafe {
            self.dc_rt.FillRoundedRectangle(&left, &b);
            self.dc_rt.FillRoundedRectangle(&right, &b);
        }
    }

    pub fn draw_next(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        let tri = [
            Vector2::new(cx - r * 0.9, cy - r * 0.85),
            Vector2::new(cx + r * 0.45, cy),
            Vector2::new(cx - r * 0.9, cy + r * 0.85),
        ];
        if let Ok(g) = self.polygon_geometry(&tri) {
            unsafe {
                self.dc_rt.FillGeometry(&g, &b, None);
            }
        }
        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + r * 0.55,
                top: cy - r * 0.85,
                right: cx + r * 0.95,
                bottom: cy + r * 0.85,
            },
            radiusX: 0.8,
            radiusY: 0.8,
        };
        unsafe {
            self.dc_rt.FillRoundedRectangle(&bar, &b);
        }
    }

    pub fn draw_prev(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        let tri = [
            Vector2::new(cx + r * 0.9, cy - r * 0.85),
            Vector2::new(cx - r * 0.45, cy),
            Vector2::new(cx + r * 0.9, cy + r * 0.85),
        ];
        if let Ok(g) = self.polygon_geometry(&tri) {
            unsafe {
                self.dc_rt.FillGeometry(&g, &b, None);
            }
        }
        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - r * 0.95,
                top: cy - r * 0.85,
                right: cx - r * 0.55,
                bottom: cy + r * 0.85,
            },
            radiusX: 0.8,
            radiusY: 0.8,
        };
        unsafe {
            self.dc_rt.FillRoundedRectangle(&bar, &b);
        }
    }

    pub fn draw_chevron(&self, cx: f32, cy: f32, r: f32, left: bool, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        let dir = if left { -1.0 } else { 1.0 };
        let p0 = Vector2::new(cx - dir * r * 0.45, cy - r * 0.85);
        let p1 = Vector2::new(cx + dir * r * 0.45, cy);
        let p2 = Vector2::new(cx - dir * r * 0.45, cy + r * 0.85);
        unsafe {
            self.dc_rt.DrawLine(p0, p1, &b, 1.6, Some(&self.round_stroke));
            self.dc_rt.DrawLine(p1, p2, &b, 1.6, Some(&self.round_stroke));
        }
    }

    pub fn draw_refresh(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        self.draw_arc(cx, cy, r, -2.5, 1.9, 1.5, color);
        // Small arrowhead at end of arc (~1.9 rad)
        let ax = cx + r * 1.9f32.cos();
        let ay = cy + r * 1.9f32.sin();
        unsafe {
            self.dc_rt.DrawLine(
                Vector2::new(ax, ay),
                Vector2::new(ax + r * 0.45, ay - r * 0.20),
                &b,
                1.5,
                Some(&self.round_stroke),
            );
            self.dc_rt.DrawLine(
                Vector2::new(ax, ay),
                Vector2::new(ax - r * 0.15, ay - r * 0.50),
                &b,
                1.5,
                Some(&self.round_stroke),
            );
        }
    }

    #[allow(dead_code)]
    pub fn draw_reset(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        self.draw_refresh(cx, cy, r, color);
    }

    pub fn draw_arrow_down(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        unsafe {
            self.dc_rt.DrawLine(
                Vector2::new(cx, cy - r),
                Vector2::new(cx, cy + r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
            self.dc_rt.DrawLine(
                Vector2::new(cx - r * 0.7, cy + r * 0.25),
                Vector2::new(cx, cy + r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
            self.dc_rt.DrawLine(
                Vector2::new(cx + r * 0.7, cy + r * 0.25),
                Vector2::new(cx, cy + r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
        }
    }

    pub fn draw_arrow_up(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        unsafe {
            self.dc_rt.DrawLine(
                Vector2::new(cx, cy + r),
                Vector2::new(cx, cy - r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
            self.dc_rt.DrawLine(
                Vector2::new(cx - r * 0.7, cy - r * 0.25),
                Vector2::new(cx, cy - r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
            self.dc_rt.DrawLine(
                Vector2::new(cx + r * 0.7, cy - r * 0.25),
                Vector2::new(cx, cy - r),
                &b,
                1.6,
                Some(&self.round_stroke),
            );
        }
    }

    /// Draws a clockwise circular arc from `start_rad` to `end_rad` using any Direct2D brush.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_arc_with_brush(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_rad: f32,
        end_rad: f32,
        stroke_width: f32,
        brush: &ID2D1Brush,
    ) {
        let sweep = end_rad - start_rad;
        if sweep <= 0.001 || radius <= 0.5 {
            return;
        }
        if sweep >= std::f32::consts::TAU - 0.002 {
            let ell = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: radius,
                radiusY: radius,
            };
            unsafe {
                self.dc_rt.DrawEllipse(&ell, brush, stroke_width, None);
            }
            return;
        }

        let start_pt = Vector2::new(cx + radius * start_rad.cos(), cy + radius * start_rad.sin());
        let end_pt = Vector2::new(cx + radius * end_rad.cos(), cy + radius * end_rad.sin());
        let arc_size = if sweep > std::f32::consts::PI {
            D2D1_ARC_SIZE_LARGE
        } else {
            D2D1_ARC_SIZE_SMALL
        };
        let seg = D2D1_ARC_SEGMENT {
            point: end_pt,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: arc_size,
        };

        unsafe {
            if let Ok(geom) = self.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = geom.Open()
            {
                sink.BeginFigure(start_pt, D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&seg);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    self.dc_rt.DrawGeometry(
                        &geom,
                        brush,
                        stroke_width,
                        Some(&self.round_stroke),
                    );
                }
            }
        }
    }

    /// Draws a clockwise circular arc from `start_rad` to `end_rad` (standard screen coords:
    /// `-PI/2` is 12 o'clock, `0` is 3 o'clock).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_arc(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_rad: f32,
        end_rad: f32,
        stroke_width: f32,
        color: D2D1_COLOR_F,
    ) {
        let Ok(brush) = self.solid_brush(color) else {
            return;
        };
        if let Ok(base_brush) = brush.cast::<ID2D1Brush>() {
            self.draw_arc_with_brush(cx, cy, radius, start_rad, end_rad, stroke_width, &base_brush);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_battery_glyph(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pct: Option<u8>,
        charging: bool,
        on_ac: bool,
    ) {
        let body_w = (w - 3.5).max(8.0);
        let body_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + body_w,
                bottom: y + h,
            },
            radiusX: 2.5,
            radiusY: 2.5,
        };
        let cap_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + body_w + 1.0,
                top: y + h * 0.28,
                right: x + w,
                bottom: y + h * 0.72,
            },
            radiusX: 1.0,
            radiusY: 1.0,
        };
        let border_col = if charging || on_ac {
            COL_GOOD_GREEN
        } else if pct.is_some_and(|p| p <= 20) {
            COL_CRIT_CORAL
        } else {
            COL_ICE_CYAN
        };
        if let Ok(bb) = self.solid_brush(border_col) {
            unsafe {
                self.dc_rt.DrawRoundedRectangle(&body_rr, &bb, 1.3, None);
                self.dc_rt.FillRoundedRectangle(&cap_rr, &bb);
            }
        }

        let fill_ratio = pct.map_or(1.0, |p| f32::from(p.min(100)) / 100.0);
        let inner_w = ((body_w - 4.0) * fill_ratio).max(0.0);
        if inner_w > 0.5 {
            let fill_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x + 2.0,
                    top: y + 2.0,
                    right: x + 2.0 + inner_w,
                    bottom: y + h - 2.0,
                },
                radiusX: 1.2,
                radiusY: 1.2,
            };
            let fill_col = if charging {
                COL_GOOD_GREEN
            } else if pct.is_some_and(|p| p <= 20) {
                COL_CRIT_CORAL
            } else if pct.is_some_and(|p| p <= 40) {
                COL_WARN_AMBER
            } else {
                COL_NORMAL_BLUE
            };
            if let Ok(fb) = self.solid_brush(fill_col) {
                unsafe {
                    self.dc_rt.FillRoundedRectangle(&fill_rr, &fb);
                }
            }
        }

        // Vector lightning bolt when charging
        if charging {
            let bx = x + body_w * 0.5;
            let by = y + h * 0.5;
            let bolt = [
                Vector2::new(bx + 1.0, by - h * 0.42),
                Vector2::new(bx - 2.6, by + 0.5),
                Vector2::new(bx + 0.2, by + 0.5),
                Vector2::new(bx - 1.2, by + h * 0.42),
                Vector2::new(bx + 2.8, by - 0.5),
                Vector2::new(bx - 0.1, by - 0.5),
            ];
            if let Ok(g) = self.polygon_geometry(&bolt)
                && let Ok(wb) = self.solid_brush(COL_TEXT_PRIMARY)
            {
                unsafe {
                    self.dc_rt.FillGeometry(&g, &wb, None);
                }
            }
        }
    }

    pub fn draw_weather_icon(&self, cx: f32, cy: f32, size: f32, kind: WeatherIconKind) {
        let r = size * 0.5;
        match kind {
            WeatherIconKind::ClearDay => {
                self.draw_sun(cx, cy, r * 0.52, r * 0.92);
            }
            WeatherIconKind::ClearNight => {
                self.draw_moon(cx, cy, r * 0.72);
            }
            WeatherIconKind::PartlyCloudy => {
                self.draw_sun(cx - r * 0.25, cy - r * 0.22, r * 0.34, r * 0.62);
                self.draw_cloud(cx + r * 0.12, cy + r * 0.20, r * 0.72, rgba_f(226, 238, 255, 0.95));
            }
            WeatherIconKind::Cloudy => {
                self.draw_cloud(cx, cy + r * 0.08, r * 0.85, rgba_f(203, 218, 240, 0.94));
            }
            WeatherIconKind::Fog => {
                self.draw_cloud(cx, cy - r * 0.14, r * 0.72, rgba_f(186, 204, 228, 0.86));
                if let Ok(b) = self.solid_brush(rgba_f(140, 231, 255, 0.75)) {
                    for (i, dy) in [r * 0.36, r * 0.62].into_iter().enumerate() {
                        let pad = if i == 0 { r * 0.72 } else { r * 0.50 };
                        unsafe {
                            self.dc_rt.DrawLine(
                                Vector2::new(cx - pad, cy + dy),
                                Vector2::new(cx + pad, cy + dy),
                                &b,
                                (r * 0.14).max(1.2),
                                Some(&self.round_stroke),
                            );
                        }
                    }
                }
            }
            WeatherIconKind::Drizzle | WeatherIconKind::Rain => {
                self.draw_cloud(cx, cy - r * 0.16, r * 0.76, rgba_f(191, 212, 238, 0.95));
                let drop_col = if kind == WeatherIconKind::Drizzle {
                    rgba_f(140, 231, 255, 0.85)
                } else {
                    COL_HOVER_CYAN
                };
                if let Ok(b) = self.solid_brush(drop_col) {
                    let count = if kind == WeatherIconKind::Drizzle { 2 } else { 3 };
                    let start = if count == 2 { -r * 0.24 } else { -r * 0.42 };
                    let step = r * 0.42;
                    for i in 0..count {
                        let dx = start + (i as f32) * step;
                        unsafe {
                            self.dc_rt.DrawLine(
                                Vector2::new(cx + dx, cy + r * 0.28),
                                Vector2::new(cx + dx - r * 0.14, cy + r * 0.72),
                                &b,
                                (r * 0.14).max(1.3),
                                Some(&self.round_stroke),
                            );
                        }
                    }
                }
            }
            WeatherIconKind::Snow => {
                self.draw_cloud(cx, cy - r * 0.18, r * 0.74, rgba_f(214, 230, 250, 0.95));
                if let Ok(b) = self.solid_brush(COL_TEXT_PRIMARY) {
                    for &(dx, dy) in &[(-r * 0.36, r * 0.48), (0.0, r * 0.62), (r * 0.36, r * 0.48)] {
                        let dot = D2D1_ELLIPSE {
                            point: Vector2::new(cx + dx, cy + dy),
                            radiusX: (r * 0.12).max(1.2),
                            radiusY: (r * 0.12).max(1.2),
                        };
                        unsafe {
                            self.dc_rt.FillEllipse(&dot, &b);
                        }
                    }
                }
            }
            WeatherIconKind::Thunderstorm => {
                self.draw_cloud(cx, cy - r * 0.20, r * 0.76, rgba_f(148, 168, 198, 0.95));
                let bolt = [
                    Vector2::new(cx + r * 0.08, cy + r * 0.16),
                    Vector2::new(cx - r * 0.24, cy + r * 0.54),
                    Vector2::new(cx + r * 0.02, cy + r * 0.54),
                    Vector2::new(cx - r * 0.14, cy + r * 0.90),
                    Vector2::new(cx + r * 0.28, cy + r * 0.42),
                    Vector2::new(cx + r * 0.02, cy + r * 0.42),
                ];
                if let Ok(g) = self.polygon_geometry(&bolt)
                    && let Ok(b) = self.solid_brush(COL_WARN_AMBER)
                {
                    unsafe {
                        self.dc_rt.FillGeometry(&g, &b, None);
                    }
                }
            }
        }
    }

    fn draw_sun(&self, cx: f32, cy: f32, core_r: f32, ray_r: f32) {
        if let Ok(glow) = self.solid_brush(rgba_f(253, 224, 71, 0.20)) {
            let ell = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: core_r * 1.45,
                radiusY: core_r * 1.45,
            };
            unsafe {
                self.dc_rt.FillEllipse(&ell, &glow);
            }
        }
        if let Ok(b) = self.solid_brush(COL_SUN_GOLD) {
            let core = D2D1_ELLIPSE {
                point: Vector2::new(cx, cy),
                radiusX: core_r,
                radiusY: core_r,
            };
            unsafe {
                self.dc_rt.FillEllipse(&core, &b);
                for i in 0..8 {
                    let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                    let p0 = Vector2::new(
                        cx + (core_r + 2.0) * ang.cos(),
                        cy + (core_r + 2.0) * ang.sin(),
                    );
                    let p1 = Vector2::new(cx + ray_r * ang.cos(), cy + ray_r * ang.sin());
                    self.dc_rt
                        .DrawLine(p0, p1, &b, (core_r * 0.22).max(1.2), Some(&self.round_stroke));
                }
            }
        }
    }

    fn draw_moon(&self, cx: f32, cy: f32, r: f32) {
        // Crescent moon drawn as an outer arc + inner offset arc (no background erase needed!).
        self.draw_arc(cx, cy, r * 0.72, -0.8, 3.6, (r * 0.34).max(2.0), COL_MOON_SILVER);
        // Tiny twinkling star dot
        if let Ok(sb) = self.solid_brush(COL_ICE_CYAN) {
            let star = D2D1_ELLIPSE {
                point: Vector2::new(cx + r * 0.52, cy - r * 0.42),
                radiusX: (r * 0.14).max(1.2),
                radiusY: (r * 0.14).max(1.2),
            };
            unsafe {
                self.dc_rt.FillEllipse(&star, &sb);
            }
        }
    }

    fn draw_cloud(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let Ok(b) = self.solid_brush(color) else {
            return;
        };
        let puffs = [
            D2D1_ELLIPSE {
                point: Vector2::new(cx - r * 0.36, cy + r * 0.10),
                radiusX: r * 0.38,
                radiusY: r * 0.34,
            },
            D2D1_ELLIPSE {
                point: Vector2::new(cx + r * 0.02, cy - r * 0.10),
                radiusX: r * 0.46,
                radiusY: r * 0.44,
            },
            D2D1_ELLIPSE {
                point: Vector2::new(cx + r * 0.42, cy + r * 0.12),
                radiusX: r * 0.34,
                radiusY: r * 0.32,
            },
        ];
        let base = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - r * 0.70,
                top: cy + r * 0.02,
                right: cx + r * 0.72,
                bottom: cy + r * 0.44,
            },
            radiusX: r * 0.20,
            radiusY: r * 0.20,
        };
        unsafe {
            for p in &puffs {
                self.dc_rt.FillEllipse(p, &b);
            }
            self.dc_rt.FillRoundedRectangle(&base, &b);
        }
    }
}

fn system_has_font(dwrite: &IDWriteFactory, family: PCWSTR) -> bool {
    unsafe {
        let mut collection: Option<IDWriteFontCollection> = None;
        if dwrite.GetSystemFontCollection(&mut collection, false).is_err() {
            return false;
        }
        let Some(coll) = collection else {
            return false;
        };
        let mut idx = 0u32;
        let mut exists = BOOL(0);
        coll.FindFamilyName(family, &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

fn create_text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size_dip: f32,
) -> Result<IDWriteTextFormat, String> {
    create_text_format_styled(dwrite, family, weight, DWRITE_FONT_STYLE_NORMAL, size_dip)
}

fn create_text_format_styled(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    style: DWRITE_FONT_STYLE,
    size_dip: f32,
) -> Result<IDWriteTextFormat, String> {
    unsafe {
        let fmt = dwrite
            .CreateTextFormat(
                family,
                None,
                weight,
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                w!("en-US"),
            )
            .map_err(|e| format!("CreateTextFormat({size_dip}) failed: {e}"))?;
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        Ok(fmt)
    }
}

#[inline]
pub fn matrix_translation(tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        m31: tx,
        m32: ty,
    }
}

#[inline]
pub fn matrix_rotation_deg(angle_deg: f32, cx: f32, cy: f32) -> Matrix3x2 {
    let rad = angle_deg.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    Matrix3x2 {
        m11: cos,
        m12: sin,
        m21: -sin,
        m22: cos,
        m31: cx - cx * cos + cy * sin,
        m32: cy - cx * sin - cy * cos,
    }
}

#[inline]
pub fn matrix_mul(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        m11: a.m11 * b.m11 + a.m12 * b.m21,
        m12: a.m11 * b.m12 + a.m12 * b.m22,
        m21: a.m21 * b.m11 + a.m22 * b.m21,
        m22: a.m21 * b.m12 + a.m22 * b.m22,
        m31: a.m31 * b.m11 + a.m32 * b.m21 + b.m31,
        m32: a.m31 * b.m12 + a.m32 * b.m22 + b.m32,
    }
}

/// Converts a DIP rectangle into widget-local physical pixels for hit-testing.
#[inline]
pub fn dip_rect_to_phys(rect: D2D_RECT_F, dpi: u32, scale: f32) -> (i32, i32, i32, i32) {
    let factor = (dpi.max(96) as f32 / 96.0) * scale.clamp(0.75, 1.50);
    let x = (rect.left * factor).round() as i32;
    let y = (rect.top * factor).round() as i32;
    let w = ((rect.right - rect.left) * factor).round().max(1.0) as i32;
    let h = ((rect.bottom - rect.top) * factor).round().max(1.0) as i32;
    (x, y, w, h)
}
