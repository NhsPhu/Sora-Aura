//! Declarative Direct2D + DirectWrite renderer and sandboxed data binding context
//! for `.soraw` / `.auraw` desktop widget packages (Sora Aura Stage 2).

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::hash::{Hash, Hasher};

use chrono::{Datelike, Local, Timelike};
use rwe_core::widget_pkg::{
    AnimationEasing, AnimationTrigger, ChartStyle, CompiledExpr, ExprEnv, ExprValue, LayerKind,
    LayerNode, ProgressStyle, ShapeKind, WidgetAnimation, WidgetPackage,
};
use rwe_core::{
    DaemonTelemetry, DesktopMediaAction, DesktopTimerAction, DesktopWidgetInstanceConfig,
    DesktopWidgetStyle, DesktopWidgetsSettings, SystemMetricsSnapshot, TemperatureUnit, TimerMode,
};
use rwe_win_desktop::{AudioSpectrumSnapshot, SmtcSnapshot, WeatherIconKind, WeatherSnapshot};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE,
    D2D1_LAYER_PARAMETERS, D2D1_ROUNDED_RECT, ID2D1Geometry,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    IDWriteTextFormat,
};
use windows_core::{Interface, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

use super::canvas::{
    COL_TEXT_MUTED, COL_TEXT_PRIMARY, DesktopD2dCanvas, TextAlign, dip_rect_to_phys, matrix_mul,
    matrix_rotation_deg, matrix_translation, rgba_f,
};
use super::theme::{
    WidgetPalette, compute_audio_energy, draw_styled_card_chrome, with_alpha,
};
use super::{TimerRuntimeState, WidgetActionKind, WidgetHitZone};

// ============================================================================
// WidgetDataContext (implements rwe_core::widget_pkg::ExprEnv)
// ============================================================================

/// Live read-only data context supplied to declarative widget expression bindings,
/// charts, images, and animations during a single frame render.
pub struct WidgetDataContext<'a> {
    pub metrics: &'a SystemMetricsSnapshot,
    pub telemetry: &'a DaemonTelemetry,
    pub smtc: &'a SmtcSnapshot,
    pub audio: &'a AudioSpectrumSnapshot,
    pub weather: Option<&'a WeatherSnapshot>,
    pub timer: &'a TimerRuntimeState,
    pub cpu_hist: &'a [f32],
    pub ram_hist: &'a [f32],
    pub dn_hist: &'a [f32],
    pub up_hist: &'a [f32],
    pub audio_bands_32: &'a [f32; 32],
    pub audio_peak_caps: &'a [f32; 32],
    pub anim_t: f32,
    pub card_hovered: bool,
    pub reduce_motion: bool,
    pub now: chrono::DateTime<Local>,
    pub props: BTreeMap<String, ExprValue>,
}

impl<'a> WidgetDataContext<'a> {
    /// Builds a `WidgetDataContext` seeded with `pkg.properties` defaults and optional
    /// overrides from `DesktopWidgetsSettings`.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        pkg: &WidgetPackage,
        cfg: Option<&DesktopWidgetsSettings>,
        metrics: &'a SystemMetricsSnapshot,
        telemetry: &'a DaemonTelemetry,
        smtc: &'a SmtcSnapshot,
        audio: &'a AudioSpectrumSnapshot,
        weather: Option<&'a WeatherSnapshot>,
        timer: &'a TimerRuntimeState,
        cpu_hist: &'a [f32],
        ram_hist: &'a [f32],
        dn_hist: &'a [f32],
        up_hist: &'a [f32],
        audio_bands_32: &'a [f32; 32],
        audio_peak_caps: &'a [f32; 32],
        anim_t: f32,
        card_hovered: bool,
        reduce_motion: bool,
    ) -> Self {
        let mut props = BTreeMap::new();
        for p in &pkg.properties {
            props.insert(p.key.clone(), json_to_expr_value(&p.default));
        }
        if let Some(settings) = cfg {
            props.insert(
                "show_seconds".into(),
                ExprValue::Bool(settings.clock.show_seconds),
            );
            props.insert("use_24h".into(), ExprValue::Bool(settings.clock.use_24h));
            if !settings.clock.custom_quote.is_empty() {
                props.insert(
                    "custom_quote".into(),
                    ExprValue::Text(settings.clock.custom_quote.clone()),
                );
            }
            props.insert(
                "show_album_art".into(),
                ExprValue::Bool(settings.music.show_album_art),
            );
            props.insert(
                "use_fahrenheit".into(),
                ExprValue::Bool(settings.weather.unit == TemperatureUnit::Fahrenheit),
            );
            props.insert(
                "show_sparklines".into(),
                ExprValue::Bool(settings.system_monitor.show_sparklines),
            );
            props.insert(
                "bar_count".into(),
                ExprValue::Number(f64::from(settings.audio_visualizer.bar_count)),
            );
            props.insert(
                "sensitivity".into(),
                ExprValue::Number(f64::from(settings.audio_visualizer.sensitivity)),
            );
        }

        Self {
            metrics,
            telemetry,
            smtc,
            audio,
            weather,
            timer,
            cpu_hist,
            ram_hist,
            dn_hist,
            up_hist,
            audio_bands_32,
            audio_peak_caps,
            anim_t,
            card_hovered,
            reduce_motion,
            now: Local::now(),
            props,
        }
    }

    #[inline]
    pub fn audio_energy(&self) -> f32 {
        compute_audio_energy(self.audio_bands_32, self.audio.active, self.audio.is_silent)
    }

    fn chart_samples(&self, source: Option<&str>) -> (&[f32], f32, bool) {
        match source.unwrap_or("audio.bands") {
            "system.cpu" | "cpu_hist" | "cpu" => (self.cpu_hist, 100.0, false),
            "system.ram" | "ram_hist" | "ram" => (self.ram_hist, 100.0, false),
            "network.down" | "dn_hist" | "net_down" => {
                let max = self
                    .dn_hist
                    .iter()
                    .copied()
                    .fold(1024.0f32, f32::max);
                (self.dn_hist, max, false)
            }
            "network.up" | "up_hist" | "net_up" => {
                let max = self
                    .up_hist
                    .iter()
                    .copied()
                    .fold(1024.0f32, f32::max);
                (self.up_hist, max, false)
            }
            "audio.bands_16" => (&self.audio.bands_16, 1.0, true),
            _ => (self.audio_bands_32.as_slice(), 1.0, true),
        }
    }
}

impl ExprEnv for WidgetDataContext<'_> {
    fn get(&self, path: &str) -> Option<ExprValue> {
        let (root, rest) = path.split_once('.')?;
        match root {
            "time" => self.get_time(rest),
            "date" => self.get_date(rest),
            "system" => self.get_system(rest),
            "network" => self.get_network(rest),
            "battery" => self.get_battery(rest),
            "media" => self.get_media(rest),
            "audio" => self.get_audio(rest),
            "weather" => self.get_weather(rest),
            "timer" => self.get_timer(rest),
            "prop" => self.props.get(rest).cloned(),
            _ => None,
        }
    }
}

impl WidgetDataContext<'_> {
    fn get_time(&self, key: &str) -> Option<ExprValue> {
        let h = self.now.hour();
        let m = self.now.minute();
        let s = self.now.second();
        let (is_pm, h12) = self.now.hour12();
        match key {
            "hour" => Some(ExprValue::Number(f64::from(h))),
            "minute" => Some(ExprValue::Number(f64::from(m))),
            "second" => Some(ExprValue::Number(f64::from(s))),
            "hour12" => Some(ExprValue::Number(f64::from(h12))),
            "ampm" => Some(ExprValue::Text(if is_pm { "PM" } else { "AM" }.into())),
            "hhmm" => Some(ExprValue::Text(format!("{h:02}:{m:02}"))),
            "hhmmss" => Some(ExprValue::Text(format!("{h:02}:{m:02}:{s:02}"))),
            "hour_angle" => Some(ExprValue::Number(
                f64::from(h % 12) * 30.0 + f64::from(m) * 0.5,
            )),
            "minute_angle" => Some(ExprValue::Number(
                f64::from(m) * 6.0 + f64::from(s) * 0.1,
            )),
            "second_angle" => Some(ExprValue::Number(f64::from(s) * 6.0)),
            "unix" => Some(ExprValue::Number(self.now.timestamp() as f64)),
            "anim_t" => Some(ExprValue::Number(f64::from(self.anim_t))),
            _ => None,
        }
    }

    fn get_date(&self, key: &str) -> Option<ExprValue> {
        let year = self.now.year();
        let month = self.now.month();
        let day = self.now.day();
        let ordinal = self.now.ordinal();
        let days_in_year = if is_leap_year_i32(year) { 366.0 } else { 365.0 };
        match key {
            "weekday" => Some(ExprValue::Text(weekday_en(self.now.weekday()).into())),
            "weekday_short" => Some(ExprValue::Text(weekday_short_en(self.now.weekday()).into())),
            "weekday_vi" => Some(ExprValue::Text(weekday_vi(self.now.weekday()).into())),
            "day" => Some(ExprValue::Number(f64::from(day))),
            "month" => Some(ExprValue::Number(f64::from(month))),
            "month_name" => Some(ExprValue::Text(month_name_en(month).into())),
            "month_short" => Some(ExprValue::Text(month_short_en(month).into())),
            "year" => Some(ExprValue::Number(f64::from(year))),
            "iso_week" => Some(ExprValue::Number(f64::from(self.now.iso_week().week()))),
            "day_of_year" => Some(ExprValue::Number(f64::from(ordinal))),
            "year_progress" => Some(ExprValue::Number(
                (f64::from(ordinal) / days_in_year).clamp(0.0, 1.0),
            )),
            "lunar_label" => Some(ExprValue::Text(vietnamese_lunar_label(year, month, day))),
            "full" => Some(ExprValue::Text(format!(
                "{}, {:02} {} {}",
                weekday_short_en(self.now.weekday()),
                day,
                month_short_en(month),
                year
            ))),
            _ => None,
        }
    }

    fn get_system(&self, key: &str) -> Option<ExprValue> {
        match key {
            "cpu_pct" | "cpu" => Some(ExprValue::Number(f64::from(self.metrics.cpu_percent))),
            "ram_pct" | "ram" => Some(ExprValue::Number(f64::from(self.metrics.ram_percent))),
            "ram_used_gb" => Some(ExprValue::Number(
                self.metrics.ram_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            )),
            "ram_total_gb" => Some(ExprValue::Number(
                self.metrics.ram_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            )),
            "vram_mb" => Some(ExprValue::Number(
                self.telemetry.vram_bytes as f64 / (1024.0 * 1024.0),
            )),
            "vram_gb" => Some(ExprValue::Number(
                self.telemetry.vram_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
            )),
            "fps" => {
                let max_fps = self
                    .telemetry
                    .monitors
                    .iter()
                    .map(|m| m.fps)
                    .fold(0.0f32, f32::max);
                Some(ExprValue::Number(f64::from(max_fps)))
            }
            "active_monitors" => Some(ExprValue::Number(self.telemetry.monitors.len() as f64)),
            _ => None,
        }
    }

    fn get_network(&self, key: &str) -> Option<ExprValue> {
        let dn = self.metrics.net_down_bps as f64;
        let up = self.metrics.net_up_bps as f64;
        match key {
            "down_bps" => Some(ExprValue::Number(dn)),
            "up_bps" => Some(ExprValue::Number(up)),
            "down_kbps" => Some(ExprValue::Number(dn / 1024.0)),
            "up_kbps" => Some(ExprValue::Number(up / 1024.0)),
            "down_mbps" => Some(ExprValue::Number(dn / (1024.0 * 1024.0))),
            "up_mbps" => Some(ExprValue::Number(up / (1024.0 * 1024.0))),
            "down_label" => Some(ExprValue::Text(format_rate_bps(self.metrics.net_down_bps))),
            "up_label" => Some(ExprValue::Text(format_rate_bps(self.metrics.net_up_bps))),
            "session_rx_mb" => Some(ExprValue::Number(
                self.metrics.net_session_rx_bytes as f64 / (1024.0 * 1024.0),
            )),
            "session_tx_mb" => Some(ExprValue::Number(
                self.metrics.net_session_tx_bytes as f64 / (1024.0 * 1024.0),
            )),
            "session_rx_label" => Some(ExprValue::Text(format_bytes_compact(
                self.metrics.net_session_rx_bytes,
            ))),
            "session_tx_label" => Some(ExprValue::Text(format_bytes_compact(
                self.metrics.net_session_tx_bytes,
            ))),
            _ => None,
        }
    }

    fn get_battery(&self, key: &str) -> Option<ExprValue> {
        match key {
            "present" => Some(ExprValue::Bool(self.metrics.battery_percent.is_some())),
            "pct" | "percent" => Some(ExprValue::Number(f64::from(
                self.metrics.battery_percent.unwrap_or(100),
            ))),
            "charging" => Some(ExprValue::Bool(self.metrics.battery_charging)),
            "on_ac" => Some(ExprValue::Bool(self.metrics.on_ac_power)),
            "life_mins" => Some(ExprValue::Number(
                self.metrics
                    .battery_life_secs
                    .map_or(0.0, |s| f64::from(s) / 60.0),
            )),
            "status_label" => {
                let label = if self.metrics.battery_charging {
                    "Charging"
                } else if self.metrics.on_ac_power {
                    "AC Power"
                } else {
                    "On Battery"
                };
                Some(ExprValue::Text(label.into()))
            }
            _ => None,
        }
    }

    fn get_media(&self, key: &str) -> Option<ExprValue> {
        let progress = if self.smtc.duration_secs > 0.5 {
            (self.smtc.position_secs / self.smtc.duration_secs).clamp(0.0, 1.0)
        } else {
            0.0
        };
        match key {
            "has_session" | "active" => Some(ExprValue::Bool(self.smtc.has_session)),
            "is_playing" | "playing" => Some(ExprValue::Bool(self.smtc.is_playing)),
            "title" => Some(ExprValue::Text(if self.smtc.has_session {
                self.smtc.title.clone()
            } else {
                "No Media Playing".into()
            })),
            "artist" => Some(ExprValue::Text(if self.smtc.has_session {
                self.smtc.artist.clone()
            } else {
                "Sora Aura".into()
            })),
            "album" => Some(ExprValue::Text(self.smtc.album.clone())),
            "position_secs" => Some(ExprValue::Number(self.smtc.position_secs)),
            "duration_secs" => Some(ExprValue::Number(self.smtc.duration_secs)),
            "progress" => Some(ExprValue::Number(progress)),
            "position_label" => Some(ExprValue::Text(format_mmss(
                self.smtc.position_secs.max(0.0) as u32,
            ))),
            "duration_label" => Some(ExprValue::Text(format_mmss(
                self.smtc.duration_secs.max(0.0) as u32,
            ))),
            "has_thumbnail" => Some(ExprValue::Bool(self.smtc.thumbnail_bgra.is_some())),
            _ => None,
        }
    }

    fn get_audio(&self, key: &str) -> Option<ExprValue> {
        if let Some(idx_str) = key.strip_prefix("band_")
            && let Ok(idx) = idx_str.parse::<usize>()
            && idx < 16
        {
            return Some(ExprValue::Number(f64::from(self.audio.bands_16[idx])));
        }
        if let Some(idx_str) = key.strip_prefix("band32_")
            && let Ok(idx) = idx_str.parse::<usize>()
            && idx < 32
        {
            return Some(ExprValue::Number(f64::from(self.audio_bands_32[idx])));
        }
        match key {
            "energy" => Some(ExprValue::Number(f64::from(self.audio_energy()))),
            "active" => Some(ExprValue::Bool(self.audio.active && !self.audio.is_silent)),
            "is_silent" | "silent" => Some(ExprValue::Bool(self.audio.is_silent)),
            "rms" | "peak_rms" => Some(ExprValue::Number(f64::from(self.audio.peak_rms))),
            _ => None,
        }
    }

    fn get_weather(&self, key: &str) -> Option<ExprValue> {
        let Some(w) = self.weather else {
            return match key {
                "available" => Some(ExprValue::Bool(false)),
                "city" => Some(ExprValue::Text("Select City".into())),
                "condition" | "condition_label" => Some(ExprValue::Text("--".into())),
                "temp_c" | "temp_f" | "apparent_c" | "feels_like_c" | "humidity"
                | "humidity_pct" | "wind_kmh" | "code" | "weather_code" => {
                    Some(ExprValue::Number(0.0))
                }
                "is_day" | "is_cached" => Some(ExprValue::Bool(true)),
                "icon" => Some(ExprValue::Text("partly_cloudy".into())),
                _ => None,
            };
        };
        match key {
            "available" => Some(ExprValue::Bool(true)),
            "city" => Some(ExprValue::Text(w.city_name.clone())),
            "temp_c" => Some(ExprValue::Number(f64::from(w.temp_c))),
            "temp_f" => Some(ExprValue::Number(f64::from(w.temp_c * 1.8 + 32.0))),
            "apparent_c" | "feels_like_c" => Some(ExprValue::Number(f64::from(w.apparent_c))),
            "humidity" | "humidity_pct" => Some(ExprValue::Number(f64::from(w.humidity_pct))),
            "wind_kmh" => Some(ExprValue::Number(f64::from(w.wind_kmh))),
            "code" | "weather_code" => Some(ExprValue::Number(f64::from(w.weather_code))),
            "is_day" => Some(ExprValue::Bool(w.is_day)),
            "condition" | "condition_label" => Some(ExprValue::Text(w.condition_label.clone())),
            "icon" => Some(ExprValue::Text(weather_icon_str(w.icon).into())),
            "is_cached" => Some(ExprValue::Bool(w.is_cached)),
            _ => None,
        }
    }

    fn get_timer(&self, key: &str) -> Option<ExprValue> {
        let secs = self.timer.display_secs();
        match key {
            "running" | "is_running" => Some(ExprValue::Bool(self.timer.is_running())),
            "finished" | "is_finished" => Some(ExprValue::Bool(self.timer.is_finished())),
            "is_break" | "pomodoro_break" => Some(ExprValue::Bool(self.timer.is_pomodoro_break())),
            "mode" => Some(ExprValue::Text(
                match self.timer.mode() {
                    TimerMode::Countdown => "countdown",
                    TimerMode::Pomodoro => "pomodoro",
                    TimerMode::Stopwatch => "stopwatch",
                }
                .into(),
            )),
            "mode_label" => Some(ExprValue::Text(
                match self.timer.mode() {
                    TimerMode::Countdown => "COUNTDOWN",
                    TimerMode::Pomodoro => {
                        if self.timer.is_pomodoro_break() {
                            "BREAK"
                        } else {
                            "FOCUS"
                        }
                    }
                    TimerMode::Stopwatch => "STOPWATCH",
                }
                .into(),
            )),
            "seconds" | "display_secs" | "remaining_secs" => {
                Some(ExprValue::Number(f64::from(secs)))
            }
            "progress" => Some(ExprValue::Number(f64::from(self.timer.progress_ratio()))),
            "formatted" | "mmss" => Some(ExprValue::Text(format_timer_display(secs))),
            "hhmmss" => Some(ExprValue::Text(format_hhmmss(secs))),
            "alert_pulse" => Some(ExprValue::Number(f64::from(
                self.timer.alert_pulse_alpha_at(self.anim_t),
            ))),
            _ => None,
        }
    }
}

// ============================================================================
// Render Fingerprint (0 FPS when static/idle)
// ============================================================================

/// Computes a deterministic 64-bit fingerprint of all inputs that affect the rendered pixels
/// of `pkg`. When two consecutive ticks produce the exact same fingerprint, the caller can
/// skip Direct2D rasterization and `UpdateLayeredWindow` completely (0 FPS idle).
#[allow(clippy::too_many_arguments)]
pub fn compute_render_fingerprint(
    pkg: &WidgetPackage,
    inst: &DesktopWidgetInstanceConfig,
    ctx: &WidgetDataContext<'_>,
    dpi: u32,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pkg.blake3_hex.hash(&mut h);
    (inst.style as u8).hash(&mut h);
    (inst.accent_theme as u8).hash(&mut h);
    (inst.surface_effect as u8).hash(&mut h);
    inst.opacity.hash(&mut h);
    inst.scale.to_bits().hash(&mut h);
    dpi.hash(&mut h);
    card_hovered.hash(&mut h);
    hovered_zone.hash(&mut h);
    ctx.reduce_motion.hash(&mut h);

    // Hash evaluated binding outputs
    for b in &pkg.bindings {
        b.target_layer.hash(&mut h);
        b.property.hash(&mut h);
        if let Ok(compiled) = CompiledExpr::parse(&b.expr) {
            match compiled.eval(ctx) {
                ExprValue::Number(n) => {
                    0u8.hash(&mut h);
                    ((n * 100.0).round() as i64).hash(&mut h);
                }
                ExprValue::Text(s) => {
                    1u8.hash(&mut h);
                    s.hash(&mut h);
                }
                ExprValue::Bool(v) => {
                    2u8.hash(&mut h);
                    v.hash(&mut h);
                }
            }
        }
    }

    // Hash active animations if motion is enabled
    if !ctx.reduce_motion && !pkg.animations.is_empty() {
        for anim in &pkg.animations {
            let val = eval_animation_value(anim, ctx);
            ((val * 1000.0).round() as i64).hash(&mut h);
        }
    }

    // Hash chart or live media thumbnail state if present in the layout tree
    hash_dynamic_layers(&pkg.layout, ctx, &mut h);

    h.finish()
}

fn hash_dynamic_layers<H: Hasher>(node: &LayerNode, ctx: &WidgetDataContext<'_>, h: &mut H) {
    match node.kind {
        LayerKind::Chart => {
            let (samples, _, is_audio) = ctx.chart_samples(node.chart_source.as_deref());
            samples.len().hash(h);
            for &s in samples {
                ((s * 100.0).round() as i32).hash(h);
            }
            if is_audio {
                for &p in ctx.audio_peak_caps {
                    ((p * 100.0).round() as i32).hash(h);
                }
            }
        }
        LayerKind::Image if node.image_source.as_deref() == Some("media.thumbnail") => {
            ctx.smtc.has_session.hash(h);
            ctx.smtc.thumbnail_key.hash(h);
        }
        _ => {}
    }
    for child in &node.children {
        hash_dynamic_layers(child, ctx, h);
    }
}

// ============================================================================
// Declarative Direct2D + DirectWrite Package Renderer
// ============================================================================

/// Evaluates all bindings & animations of `pkg` against `ctx` and renders the entire
/// declarative scene graph onto `canvas`, returning physical-pixel `WidgetHitZone`s.
#[allow(clippy::too_many_arguments)]
pub fn render_package(
    canvas: &DesktopD2dCanvas,
    pkg: &WidgetPackage,
    inst: &DesktopWidgetInstanceConfig,
    palette: &WidgetPalette,
    ctx: &WidgetDataContext<'_>,
    dpi: u32,
    card_hovered: bool,
    hovered_zone: Option<usize>,
) -> Vec<WidgetHitZone> {
    let mut evaluated_bindings: HashMap<(&str, &str), ExprValue> =
        HashMap::with_capacity(pkg.bindings.len());
    for b in &pkg.bindings {
        if let Ok(compiled) = CompiledExpr::parse(&b.expr) {
            let val = compiled.eval(ctx);
            evaluated_bindings.insert((b.target_layer.as_str(), b.property.as_str()), val);
        }
    }

    let mut evaluated_anims: HashMap<(&str, &str), f32> =
        HashMap::with_capacity(pkg.animations.len());
    if !ctx.reduce_motion {
        for anim in &pkg.animations {
            let val = eval_animation_value(anim, ctx);
            evaluated_anims.insert((anim.target_layer.as_str(), anim.property.as_str()), val);
        }
    }

    let root_w = if pkg.layout.width > 1.0 {
        pkg.layout.width
    } else {
        pkg.manifest.default_width as f32
    };
    let root_h = if pkg.layout.height > 1.0 {
        pkg.layout.height
    } else {
        pkg.manifest.default_height as f32
    };

    // Draw Sora Aura card chrome behind the declarative tree unless the package provides its own
    // full-bleed background layer.
    if !layout_has_own_card_background(&pkg.layout, root_w, root_h) {
        let alert_pulse = ctx.timer.alert_pulse_alpha_at(ctx.anim_t);
        draw_styled_card_chrome(
            canvas,
            root_w,
            root_h,
            inst.style,
            palette,
            inst.opacity,
            card_hovered,
            inst.surface_effect,
            ctx.anim_t,
            ctx.audio_energy(),
            alert_pulse,
        );
    }

    let mut state = RenderState {
        canvas,
        pkg,
        inst,
        palette,
        ctx,
        dpi,
        hovered_zone,
        bindings: &evaluated_bindings,
        anims: &evaluated_anims,
        zones: Vec::new(),
    };

    state.render_node(&pkg.layout, 1.0, Matrix3x2::identity());
    state.zones
}

fn layout_has_own_card_background(root: &LayerNode, root_w: f32, root_h: f32) -> bool {
    if root.fill.is_some() || root.gradient_start.is_some() {
        return true;
    }
    root.children.iter().any(|c| {
        matches!(c.kind, LayerKind::Shape | LayerKind::Gradient)
            && (c.id == "bg" || c.id == "card_bg" || c.id == "background" || (c.width >= root_w * 0.88 && c.height >= root_h * 0.88))
    })
}

struct RenderState<'a> {
    canvas: &'a DesktopD2dCanvas,
    pkg: &'a WidgetPackage,
    inst: &'a DesktopWidgetInstanceConfig,
    palette: &'a WidgetPalette,
    ctx: &'a WidgetDataContext<'a>,
    dpi: u32,
    hovered_zone: Option<usize>,
    bindings: &'a HashMap<(&'a str, &'a str), ExprValue>,
    anims: &'a HashMap<(&'a str, &'a str), f32>,
    zones: Vec<WidgetHitZone>,
}

impl<'a> RenderState<'a> {
    fn bound_f32(&self, id: &str, prop: &str, default: f32) -> f32 {
        if let Some(&v) = self.anims.get(&(id, prop)) {
            return v;
        }
        if let Some(v) = self.bindings.get(&(id, prop)) {
            return v.as_number() as f32;
        }
        default
    }

    fn bound_bool(&self, id: &str, prop: &str, default: bool) -> bool {
        if let Some(v) = self.bindings.get(&(id, prop)) {
            return v.as_bool();
        }
        default
    }

    fn bound_text(&self, id: &str, prop: &str, default: Option<&'a str>) -> Option<String> {
        if let Some(v) = self.bindings.get(&(id, prop)) {
            return Some(v.as_text());
        }
        default.map(ToString::to_string)
    }

    fn resolve_color(&self, token: Option<&str>, fallback: D2D1_COLOR_F, opacity: f32) -> D2D1_COLOR_F {
        let base = match token {
            Some(raw) => resolve_color_token(raw, self.pkg, self.palette, self.inst.opacity)
                .unwrap_or(fallback),
            None => fallback,
        };
        with_alpha(base, (base.a * opacity).clamp(0.0, 1.0))
    }

    fn render_node(&mut self, node: &'a LayerNode, parent_opacity: f32, parent_xform: Matrix3x2) {
        let id = node.id.as_str();
        let visible = self.bound_bool(id, "visible", node.visible);
        if !visible {
            return;
        }

        let local_opacity = self.bound_f32(id, "opacity", node.opacity).clamp(0.0, 1.0);
        let eff_opacity = (parent_opacity * local_opacity).clamp(0.0, 1.0);
        if eff_opacity <= 0.001 {
            return;
        }

        let x = self.bound_f32(id, "x", node.x);
        let y = self.bound_f32(id, "y", node.y);
        let w = self.bound_f32(id, "width", node.width).max(0.0);
        let h = self.bound_f32(id, "height", node.height).max(0.0);
        let rot = self.bound_f32(id, "rotation_deg", node.rotation_deg);

        match node.kind {
            LayerKind::Group => {
                let mut local = Matrix3x2::identity();
                if x.abs() > 0.001 || y.abs() > 0.001 {
                    local = matrix_mul(matrix_translation(x, y), local);
                }
                if rot.abs() > 0.001 {
                    let cx = w * 0.5;
                    let cy = h * 0.5;
                    local = matrix_mul(matrix_rotation_deg(rot, cx, cy), local);
                }
                let combined = matrix_mul(local, parent_xform);
                unsafe {
                    self.canvas.dc_rt.SetTransform(&combined);
                }
                for child in &node.children {
                    self.render_node(child, eff_opacity, combined);
                }
                unsafe {
                    self.canvas.dc_rt.SetTransform(&parent_xform);
                }
            }
            LayerKind::Mask => {
                let rect = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w.max(1.0),
                    bottom: y + h.max(1.0),
                };
                let radius = self
                    .bound_f32(id, "radius", node.radius.unwrap_or(self.pkg.style.radius))
                    .max(0.0);
                unsafe {
                    self.canvas.dc_rt.SetTransform(&parent_xform);
                    let mask_geom: Option<ID2D1Geometry> = if node.shape == Some(ShapeKind::Ellipse) {
                        let ell = D2D1_ELLIPSE {
                            point: Vector2::new(x + w * 0.5, y + h * 0.5),
                            radiusX: (w * 0.5).max(1.0),
                            radiusY: (h * 0.5).max(1.0),
                        };
                        self.canvas
                            .d2d_factory
                            .CreateEllipseGeometry(&ell)
                            .ok()
                            .and_then(|g| g.cast::<ID2D1Geometry>().ok())
                    } else {
                        let rr = D2D1_ROUNDED_RECT {
                            rect,
                            radiusX: radius,
                            radiusY: radius,
                        };
                        self.canvas
                            .d2d_factory
                            .CreateRoundedRectangleGeometry(&rr)
                            .ok()
                            .and_then(|g| g.cast::<ID2D1Geometry>().ok())
                    };

                    if let Some(geom) = mask_geom
                        && let Ok(layer) = self.canvas.dc_rt.CreateLayer(None)
                    {
                        let params = D2D1_LAYER_PARAMETERS {
                            contentBounds: rect,
                            geometricMask: std::mem::ManuallyDrop::new(Some(geom)),
                            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                            maskTransform: Matrix3x2::identity(),
                            opacity: eff_opacity,
                            opacityBrush: std::mem::ManuallyDrop::new(None),
                            layerOptions: D2D1_LAYER_OPTIONS_NONE,
                        };
                        self.canvas.dc_rt.PushLayer(&params, &layer);
                        for child in &node.children {
                            self.render_node(child, 1.0, parent_xform);
                        }
                        self.canvas.dc_rt.PopLayer();
                        let mut params = params;
                        std::mem::ManuallyDrop::drop(&mut params.geometricMask);
                        std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
                    } else {
                        for child in &node.children {
                            self.render_node(child, eff_opacity, parent_xform);
                        }
                    }
                }
            }
            LayerKind::Shape => {
                self.render_shape(node, x, y, w, h, rot, eff_opacity, parent_xform);
            }
            LayerKind::Gradient => {
                self.render_gradient(node, x, y, w, h, eff_opacity, parent_xform);
            }
            LayerKind::Text => {
                self.render_text(node, x, y, w, h, rot, eff_opacity, parent_xform);
            }
            LayerKind::Progress => {
                self.render_progress(node, x, y, w, h, eff_opacity, parent_xform);
            }
            LayerKind::Chart => {
                self.render_chart(node, x, y, w, h, eff_opacity, parent_xform);
            }
            LayerKind::Image => {
                self.render_image(node, x, y, w, h, eff_opacity, parent_xform);
            }
            LayerKind::HitZone => {
                self.render_hitzone(node, x, y, w, h, eff_opacity, parent_xform);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_shape(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rot: f32,
        opacity: f32,
        parent_xform: Matrix3x2,
    ) {
        let id = node.id.as_str();
        let shape = node.shape.unwrap_or(ShapeKind::RoundedRect);
        let fill_tok = self.bound_text(id, "fill", node.fill.as_deref());
        let stroke_tok = self.bound_text(id, "stroke", node.stroke.as_deref());
        let stroke_w = self
            .bound_f32(id, "stroke_width", node.stroke_width.unwrap_or(1.5))
            .max(0.5);
        let radius = self
            .bound_f32(id, "radius", node.radius.unwrap_or(self.pkg.style.radius))
            .max(0.0);

        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let has_rot = rot.abs() > 0.001 && !matches!(shape, ShapeKind::Needle);
        if has_rot {
            let combined = matrix_mul(matrix_rotation_deg(rot, cx, cy), parent_xform);
            unsafe {
                self.canvas.dc_rt.SetTransform(&combined);
            }
        }

        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };

        match shape {
            ShapeKind::Rect => {
                if let Some(ref f) = fill_tok {
                    let col = self.resolve_color(Some(f.as_str()), self.palette.primary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas.dc_rt.FillRectangle(&rect, &b);
                        }
                    }
                }
                if let Some(ref s) = stroke_tok {
                    let col = self.resolve_color(Some(s.as_str()), self.palette.secondary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas.dc_rt.DrawRectangle(&rect, &b, stroke_w, None);
                        }
                    }
                }
            }
            ShapeKind::RoundedRect => {
                let r = radius.min(w * 0.5).min(h * 0.5);
                let rr = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: r,
                    radiusY: r,
                };
                if let Some(ref f) = fill_tok {
                    let col = self.resolve_color(Some(f.as_str()), self.palette.primary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas.dc_rt.FillRoundedRectangle(&rr, &b);
                        }
                    }
                }
                if let Some(ref s) = stroke_tok {
                    let col = self.resolve_color(Some(s.as_str()), self.palette.secondary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas
                                .dc_rt
                                .DrawRoundedRectangle(&rr, &b, stroke_w, None);
                        }
                    }
                }
            }
            ShapeKind::Ellipse => {
                let ell = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: (w * 0.5).max(0.5),
                    radiusY: (h * 0.5).max(0.5),
                };
                if let Some(ref f) = fill_tok {
                    let col = self.resolve_color(Some(f.as_str()), self.palette.primary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas.dc_rt.FillEllipse(&ell, &b);
                        }
                    }
                }
                if let Some(ref s) = stroke_tok {
                    let col = self.resolve_color(Some(s.as_str()), self.palette.secondary, opacity);
                    if let Ok(b) = self.canvas.solid_brush(col) {
                        unsafe {
                            self.canvas.dc_rt.DrawEllipse(&ell, &b, stroke_w, None);
                        }
                    }
                }
            }
            ShapeKind::Line => {
                let col = self.resolve_color(
                    stroke_tok.as_deref().or(fill_tok.as_deref()),
                    self.palette.secondary,
                    opacity,
                );
                if let Ok(b) = self.canvas.solid_brush(col) {
                    unsafe {
                        self.canvas.dc_rt.DrawLine(
                            Vector2::new(x, y),
                            Vector2::new(x + w, y + h),
                            &b,
                            stroke_w,
                            Some(&self.canvas.round_stroke),
                        );
                    }
                }
            }
            ShapeKind::Arc => {
                let r = (w.min(h) * 0.5 - stroke_w).max(2.0);
                let ratio = self
                    .bound_f32(id, "progress_value", node.progress_value.unwrap_or(0.75))
                    .clamp(0.0, 1.0);
                let col = self.resolve_color(
                    stroke_tok.as_deref().or(fill_tok.as_deref()),
                    self.palette.primary,
                    opacity,
                );
                self.canvas
                    .draw_arc(cx, cy, r, -FRAC_PI_2, -FRAC_PI_2 + ratio * TAU, stroke_w, col);
            }
            ShapeKind::Ring => {
                let r = (w.min(h) * 0.5 - stroke_w * 0.5).max(2.0);
                let ell = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: r,
                    radiusY: r,
                };
                let col = self.resolve_color(
                    stroke_tok.as_deref().or(fill_tok.as_deref()),
                    with_alpha(self.palette.secondary, 0.45),
                    opacity,
                );
                if let Ok(b) = self.canvas.solid_brush(col) {
                    unsafe {
                        self.canvas.dc_rt.DrawEllipse(&ell, &b, stroke_w, None);
                    }
                }
            }
            ShapeKind::Needle => {
                let r = (w.min(h) * 0.44).max(4.0);
                let ang = (rot - 90.0).to_radians();
                let tip = Vector2::new(cx + r * ang.cos(), cy + r * ang.sin());
                let tail = Vector2::new(cx - r * 0.14 * ang.cos(), cy - r * 0.14 * ang.sin());
                let col = self.resolve_color(
                    stroke_tok.as_deref().or(fill_tok.as_deref()),
                    COL_TEXT_PRIMARY,
                    opacity,
                );
                if let Ok(b) = self.canvas.solid_brush(col) {
                    unsafe {
                        self.canvas.dc_rt.DrawLine(
                            tail,
                            tip,
                            &b,
                            stroke_w.max(1.4),
                            Some(&self.canvas.round_stroke),
                        );
                    }
                }
            }
            ShapeKind::TickRing => {
                let outer_r = (w.min(h) * 0.48).max(8.0);
                let major_col = self.resolve_color(
                    stroke_tok.as_deref().or(fill_tok.as_deref()),
                    with_alpha(COL_TEXT_PRIMARY, 0.78),
                    opacity,
                );
                let minor_col = with_alpha(major_col, major_col.a * 0.42);
                if let (Ok(maj_b), Ok(min_b)) = (
                    self.canvas.solid_brush(major_col),
                    self.canvas.solid_brush(minor_col),
                ) {
                    unsafe {
                        for i in 0..60 {
                            let is_major = i % 5 == 0;
                            let ang = (i as f32 / 60.0) * TAU - FRAC_PI_2;
                            let inner_r = if is_major {
                                outer_r - (outer_r * 0.14).clamp(4.0, 9.0)
                            } else {
                                outer_r - (outer_r * 0.06).clamp(2.0, 4.5)
                            };
                            let p0 = Vector2::new(cx + inner_r * ang.cos(), cy + inner_r * ang.sin());
                            let p1 = Vector2::new(cx + outer_r * ang.cos(), cy + outer_r * ang.sin());
                            let brush = if is_major { &maj_b } else { &min_b };
                            let sw = if is_major {
                                stroke_w.max(1.5)
                            } else {
                                (stroke_w * 0.6).max(0.8)
                            };
                            self.canvas
                                .dc_rt
                                .DrawLine(p0, p1, brush, sw, Some(&self.canvas.round_stroke));
                        }
                    }
                }
            }
        }

        if has_rot {
            unsafe {
                self.canvas.dc_rt.SetTransform(&parent_xform);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_gradient(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        _parent_xform: Matrix3x2,
    ) {
        let id = node.id.as_str();
        let start_tok = self.bound_text(id, "gradient_start", node.gradient_start.as_deref());
        let end_tok = self.bound_text(id, "gradient_end", node.gradient_end.as_deref());
        let c0 = self.resolve_color(
            start_tok.as_deref().or(node.fill.as_deref()),
            self.palette.primary,
            opacity,
        );
        let c1 = self.resolve_color(end_tok.as_deref(), self.palette.secondary, opacity);
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let radius = self
            .bound_f32(id, "radius", node.radius.unwrap_or(self.pkg.style.radius))
            .max(0.0);

        if node.shape == Some(ShapeKind::Ellipse) {
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            if let Ok(rad) = self.canvas.radial_gradient(
                Vector2::new(cx, cy),
                (w * 0.5).max(1.0),
                (h * 0.5).max(1.0),
                c0,
                c1,
            ) {
                let ell = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: (w * 0.5).max(1.0),
                    radiusY: (h * 0.5).max(1.0),
                };
                unsafe {
                    self.canvas.dc_rt.FillEllipse(&ell, &rad);
                }
            }
            return;
        }

        let angle_deg = node.gradient_angle.unwrap_or(90.0);
        let rad = angle_deg.to_radians();
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let dx = rad.cos() * w * 0.5;
        let dy = rad.sin() * h * 0.5;
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: c0,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: c1,
            },
        ];
        if let Ok(grad) = self.canvas.linear_gradient_stops(
            Vector2::new(cx - dx, cy - dy),
            Vector2::new(cx + dx, cy + dy),
            &stops,
        ) {
            unsafe {
                if radius > 0.5 {
                    let r = radius.min(w * 0.5).min(h * 0.5);
                    let rr = D2D1_ROUNDED_RECT {
                        rect,
                        radiusX: r,
                        radiusY: r,
                    };
                    self.canvas.dc_rt.FillRoundedRectangle(&rr, &grad);
                } else {
                    self.canvas.dc_rt.FillRectangle(&rect, &grad);
                }
            }
        }

        // Optional border stroke on gradient card
        if let Some(ref s) = node.stroke {
            let stroke_col = self.resolve_color(Some(s.as_str()), self.palette.secondary, opacity);
            let sw = node.stroke_width.unwrap_or(self.pkg.style.border_width).max(0.5);
            if let Ok(sb) = self.canvas.solid_brush(stroke_col) {
                unsafe {
                    if radius > 0.5 {
                        let r = radius.min(w * 0.5).min(h * 0.5);
                        let rr = D2D1_ROUNDED_RECT {
                            rect,
                            radiusX: r,
                            radiusY: r,
                        };
                        self.canvas.dc_rt.DrawRoundedRectangle(&rr, &sb, sw, None);
                    } else {
                        self.canvas.dc_rt.DrawRectangle(&rect, &sb, sw, None);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rot: f32,
        opacity: f32,
        parent_xform: Matrix3x2,
    ) {
        let id = node.id.as_str();
        let Some(text) = self.bound_text(id, "text", node.text.as_deref()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let font_size = self
            .bound_f32(id, "font_size", node.font_size.unwrap_or(14.0))
            .clamp(7.0, 140.0);
        let weight = node.font_weight.unwrap_or(500).clamp(100, 950);
        let align = match node.align.as_deref().unwrap_or("left") {
            "center" | "middle" => TextAlign::Center,
            "right" | "trailing" | "end" => TextAlign::Trailing,
            _ => TextAlign::Leading,
        };
        let fill_tok = self.bound_text(id, "fill", node.fill.as_deref());
        let color = self.resolve_color(fill_tok.as_deref(), COL_TEXT_PRIMARY, opacity);
        let minimal_shadow = self.inst.style == DesktopWidgetStyle::MinimalFloating;
        let family = if node.tabular && font_size <= 13.5 && !self.pkg.style.mono_font.is_empty() {
            self.pkg.style.mono_font.as_str()
        } else {
            self.pkg.style.font_family.as_str()
        };

        let Ok(fmt) = create_dynamic_text_format(
            self.canvas,
            family,
            weight,
            node.italic,
            font_size,
        ) else {
            return;
        };

        let max_w = if w > 1.0 {
            w
        } else {
            self.pkg.manifest.default_width as f32
        };
        let max_h = if h > 1.0 { h } else { (font_size * 1.35).max(16.0) };

        if rot.abs() > 0.001 {
            let cx = x + max_w * 0.5;
            let cy = y + max_h * 0.5;
            let combined = matrix_mul(matrix_rotation_deg(rot, cx, cy), parent_xform);
            unsafe {
                self.canvas.dc_rt.SetTransform(&combined);
            }
            self.canvas.draw_text_str(
                &fmt,
                &text,
                x,
                y,
                max_w,
                max_h,
                align,
                true,
                color,
                minimal_shadow,
            );
            unsafe {
                self.canvas.dc_rt.SetTransform(&parent_xform);
            }
        } else {
            self.canvas.draw_text_str(
                &fmt,
                &text,
                x,
                y,
                max_w,
                max_h,
                align,
                true,
                color,
                minimal_shadow,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_progress(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        _parent_xform: Matrix3x2,
    ) {
        let id = node.id.as_str();
        let ratio = self
            .bound_f32(id, "progress_value", node.progress_value.unwrap_or(0.5))
            .clamp(0.0, 1.0);
        let style = node.progress_style.unwrap_or(ProgressStyle::Bar);
        let start_col = self.resolve_color(
            node.gradient_start.as_deref().or(node.fill.as_deref()),
            self.palette.primary,
            opacity,
        );
        let end_col = self.resolve_color(
            node.gradient_end.as_deref(),
            self.palette.secondary,
            opacity,
        );
        let track_col = self.resolve_color(
            node.stroke.as_deref(),
            rgba_f(255, 255, 255, 0.14),
            opacity,
        );
        let sw = node.stroke_width.unwrap_or(5.0).max(2.0);
        let minimal = self.inst.style == DesktopWidgetStyle::MinimalFloating;

        match style {
            ProgressStyle::Bar => {
                let rect = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w.max(4.0),
                    bottom: y + h.max(3.0),
                };
                self.canvas
                    .draw_progress_bar(rect, ratio, start_col, end_col, minimal);
            }
            ProgressStyle::Ring => {
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let r = (w.min(h) * 0.5 - sw * 0.5).max(4.0);
                let ell = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: r,
                    radiusY: r,
                };
                if let Ok(tb) = self.canvas.solid_brush(track_col) {
                    unsafe {
                        self.canvas.dc_rt.DrawEllipse(&ell, &tb, sw, None);
                    }
                }
                if ratio > 0.002 {
                    self.canvas
                        .draw_arc(cx, cy, r, -FRAC_PI_2, -FRAC_PI_2 + ratio * TAU, sw, start_col);
                }
            }
            ProgressStyle::Arc => {
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let r = (w.min(h) * 0.5 - sw * 0.5).max(4.0);
                let start = 150.0f32.to_radians();
                let full_sweep = 240.0f32.to_radians();
                self.canvas
                    .draw_arc(cx, cy, r, start, start + full_sweep, sw, track_col);
                if ratio > 0.002 {
                    self.canvas
                        .draw_arc(cx, cy, r, start, start + ratio * full_sweep, sw, start_col);
                }
            }
            ProgressStyle::Segmented => {
                let segs = 12usize;
                let gap = 3.0f32;
                let seg_w = ((w - gap * (segs as f32 - 1.0)) / segs as f32).max(2.0);
                let lit = (ratio * segs as f32).round() as usize;
                let r = (h * 0.35).min(3.0);
                if let (Ok(lit_b), Ok(dim_b)) = (
                    self.canvas.solid_brush(start_col),
                    self.canvas.solid_brush(track_col),
                ) {
                    unsafe {
                        for i in 0..segs {
                            let sx = x + i as f32 * (seg_w + gap);
                            let rr = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: sx,
                                    top: y,
                                    right: sx + seg_w,
                                    bottom: y + h.max(4.0),
                                },
                                radiusX: r,
                                radiusY: r,
                            };
                            let b = if i < lit { &lit_b } else { &dim_b };
                            self.canvas.dc_rt.FillRoundedRectangle(&rr, b);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_chart(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        _parent_xform: Matrix3x2,
    ) {
        let style = node.chart_style.unwrap_or(ChartStyle::Bars);
        let (samples, max_val, is_audio) = self.ctx.chart_samples(node.chart_source.as_deref());
        let primary = self.resolve_color(
            node.fill.as_deref().or(node.gradient_start.as_deref()),
            self.palette.primary,
            opacity,
        );
        let secondary = self.resolve_color(
            node.stroke.as_deref().or(node.gradient_end.as_deref()),
            self.palette.secondary,
            opacity,
        );
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w.max(8.0),
            bottom: y + h.max(8.0),
        };

        // Fallback idle baseline samples so charts always look intentional even with 0 history
        let fallback_samples = [0.12f32, 0.18, 0.24, 0.16, 0.28, 0.22, 0.15, 0.19];
        let data: &[f32] = if samples.len() >= 2 {
            samples
        } else {
            &fallback_samples
        };
        let denom = if samples.len() >= 2 {
            max_val.max(1e-4)
        } else {
            1.0
        };

        match style {
            ChartStyle::Sparkline => {
                self.canvas.draw_sparkline(
                    rect,
                    data,
                    denom,
                    secondary,
                    with_alpha(primary, 0.34 * opacity),
                    with_alpha(primary, 0.02 * opacity),
                );
            }
            ChartStyle::Bars => {
                let count = data.len().clamp(1, 32);
                let gap = 2.0f32;
                let bw = ((w - gap * (count as f32 - 1.0)) / count as f32).max(2.0);
                let Ok(grad) = self.canvas.vertical_gradient(y, y + h, secondary, primary) else {
                    return;
                };
                let peak_brush = self.canvas.solid_brush(with_alpha(COL_TEXT_PRIMARY, 0.85 * opacity)).ok();
                unsafe {
                    for (i, &val) in data.iter().take(count).enumerate() {
                        let norm = (val / denom).clamp(0.04, 1.0);
                        let bh = (norm * h).max(2.0);
                        let bx = x + i as f32 * (bw + gap);
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: y + h - bh,
                                right: bx + bw,
                                bottom: y + h,
                            },
                            radiusX: (bw * 0.4).min(3.0),
                            radiusY: (bw * 0.4).min(3.0),
                        };
                        self.canvas.dc_rt.FillRoundedRectangle(&rr, &grad);

                        if is_audio
                            && i < self.ctx.audio_peak_caps.len()
                            && let Some(ref pb) = peak_brush
                        {
                            let cap_y = y + h - (self.ctx.audio_peak_caps[i].clamp(0.04, 1.0) * h);
                            let cap_r = D2D_RECT_F {
                                left: bx,
                                top: (cap_y - 2.0).max(y),
                                right: bx + bw,
                                bottom: cap_y.max(y + 1.5),
                            };
                            self.canvas.dc_rt.FillRectangle(&cap_r, pb);
                        }
                    }
                }
            }
            ChartStyle::MirroredWave => {
                let count = data.len().clamp(1, 32);
                let gap = 2.0f32;
                let bw = ((w - gap * (count as f32 - 1.0)) / count as f32).max(2.0);
                let mid_y = y + h * 0.5;
                let Ok(grad) = self.canvas.horizontal_gradient(x, x + w, primary, secondary) else {
                    return;
                };
                unsafe {
                    for (i, &val) in data.iter().take(count).enumerate() {
                        let norm = (val / denom).clamp(0.05, 1.0);
                        let half_h = (norm * h * 0.48).max(1.5);
                        let bx = x + i as f32 * (bw + gap);
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: bx,
                                top: mid_y - half_h,
                                right: bx + bw,
                                bottom: mid_y + half_h,
                            },
                            radiusX: (bw * 0.5).min(3.0),
                            radiusY: (bw * 0.5).min(3.0),
                        };
                        self.canvas.dc_rt.FillRoundedRectangle(&rr, &grad);
                    }
                }
            }
            ChartStyle::Radial => {
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let base_r = (w.min(h) * 0.26).max(8.0);
                let max_ext = (w.min(h) * 0.22).max(6.0);
                let count = data.len().clamp(8, 32);
                if let Ok(b) = self.canvas.solid_brush(secondary) {
                    unsafe {
                        for (i, &val) in data.iter().take(count).enumerate() {
                            let norm = (val / denom).clamp(0.06, 1.0);
                            let ang = (i as f32 / count as f32) * TAU - FRAC_PI_2;
                            let r0 = base_r;
                            let r1 = base_r + norm * max_ext;
                            self.canvas.dc_rt.DrawLine(
                                Vector2::new(cx + r0 * ang.cos(), cy + r0 * ang.sin()),
                                Vector2::new(cx + r1 * ang.cos(), cy + r1 * ang.sin()),
                                &b,
                                2.4,
                                Some(&self.canvas.round_stroke),
                            );
                        }
                    }
                }
            }
            ChartStyle::Orbit => {
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let r = (w.min(h) * 0.36).max(10.0);
                let energy = self.ctx.audio_energy();
                let ring = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: r * (1.0 + energy * 0.12),
                    radiusY: r * (1.0 + energy * 0.12),
                };
                if let Ok(rb) = self.canvas.solid_brush(with_alpha(primary, 0.55 * opacity)) {
                    unsafe {
                        self.canvas.dc_rt.DrawEllipse(&ring, &rb, 1.8, None);
                    }
                }
                let count = data.len().clamp(4, 16);
                if let Ok(nb) = self.canvas.solid_brush(secondary) {
                    unsafe {
                        for (i, &val) in data.iter().take(count).enumerate() {
                            let norm = (val / denom).clamp(0.05, 1.0);
                            let ang = (i as f32 / count as f32) * TAU + self.ctx.anim_t * 0.8;
                            let dist = r * (0.78 + norm * 0.34);
                            let dot = D2D1_ELLIPSE {
                                point: Vector2::new(cx + dist * ang.cos(), cy + dist * ang.sin()),
                                radiusX: 2.0 + norm * 3.5,
                                radiusY: 2.0 + norm * 3.5,
                            };
                            self.canvas.dc_rt.FillEllipse(&dot, &nb);
                        }
                    }
                }
            }
            ChartStyle::Ribbon => {
                let count = data.len().clamp(2, 32);
                let step = w / (count - 1) as f32;
                let mid_y = y + h * 0.55;
                unsafe {
                    if let Ok(geom) = self.canvas.d2d_factory.CreatePathGeometry()
                        && let Ok(sink) = geom.Open()
                    {
                        let p0 = Vector2::new(x, mid_y - (data[0] / denom).clamp(0.0, 1.0) * h * 0.45);
                        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
                        for (i, &val) in data.iter().take(count).enumerate().skip(1) {
                            let px = x + i as f32 * step;
                            let py = mid_y - (val / denom).clamp(0.0, 1.0) * h * 0.45;
                            sink.AddLine(Vector2::new(px, py));
                        }
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        if sink.Close().is_ok()
                            && let Ok(grad) =
                                self.canvas.horizontal_gradient(x, x + w, primary, secondary)
                        {
                            self.canvas.dc_rt.DrawGeometry(
                                &geom,
                                &grad,
                                2.6,
                                Some(&self.canvas.round_stroke),
                            );
                        }
                    }
                }
            }
            ChartStyle::Skyline => {
                let count = data.len().clamp(2, 32);
                let step = w / count as f32;
                unsafe {
                    if let Ok(geom) = self.canvas.d2d_factory.CreatePathGeometry()
                        && let Ok(sink) = geom.Open()
                    {
                        sink.BeginFigure(Vector2::new(x, y + h), D2D1_FIGURE_BEGIN_FILLED);
                        for (i, &val) in data.iter().take(count).enumerate() {
                            let norm = (val / denom).clamp(0.04, 1.0);
                            let top_y = y + h - norm * h;
                            let x0 = x + i as f32 * step;
                            sink.AddLine(Vector2::new(x0, top_y));
                            sink.AddLine(Vector2::new(x0 + step, top_y));
                        }
                        sink.AddLine(Vector2::new(x + w, y + h));
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if sink.Close().is_ok()
                            && let Ok(grad) = self.canvas.vertical_gradient(
                                y,
                                y + h,
                                with_alpha(secondary, 0.78 * opacity),
                                with_alpha(primary, 0.12 * opacity),
                            )
                        {
                            self.canvas.dc_rt.FillGeometry(&geom, &grad, None);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_image(
        &self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        _parent_xform: Matrix3x2,
    ) {
        let id = node.id.as_str();
        let src = self.bound_text(id, "image_source", node.image_source.as_deref());
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w.max(4.0),
            bottom: y + h.max(4.0),
        };
        let radius = node.radius.unwrap_or(8.0).min(w * 0.5).min(h * 0.5);

        if src.as_deref() == Some("media.thumbnail") {
            if let Some(thumb) = self.ctx.smtc.thumbnail_bgra.as_ref()
                && self.ctx.smtc.has_session
            {
                self.canvas.draw_bgra_rounded_bitmap(
                    rect,
                    radius,
                    thumb.width,
                    thumb.height,
                    &thumb.bgra,
                );
                return;
            }
            // Fallback stylized vinyl disc placeholder when no cover art is active
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let r = (w.min(h) * 0.46).max(6.0);
            if let Ok(bg) = self
                .canvas
                .solid_brush(with_alpha(self.palette.primary, 0.22 * opacity))
            {
                let rr = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: radius,
                    radiusY: radius,
                };
                unsafe {
                    self.canvas.dc_rt.FillRoundedRectangle(&rr, &bg);
                }
            }
            if let Ok(ring) = self
                .canvas
                .solid_brush(with_alpha(self.palette.secondary, 0.55 * opacity))
            {
                let ell = D2D1_ELLIPSE {
                    point: Vector2::new(cx, cy),
                    radiusX: r * 0.65,
                    radiusY: r * 0.65,
                };
                unsafe {
                    self.canvas.dc_rt.DrawEllipse(&ell, &ring, 1.5, None);
                }
            }
            return;
        }

        let Some(ref path) = src else {
            return;
        };
        let bytes = if path == "preview.png" {
            self.pkg.preview_png.as_deref()
        } else {
            self.pkg.assets.get(path.as_str()).map(Vec::as_slice)
        };
        let Some(raw) = bytes else {
            return;
        };
        let Ok(img) = image::load_from_memory(raw) else {
            return;
        };
        let rgba = img.to_rgba8();
        let (iw, ih) = rgba.dimensions();
        let mut bgra = Vec::with_capacity((iw as usize) * (ih as usize) * 4);
        for px in rgba.pixels() {
            bgra.push(px[2]);
            bgra.push(px[1]);
            bgra.push(px[0]);
            bgra.push((f32::from(px[3]) * opacity).round().clamp(0.0, 255.0) as u8);
        }
        self.canvas
            .draw_bgra_rounded_bitmap(rect, radius, iw, ih, &bgra);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_hitzone(
        &mut self,
        node: &'a LayerNode,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        opacity: f32,
        parent_xform: Matrix3x2,
    ) {
        let Some(action_str) = node.action.as_deref() else {
            return;
        };
        let Some(action) = parse_action_kind(action_str) else {
            return;
        };

        let zone_idx = self.zones.len();
        let is_hovered = self.hovered_zone == Some(zone_idx);

        // Transform the local hit rect into root DIP coordinates before converting to physical px.
        let tx = parent_xform.m31 + x;
        let ty = parent_xform.m32 + y;
        let phys_rect = D2D_RECT_F {
            left: tx,
            top: ty,
            right: tx + w.max(4.0),
            bottom: ty + h.max(4.0),
        };
        let (px, py, pw, ph) = dip_rect_to_phys(phys_rect, self.dpi, self.inst.scale);
        self.zones.push(WidgetHitZone {
            x: px,
            y: py,
            w: pw,
            h: ph,
            action,
        });

        // Draw subtle interactive pill highlight + icon/label if provided
        let local_rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w.max(4.0),
            bottom: y + h.max(4.0),
        };
        let r = node.radius.unwrap_or((h * 0.45).min(10.0));
        if is_hovered || node.fill.is_some() {
            let fill = if is_hovered {
                with_alpha(self.palette.glow, 0.28 * opacity)
            } else {
                self.resolve_color(node.fill.as_deref(), rgba_f(255, 255, 255, 0.08), opacity)
            };
            if let Ok(fb) = self.canvas.solid_brush(fill) {
                let rr = D2D1_ROUNDED_RECT {
                    rect: local_rect,
                    radiusX: r,
                    radiusY: r,
                };
                unsafe {
                    self.canvas.dc_rt.FillRoundedRectangle(&rr, &fb);
                }
            }
        }
        if let Some(ref label) = node.text
            && !label.is_empty()
        {
            let col = self.resolve_color(node.stroke.as_deref(), COL_TEXT_PRIMARY, opacity);
            self.canvas.draw_text_str(
                &self.canvas.fmt_label_9_5,
                label,
                x,
                y,
                w,
                h,
                TextAlign::Center,
                false,
                col,
                false,
            );
        }
    }
}

// ============================================================================
// Helpers: Actions, Animations, Colors, Fonts, Formatting, Vietnamese Lunar
// ============================================================================

fn parse_action_kind(raw: &str) -> Option<WidgetActionKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "media.play_pause" | "media.toggle" | "play_pause" => {
            Some(WidgetActionKind::Media(DesktopMediaAction::PlayPause))
        }
        "media.next" | "next" => Some(WidgetActionKind::Media(DesktopMediaAction::Next)),
        "media.prev" | "media.previous" | "prev" => {
            Some(WidgetActionKind::Media(DesktopMediaAction::Prev))
        }
        "timer.toggle" | "timer.play_pause" => {
            Some(WidgetActionKind::Timer(DesktopTimerAction::Toggle))
        }
        "timer.start" => Some(WidgetActionKind::Timer(DesktopTimerAction::Start)),
        "timer.pause" => Some(WidgetActionKind::Timer(DesktopTimerAction::Pause)),
        "timer.reset" => Some(WidgetActionKind::Timer(DesktopTimerAction::Reset)),
        "timer.add_1m" | "timer.add_1" => Some(WidgetActionKind::TimerAddMinutes(1)),
        "timer.add_5m" | "timer.add_5" => Some(WidgetActionKind::TimerAddMinutes(5)),
        "calendar.prev_month" | "calendar.prev" => Some(WidgetActionKind::CalendarPrevMonth),
        "calendar.next_month" | "calendar.next" => Some(WidgetActionKind::CalendarNextMonth),
        "calendar.reset_month" | "calendar.today" => Some(WidgetActionKind::CalendarResetMonth),
        "weather.refresh" | "refresh_weather" => Some(WidgetActionKind::WeatherRefresh),
        _ => None,
    }
}

fn eval_animation_value(anim: &WidgetAnimation, ctx: &WidgetDataContext<'_>) -> f32 {
    let from = anim.from.as_f64().unwrap_or(0.0) as f32;
    let to = anim.to.as_f64().unwrap_or(1.0) as f32;
    let dur_ms = (anim.duration_ms.max(1)) as f32;

    let raw_t = match anim.trigger {
        AnimationTrigger::Time => {
            let elapsed_ms = ctx.anim_t * 1000.0;
            if anim.repeat {
                (elapsed_ms % dur_ms) / dur_ms
            } else {
                (elapsed_ms / dur_ms).clamp(0.0, 1.0)
            }
        }
        AnimationTrigger::Audio => ctx.audio_energy().clamp(0.0, 1.0),
        AnimationTrigger::Hover => {
            if ctx.card_hovered {
                1.0
            } else {
                0.0
            }
        }
        AnimationTrigger::Event => ctx.timer.alert_pulse_alpha_at(ctx.anim_t).clamp(0.0, 1.0),
    };

    let eased = match anim.easing {
        AnimationEasing::Linear => raw_t,
        AnimationEasing::EaseIn => raw_t * raw_t,
        AnimationEasing::EaseOut => 1.0 - (1.0 - raw_t) * (1.0 - raw_t),
        AnimationEasing::EaseInOut => {
            if raw_t < 0.5 {
                2.0 * raw_t * raw_t
            } else {
                1.0 - (-2.0 * raw_t + 2.0).powi(2) * 0.5
            }
        }
        AnimationEasing::Pulse => 0.5 - 0.5 * (raw_t * TAU).cos(),
    };

    from + (to - from) * eased
}

fn resolve_color_token(
    raw: &str,
    pkg: &WidgetPackage,
    palette: &WidgetPalette,
    opacity_u8: u8,
) -> Option<D2D1_COLOR_F> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("transparent") || s.eq_ignore_ascii_case("none") {
        return Some(D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        });
    }
    let bg_scale = (f32::from(opacity_u8) / 255.0).clamp(0.10, 1.0);
    match s {
        "$accent" => parse_hex_color(&pkg.style.accent).or(Some(palette.primary)),
        "$accent_secondary" => {
            parse_hex_color(&pkg.style.accent_secondary).or(Some(palette.secondary))
        }
        "$text_primary" => parse_hex_color(&pkg.style.text_primary).or(Some(COL_TEXT_PRIMARY)),
        "$text_muted" => parse_hex_color(&pkg.style.text_muted).or(Some(COL_TEXT_MUTED)),
        "$bg_top" => parse_hex_color(&pkg.style.bg_top).map(|c| with_alpha(c, (c.a * bg_scale).min(1.0))),
        "$bg_bottom" => {
            parse_hex_color(&pkg.style.bg_bottom).map(|c| with_alpha(c, (c.a * bg_scale).min(1.0)))
        }
        "$palette_primary" => Some(palette.primary),
        "$palette_secondary" => Some(palette.secondary),
        "$palette_glow" => Some(palette.glow),
        _ => parse_hex_color(s),
    }
}

/// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` into a `D2D1_COLOR_F`.
pub fn parse_hex_color(raw: &str) -> Option<D2D1_COLOR_F> {
    let hex = raw.trim().strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(rgba_f(r, g, b, 1.0))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(rgba_f(r, g, b, 1.0))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(rgba_f(r, g, b, f32::from(a) / 255.0))
        }
        _ => None,
    }
}

fn create_dynamic_text_format(
    canvas: &DesktopD2dCanvas,
    family: &str,
    weight: u16,
    italic: bool,
    size_dip: f32,
) -> Result<IDWriteTextFormat, String> {
    let family_name = if family.trim().is_empty() {
        "Segoe UI"
    } else {
        family.trim()
    };
    let mut wide: Vec<u16> = family_name.encode_utf16().collect();
    wide.push(0);
    let style = if italic {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    unsafe {
        let fmt = canvas
            .dwrite
            .CreateTextFormat(
                PCWSTR(wide.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT(i32::from(weight)),
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip,
                w!("en-US"),
            )
            .map_err(|e| format!("CreateTextFormat({family_name}, {size_dip}) failed: {e}"))?;
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        Ok(fmt)
    }
}

fn json_to_expr_value(v: &serde_json::Value) -> ExprValue {
    match v {
        serde_json::Value::Bool(b) => ExprValue::Bool(*b),
        serde_json::Value::Number(n) => ExprValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => ExprValue::Text(s.clone()),
        other => ExprValue::Text(other.to_string()),
    }
}

const fn is_leap_year_i32(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn weekday_en(w: chrono::Weekday) -> &'static str {
    match w {
        chrono::Weekday::Mon => "Monday",
        chrono::Weekday::Tue => "Tuesday",
        chrono::Weekday::Wed => "Wednesday",
        chrono::Weekday::Thu => "Thursday",
        chrono::Weekday::Fri => "Friday",
        chrono::Weekday::Sat => "Saturday",
        chrono::Weekday::Sun => "Sunday",
    }
}

const fn weekday_short_en(w: chrono::Weekday) -> &'static str {
    match w {
        chrono::Weekday::Mon => "MON",
        chrono::Weekday::Tue => "TUE",
        chrono::Weekday::Wed => "WED",
        chrono::Weekday::Thu => "THU",
        chrono::Weekday::Fri => "FRI",
        chrono::Weekday::Sat => "SAT",
        chrono::Weekday::Sun => "SUN",
    }
}

const fn weekday_vi(w: chrono::Weekday) -> &'static str {
    match w {
        chrono::Weekday::Mon => "Thứ Hai",
        chrono::Weekday::Tue => "Thứ Ba",
        chrono::Weekday::Wed => "Thứ Tư",
        chrono::Weekday::Thu => "Thứ Năm",
        chrono::Weekday::Fri => "Thứ Sáu",
        chrono::Weekday::Sat => "Thứ Bảy",
        chrono::Weekday::Sun => "Chủ Nhật",
    }
}

const fn month_name_en(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

const fn month_short_en(m: u32) -> &'static str {
    match m {
        1 => "JAN",
        2 => "FEB",
        3 => "MAR",
        4 => "APR",
        5 => "MAY",
        6 => "JUN",
        7 => "JUL",
        8 => "AUG",
        9 => "SEP",
        10 => "OCT",
        11 => "NOV",
        12 => "DEC",
        _ => "",
    }
}

const fn weather_icon_str(icon: WeatherIconKind) -> &'static str {
    match icon {
        WeatherIconKind::ClearDay => "clear_day",
        WeatherIconKind::ClearNight => "clear_night",
        WeatherIconKind::PartlyCloudy => "partly_cloudy",
        WeatherIconKind::Cloudy => "cloudy",
        WeatherIconKind::Fog => "fog",
        WeatherIconKind::Drizzle => "drizzle",
        WeatherIconKind::Rain => "rain",
        WeatherIconKind::Snow => "snow",
        WeatherIconKind::Thunderstorm => "thunderstorm",
    }
}

fn format_rate_bps(bps: u64) -> String {
    if bps >= 1024 * 1024 {
        format!("{:.1} MB/s", bps as f64 / (1024.0 * 1024.0))
    } else if bps >= 1024 {
        format!("{:.0} KB/s", bps as f64 / 1024.0)
    } else {
        format!("{bps} B/s")
    }
}

fn format_bytes_compact(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn format_mmss(secs: u32) -> String {
    let m = secs / 60;
    let s = secs % 60;
    format!("{m:02}:{s:02}")
}

fn format_hhmmss(secs: u32) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn format_timer_display(secs: u32) -> String {
    if secs >= 3600 {
        format_hhmmss(secs)
    } else {
        format_mmss(secs)
    }
}

/// Computes a Vietnamese Lunar Calendar label (UTC+7, e.g. `"15/08 Âm lịch"`)
/// from a Gregorian date using the Jean Meeus / Ho Ngoc Duc astronomical approximation.
pub fn vietnamese_lunar_label(year: i32, month: u32, day: u32) -> String {
    let (l_day, l_month, is_leap) = solar_to_vietnamese_lunar(day as i32, month as i32, year);
    if is_leap {
        format!("{l_day:02}/{l_month:02}N Âm lịch")
    } else {
        format!("{l_day:02}/{l_month:02} Âm lịch")
    }
}

fn jd_from_date(dd: i32, mm: i32, yy: i32) -> i32 {
    let a = (14 - mm) / 12;
    let y = yy + 4800 - a;
    let m = mm + 12 * a - 3;
    dd + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045
}

fn new_moon_day(k: i32, tz: f64) -> i32 {
    let kf = f64::from(k);
    let t = kf / 1236.85;
    let t2 = t * t;
    let t3 = t2 * t;
    let dr = f64::from(PI) / 180.0;
    let mut jd1 = 2415020.75933 + 29.53058868 * kf + 0.0001178 * t2 - 0.000000155 * t3;
    jd1 += 0.00033 * ((166.56 + 132.87 * t - 0.009173 * t2) * dr).sin();
    let m = 359.2242 + 29.10535608 * kf - 0.0000333 * t2 - 0.00000347 * t3;
    let mpr = 306.0253 + 385.81691806 * kf + 0.0107306 * t2 + 0.00001236 * t3;
    let f = 21.2964 + 390.67050646 * kf - 0.0016528 * t2 - 0.00000239 * t3;
    let mut c1 = (0.1734 - 0.000393 * t) * (m * dr).sin() + 0.0021 * (2.0 * m * dr).sin();
    c1 = c1 - 0.4068 * (mpr * dr).sin() + 0.0161 * (2.0 * mpr * dr).sin();
    c1 -= 0.0004 * (3.0 * mpr * dr).sin();
    c1 = c1 + 0.0104 * (2.0 * f * dr).sin() - 0.0051 * ((m + mpr) * dr).sin();
    c1 = c1 - 0.0074 * ((m - mpr) * dr).sin() + 0.0004 * ((2.0 * f + m) * dr).sin();
    c1 = c1 - 0.0004 * ((2.0 * f - m) * dr).sin() - 0.0006 * ((2.0 * f + mpr) * dr).sin();
    c1 = c1 + 0.0010 * ((2.0 * f - mpr) * dr).sin() + 0.0005 * ((2.0 * mpr + m) * dr).sin();
    let deltat = if t < -11.0 {
        0.001 + 0.000839 * t + 0.0002261 * t2 - 0.00000845 * t3 - 0.000000081 * t * t3
    } else {
        -0.000278 + 0.000265 * t + 0.000262 * t2
    };
    (jd1 + c1 - deltat + 0.5 + tz / 24.0).floor() as i32
}

fn sun_longitude_sector(jdn: i32, tz: f64) -> i32 {
    let t = (f64::from(jdn) - 0.5 - tz / 24.0 - 2451545.0) / 36525.0;
    let t2 = t * t;
    let dr = f64::from(PI) / 180.0;
    let m = 357.52910 + 35999.05030 * t - 0.0001559 * t2 - 0.00000048 * t * t2;
    let l0 = 280.46645 + 36000.76983 * t + 0.0003032 * t2;
    let mut dl = (1.914600 - 0.004817 * t - 0.000014 * t2) * (dr * m).sin();
    dl += (0.019993 - 0.000101 * t) * (dr * 2.0 * m).sin() + 0.000290 * (dr * 3.0 * m).sin();
    let mut l = (l0 + dl) * dr;
    l -= std::f64::consts::TAU * (l / std::f64::consts::TAU).floor();
    (l / std::f64::consts::PI * 6.0).floor() as i32
}

fn lunar_month_11(yy: i32, tz: f64) -> i32 {
    let off = f64::from(jd_from_date(31, 12, yy) - 2415021);
    let k = (off / 29.530588853).floor() as i32;
    let mut nm = new_moon_day(k, tz);
    if sun_longitude_sector(nm, tz) >= 9 {
        nm = new_moon_day(k - 1, tz);
    }
    nm
}

fn leap_month_offset(a11: i32, tz: f64) -> i32 {
    let k = ((f64::from(a11) - 2415021.076998695) / 29.530588853 + 0.5).floor() as i32;
    let mut i = 1i32;
    let mut arc = sun_longitude_sector(new_moon_day(k + i, tz), tz);
    loop {
        let last = arc;
        i += 1;
        arc = sun_longitude_sector(new_moon_day(k + i, tz), tz);
        if arc == last || i >= 14 {
            break;
        }
    }
    i - 1
}

fn solar_to_vietnamese_lunar(dd: i32, mm: i32, yy: i32) -> (i32, i32, bool) {
    let tz = 7.0;
    let day_number = jd_from_date(dd, mm, yy);
    let k = ((f64::from(day_number) - 2415021.076998695) / 29.530588853).floor() as i32;
    let mut month_start = new_moon_day(k + 1, tz);
    if month_start > day_number {
        month_start = new_moon_day(k, tz);
    }
    let mut a11 = lunar_month_11(yy, tz);
    let b11;
    if a11 >= month_start {
        b11 = a11;
        a11 = lunar_month_11(yy - 1, tz);
    } else {
        b11 = lunar_month_11(yy + 1, tz);
    }
    let lunar_day = day_number - month_start + 1;
    let diff = ((f64::from(month_start - a11)) / 29.0).floor() as i32;
    let mut lunar_leap = false;
    let mut lunar_month = diff + 11;
    if b11 - a11 > 365 {
        let leap_off = leap_month_offset(a11, tz);
        if diff >= leap_off {
            lunar_month = diff + 10;
            if diff == leap_off {
                lunar_leap = true;
            }
        }
    }
    if lunar_month > 12 {
        lunar_month -= 12;
    }
    (lunar_day, lunar_month, lunar_leap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vietnamese_lunar_calendar_matches_tet_2025() {
        // 2025-01-29 is Tết Nguyên Đán (01/01 Âm lịch) in Vietnam (UTC+7).
        assert_eq!(vietnamese_lunar_label(2025, 1, 29), "01/01 Âm lịch");
    }

    #[test]
    fn hex_color_parser_handles_rgb_rrggbb_rrggbbaa() {
        let c3 = parse_hex_color("#fff").unwrap();
        assert!((c3.r - 1.0).abs() < 0.01 && (c3.a - 1.0).abs() < 0.01);
        let c6 = parse_hex_color("#296CFF").unwrap();
        assert!((c6.b - 1.0).abs() < 0.01 && (c6.a - 1.0).abs() < 0.01);
        let c8 = parse_hex_color("#0A0E1780").unwrap();
        assert!((c8.a - 128.0 / 255.0).abs() < 0.01);
        assert!(parse_hex_color("invalid").is_none());
    }
}
