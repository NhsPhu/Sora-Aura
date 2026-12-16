//! WASAPI System Audio Loopback + Real-Time `rustfft` Log-Spaced Spectrum Analyzer.
//!
//! - Pure DSP functions (`apply_hann_window`, `compute_log_spectrum_bands`, `smooth_bands`,
//!   `downsample_to_16_bands`) are 100% deterministic and unit-tested.
//! - `WasapiAudioVisualizer` runs a lazy background capture thread ONLY while enabled,
//!   capturing default render endpoint loopback in shared mode with automatic silence gating
//!   (`rms < 1e-4` for `> 1.5s`) and bounded-backoff auto-reconnection on device change.

use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex;
use tracing::debug;
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

/// FFT window size used for real-time audio spectrum analysis (2048 samples ≈ 42.7 ms @ 48 kHz).
pub const FFT_SIZE: usize = 2048;

/// RMS threshold below which audio is considered silent.
pub const SILENCE_RMS_THRESHOLD: f32 = 1e-4;

/// Duration of continuous silence before `is_silent` latches `true`.
pub const SILENCE_HOLD_SECS: f32 = 1.5;

/// Latest real-time audio spectrum snapshot shared between the capture thread and widgets/shaders.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioSpectrumSnapshot {
    pub bands_32: [f32; 32],
    pub bands_16: [f32; 16],
    pub peak_rms: f32,
    pub is_silent: bool,
    pub active: bool,
}

impl Default for AudioSpectrumSnapshot {
    fn default() -> Self {
        Self {
            bands_32: [0.0; 32],
            bands_16: [0.0; 16],
            peak_rms: 0.0,
            is_silent: true,
            active: false,
        }
    }
}

/// Applies a periodic Hann window to `samples`, writing into `out` (`out.len() == samples.len()`).
pub fn apply_hann_window(samples: &[f32], out: &mut [f32]) {
    let n = samples.len().min(out.len());
    if n == 0 {
        return;
    }
    if n == 1 {
        out[0] = samples[0];
        return;
    }
    let denom = (n - 1) as f32;
    for i in 0..n {
        let w = 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos());
        out[i] = samples[i] * w;
    }
}

/// Computes `num_bands` logarithmically spaced frequency bands from `20 Hz` to `16 kHz`
/// from single-sided FFT magnitudes (`fft_mags.len() >= 2`), normalized into `0.0..=1.0`.
pub fn compute_log_spectrum_bands(
    fft_mags: &[f32],
    sample_rate: u32,
    num_bands: usize,
    sensitivity: f32,
) -> Vec<f32> {
    if num_bands == 0 {
        return Vec::new();
    }
    if fft_mags.len() < 2 || sample_rate == 0 {
        return vec![0.0; num_bands];
    }

    let fft_len = (fft_mags.len().saturating_sub(1)) * 2;
    let bin_hz = (sample_rate as f32) / (fft_len.max(2) as f32);
    let nyquist = (sample_rate as f32) * 0.5;
    let f_min: f32 = 20.0;
    let f_max: f32 = 16_000.0_f32.min(nyquist.max(f_min + 1.0));
    let log_ratio = (f_max / f_min).ln();
    let sens = sensitivity.clamp(0.1, 5.0);

    let max_bin = fft_mags.len() - 1;
    let mut bands = vec![0.0f32; num_bands];

    for (i, band_out) in bands.iter_mut().enumerate() {
        let t0 = (i as f32) / (num_bands as f32);
        let t1 = ((i + 1) as f32) / (num_bands as f32);
        let freq0 = f_min * (log_ratio * t0).exp();
        let freq1 = f_min * (log_ratio * t1).exp();

        let b0 = ((freq0 / bin_hz).floor() as usize).clamp(1, max_bin);
        let b1 = ((freq1 / bin_hz).ceil() as usize).clamp(b0, max_bin);

        let mut peak = 0.0f32;
        let mut sum = 0.0f32;
        let mut count = 0usize;
        for &mag in &fft_mags[b0..=b1] {
            if mag > peak {
                peak = mag;
            }
            sum += mag;
            count += 1;
        }
        let avg = if count > 0 { sum / (count as f32) } else { 0.0 };
        let energy = (peak * 0.65 + avg * 0.35) / (fft_len as f32 * 0.25);

        // Perceptual dB-like compression mapped cleanly into 0.0..=1.0
        let db = 20.0 * (energy.max(1e-7)).log10();
        // -60 dB -> 0.0, 0 dB -> 1.0
        let norm = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        *band_out = (norm * sens).clamp(0.0, 1.0);
    }

    bands
}

/// Asymmetric exponential smoothing (fast attack, smooth decay) across spectrum bands.
pub fn smooth_bands(prev: &mut [f32], target: &[f32], attack: f32, decay: f32) {
    let n = prev.len().min(target.len());
    let a = attack.clamp(0.0, 1.0);
    let d = decay.clamp(0.0, 1.0);
    for i in 0..n {
        let cur = prev[i];
        let tgt = target[i].clamp(0.0, 1.0);
        let alpha = if tgt > cur { a } else { d };
        prev[i] = (cur + (tgt - cur) * alpha).clamp(0.0, 1.0);
    }
}

/// Downsamples 32 spectrum bands into 16 bands (matching `Uniforms::audio_bands` for WGSL shaders).
pub fn downsample_to_16_bands(bands32: &[f32]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        let a = bands32.get(i * 2).copied().unwrap_or(0.0);
        let b = bands32.get(i * 2 + 1).copied().unwrap_or(a);
        *slot = ((a + b) * 0.5).clamp(0.0, 1.0);
    }
    out
}

/// Pure silence-gate state helper for unit testing and capture loop use.
#[derive(Debug, Clone)]
pub struct SilenceGate {
    silent_accum_secs: f32,
    is_silent: bool,
}

impl Default for SilenceGate {
    fn default() -> Self {
        Self::new()
    }
}

impl SilenceGate {
    pub const fn new() -> Self {
        Self {
            silent_accum_secs: SILENCE_HOLD_SECS,
            is_silent: true,
        }
    }

    /// Updates the silence gate with the latest frame RMS and elapsed delta time.
    /// Returns `true` when silence is latched (`rms < 1e-4` for `> 1.5s`).
    pub fn update(&mut self, rms: f32, dt_secs: f32) -> bool {
        if rms < SILENCE_RMS_THRESHOLD {
            self.silent_accum_secs = (self.silent_accum_secs + dt_secs.max(0.0)).min(10.0);
            if self.silent_accum_secs >= SILENCE_HOLD_SECS {
                self.is_silent = true;
            }
        } else {
            self.silent_accum_secs = 0.0;
            self.is_silent = false;
        }
        self.is_silent
    }

    pub const fn is_silent(&self) -> bool {
        self.is_silent
    }
}

/// Lazy WASAPI loopback audio visualizer that only runs its capture thread while enabled.
pub struct WasapiAudioVisualizer {
    enabled: bool,
    sensitivity_bits: Arc<AtomicU32>,
    snapshot: Arc<Mutex<AudioSpectrumSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Default for WasapiAudioVisualizer {
    fn default() -> Self {
        Self::new()
    }
}

impl WasapiAudioVisualizer {
    pub fn new() -> Self {
        Self {
            enabled: false,
            sensitivity_bits: Arc::new(AtomicU32::new(1.2f32.to_bits())),
            snapshot: Arc::new(Mutex::new(AudioSpectrumSnapshot::default())),
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_sensitivity(&self, sensitivity: f32) {
        let clamped = if sensitivity.is_finite() {
            sensitivity.clamp(0.5, 2.5)
        } else {
            1.2
        };
        self.sensitivity_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
    }

    pub fn set_enabled(&mut self, enable: bool) {
        if enable == self.enabled {
            return;
        }
        self.enabled = enable;
        if enable {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop_flag);
            let snapshot = Arc::clone(&self.snapshot);
            let sensitivity_bits = Arc::clone(&self.sensitivity_bits);
            match thread::Builder::new()
                .name("rwe-wasapi-fft".to_string())
                .spawn(move || {
                    wasapi_capture_loop(snapshot, sensitivity_bits, thread_stop);
                }) {
                Ok(h) => {
                    self.stop_flag = stop_flag;
                    self.worker = Some(h);
                }
                Err(err) => {
                    debug!("failed to spawn WASAPI audio visualizer thread: {err}");
                    self.enabled = false;
                }
            }
        } else {
            self.stop_worker();
            if let Ok(mut guard) = self.snapshot.lock() {
                *guard = AudioSpectrumSnapshot::default();
            }
        }
    }

    pub fn snapshot(&self) -> AudioSpectrumSnapshot {
        self.snapshot
            .lock()
            .map(|g| *g)
            .unwrap_or_default()
    }

    fn stop_worker(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WasapiAudioVisualizer {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

/// Returns `true` when the active WASAPI loopback endpoint ID differs from the current
/// Windows default render endpoint ID (e.g., user plugged in headphones or switched speakers).
pub(crate) fn should_reconnect_audio_device(
    active_id: Option<&str>,
    current_default_id: Option<&str>,
) -> bool {
    matches!((active_id, current_default_id), (Some(a), Some(b)) if a != b)
}

fn wasapi_capture_loop(
    snapshot: Arc<Mutex<AudioSpectrumSnapshot>>,
    sensitivity_bits: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
) {
    let _ = wasapi::initialize_mta();

    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    let mut backoff_ms: u64 = 250;

    while !stop_flag.load(Ordering::Relaxed) {
        let session_start = Instant::now();
        match run_single_wasapi_session(&snapshot, &sensitivity_bits, &stop_flag, fft.as_ref()) {
            Ok(()) => {
                // Clean exit requested via stop_flag
                break;
            }
            Err(err) => {
                if err.contains("default audio output device changed")
                    || session_start.elapsed() >= Duration::from_secs(2)
                {
                    backoff_ms = 250;
                }
                debug!("WASAPI loopback session ended ({err}); retrying in {backoff_ms} ms");
                if let Ok(mut guard) = snapshot.lock() {
                    *guard = AudioSpectrumSnapshot::default();
                }
                let sleep_steps = (backoff_ms / 50).max(1);
                for _ in 0..sleep_steps {
                    if stop_flag.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                backoff_ms = (backoff_ms * 2).min(5_000);
            }
        }
    }
}

fn run_single_wasapi_session(
    snapshot: &Arc<Mutex<AudioSpectrumSnapshot>>,
    sensitivity_bits: &Arc<AtomicU32>,
    stop_flag: &Arc<AtomicBool>,
    fft: &dyn rustfft::Fft<f32>,
) -> Result<(), String> {
    let enumerator = DeviceEnumerator::new().map_err(|e| format!("DeviceEnumerator: {e}"))?;
    let device = enumerator
        .get_default_device(Direction::Render)
        .map_err(|e| format!("get_default_device: {e}"))?;
    let active_device_id = device.get_id().ok();
    let mut audio_client = device
        .get_iaudioclient()
        .map_err(|e| format!("get_iaudioclient: {e}"))?;

    let mix_fmt = audio_client
        .get_mixformat()
        .map_err(|e| format!("get_mixformat: {e}"))?;
    let sample_rate = mix_fmt.get_samplespersec().max(8_000);
    let channels = 2usize;
    let capture_fmt = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        sample_rate as usize,
        channels,
        None,
    );

    let mode = StreamMode::PollingShared {
        autoconvert: true,
        buffer_duration_hns: 400_000, // 40 ms
    };
    audio_client
        .initialize_client(&capture_fmt, Direction::Capture, mode, None)
        .map_err(|e| format!("initialize_client: {e}"))?;

    let capture_client = audio_client
        .get_audiocaptureclient()
        .map_err(|e| format!("get_audiocaptureclient: {e}"))?;
    audio_client
        .start_stream()
        .map_err(|e| format!("start_stream: {e}"))?;

    let mut raw_bytes: VecDeque<u8> = VecDeque::with_capacity(FFT_SIZE * channels * 4 * 2);
    let mut mono_ring: VecDeque<f32> = VecDeque::with_capacity(FFT_SIZE * 2);
    let mut mono_buf = vec![0.0f32; FFT_SIZE];
    let mut windowed = vec![0.0f32; FFT_SIZE];
    let mut fft_buf = vec![Complex::new(0.0f32, 0.0f32); FFT_SIZE];
    let mut mags = vec![0.0f32; FFT_SIZE / 2 + 1];
    let mut smoothed = [0.0f32; 32];
    let mut silence_gate = SilenceGate::new();
    let mut last_tick = Instant::now();
    let mut last_device_check = Instant::now();

    let frame_bytes = channels * 4; // f32 stereo

    while !stop_flag.load(Ordering::Relaxed) {
        let now_check = Instant::now();
        if now_check.saturating_duration_since(last_device_check) >= Duration::from_secs(1) {
            last_device_check = now_check;
            let current_id = enumerator
                .get_default_device(Direction::Render)
                .ok()
                .and_then(|d| d.get_id().ok());
            if should_reconnect_audio_device(active_device_id.as_deref(), current_id.as_deref()) {
                let _ = audio_client.stop_stream();
                return Err("default audio output device changed".to_string());
            }
        }
        match capture_client.read_from_device_to_deque(&mut raw_bytes) {
            Ok(_info) => {}
            Err(err) => {
                let _ = audio_client.stop_stream();
                return Err(format!("read_from_device_to_deque: {err}"));
            }
        }

        // Convert stereo f32 frames to mono samples.
        while raw_bytes.len() >= frame_bytes {
            let mut l_bytes = [0u8; 4];
            let mut r_bytes = [0u8; 4];
            for b in &mut l_bytes {
                *b = raw_bytes.pop_front().unwrap_or(0);
            }
            for b in &mut r_bytes {
                *b = raw_bytes.pop_front().unwrap_or(0);
            }
            let l = f32::from_le_bytes(l_bytes);
            let r = f32::from_le_bytes(r_bytes);
            let mono = if l.is_finite() && r.is_finite() {
                (l + r) * 0.5
            } else {
                0.0
            };
            mono_ring.push_back(mono);
            if mono_ring.len() > FFT_SIZE * 2 {
                mono_ring.pop_front();
            }
        }

        let now = Instant::now();
        let dt = now.saturating_duration_since(last_tick).as_secs_f32();
        if dt >= 0.030 {
            last_tick = now;

            let rms = if mono_ring.len() >= FFT_SIZE {
                let start = mono_ring.len() - FFT_SIZE;
                let mut sum_sq = 0.0f32;
                for (dst, src) in mono_buf.iter_mut().zip(mono_ring.iter().skip(start)) {
                    *dst = *src;
                    sum_sq += (*src) * (*src);
                }
                (sum_sq / (FFT_SIZE as f32)).sqrt()
            } else {
                0.0
            };

            let is_silent = silence_gate.update(rms, dt);
            if is_silent {
                let zeros = [0.0f32; 32];
                smooth_bands(&mut smoothed, &zeros, 0.55, 0.25);
            } else if mono_ring.len() >= FFT_SIZE {
                apply_hann_window(&mono_buf, &mut windowed);
                for (dst, &s) in fft_buf.iter_mut().zip(windowed.iter()) {
                    *dst = Complex::new(s, 0.0);
                }
                fft.process(&mut fft_buf);
                for (dst, c) in mags.iter_mut().zip(fft_buf.iter().take(FFT_SIZE / 2 + 1)) {
                    *dst = c.norm();
                }
                let sens = f32::from_bits(sensitivity_bits.load(Ordering::Relaxed));
                let target = compute_log_spectrum_bands(&mags, sample_rate, 32, sens);
                smooth_bands(&mut smoothed, &target, 0.65, 0.22);
            }

            let bands_16 = downsample_to_16_bands(&smoothed);
            if let Ok(mut guard) = snapshot.lock() {
                *guard = AudioSpectrumSnapshot {
                    bands_32: smoothed,
                    bands_16,
                    peak_rms: rms,
                    is_silent,
                    active: true,
                };
            }
        }

        thread::sleep(Duration::from_millis(16));
    }

    let _ = audio_client.stop_stream();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fft_magnitudes_for_sine(freq_hz: f32, sample_rate: u32) -> Vec<f32> {
        let mut samples = vec![0.0f32; FFT_SIZE];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = (2.0 * PI * freq_hz * (i as f32) / (sample_rate as f32)).sin();
        }
        let mut windowed = vec![0.0f32; FFT_SIZE];
        apply_hann_window(&samples, &mut windowed);

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let mut buf: Vec<Complex<f32>> = windowed.into_iter().map(|s| Complex::new(s, 0.0)).collect();
        fft.process(&mut buf);
        buf.iter().take(FFT_SIZE / 2 + 1).map(|c| c.norm()).collect()
    }

    #[test]
    fn sine_wave_440hz_and_2khz_peak_in_expected_log_bands() {
        let sr = 48_000;
        let mags_440 = fft_magnitudes_for_sine(440.0, sr);
        let bands_440 = compute_log_spectrum_bands(&mags_440, sr, 32, 1.0);
        let peak_440 = bands_440
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap();

        let mags_2k = fft_magnitudes_for_sine(2000.0, sr);
        let bands_2k = compute_log_spectrum_bands(&mags_2k, sr, 32, 1.0);
        let peak_2k = bands_2k
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap();

        // 20 Hz..16 kHz log-spaced into 32 bands:
        // ln(440/20)/ln(16000/20) * 32 ≈ 14.8 (mid-low band ~13..=16)
        // ln(2000/20)/ln(16000/20) * 32 ≈ 22.0 (mid-high band ~20..=24)
        assert!(
            (13..=16).contains(&peak_440),
            "440 Hz peak landed in unexpected band {peak_440}"
        );
        assert!(
            (20..=24).contains(&peak_2k),
            "2000 Hz peak landed in unexpected band {peak_2k}"
        );
        assert!(peak_2k > peak_440);
        assert!(bands_440[peak_440] > 0.7);
        assert!(bands_2k[peak_2k] > 0.7);
    }

    #[test]
    fn silence_gate_activates_after_hold_and_clears_on_signal() {
        let mut gate = SilenceGate::new();
        assert!(gate.is_silent());

        // Signal wakes immediately
        assert!(!gate.update(0.05, 0.03));
        assert!(!gate.is_silent());

        // Brief silence (< 1.5s) stays awake
        assert!(!gate.update(0.0, 0.5));
        assert!(!gate.update(0.0, 0.5));
        // Crossing 1.5s latches silence
        assert!(gate.update(0.0, 0.6));
        assert!(gate.is_silent());
    }

    #[test]
    fn smooth_and_downsample_32_to_16_bands_work_cleanly() {
        let mut prev = [0.0f32; 32];
        let mut target = [0.0f32; 32];
        for (i, t) in target.iter_mut().enumerate() {
            *t = (i as f32) / 31.0;
        }
        smooth_bands(&mut prev, &target, 0.5, 0.2);
        assert!((prev[31] - 0.5).abs() < 1e-5);

        let down = downsample_to_16_bands(&target);
        assert_eq!(down.len(), 16);
        assert!((down[0] - (0.0 + 1.0 / 31.0) * 0.5).abs() < 1e-5);
        assert!((down[15] - (30.0 / 31.0 + 1.0) * 0.5).abs() < 1e-5);
    }

    #[test]
    fn should_reconnect_audio_device_only_when_both_ids_known_and_differ() {
        assert!(!should_reconnect_audio_device(Some("dev-1"), Some("dev-1")));
        assert!(should_reconnect_audio_device(Some("dev-1"), Some("dev-2")));
        assert!(!should_reconnect_audio_device(None, Some("dev-2")));
        assert!(!should_reconnect_audio_device(Some("dev-1"), None));
        assert!(!should_reconnect_audio_device(None, None));
    }
}
