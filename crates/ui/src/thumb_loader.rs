//! Bounded 2-thread async thumbnail loader, deterministic GPU `TextureHandle` LRU eviction
//! (`<= 80` slots @ 1x, `<= 48` slots @ HiDPI to guarantee `< 25 MB` UI VRAM), and programmatic
//! clean-room WGSL shader preview generator.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use egui::{ColorImage, TextureHandle, TextureId, TextureOptions};
use image::ImageFormat;
use image::imageops::FilterType;
use rwe_core::{ThumbCache, Wallpaper, WallpaperKind};

/// Hard GPU slot caps (`design-system.md` §7.1):
/// - `80` slots @ `320x180x4` (~230 KB) = `~18.4 MB` max VRAM
/// - `48` slots @ `480x270x4` (~518 KB) = `~24.8 MB` max VRAM
pub const MAX_SLOTS_1X: usize = 80;
pub const MAX_SLOTS_HIDPI: usize = 48;

/// Maximum GPU texture uploads per UI frame to eliminate scroll hitches.
const MAX_UPLOADS_PER_FRAME: usize = 4;

/// Number of background thumbnail decode worker threads.
const DECODE_WORKER_THREADS: usize = 2;

/// Deterministic generic LRU cache that drops evicted values immediately (freeing GPU textures).
#[derive(Debug)]
pub struct LruTextureCache<K, V> {
    capacity: usize,
    tick: u64,
    entries: HashMap<K, (V, u64)>,
}

impl<K: Eq + Hash + Clone, V> LruTextureCache<K, V> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            entries: HashMap::with_capacity(capacity.max(1)),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Touches `key` as most-recently-used and returns a shared reference to its value.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.tick = self.tick.wrapping_add(1);
            let now = self.tick;
            if let Some((val, last_used)) = self.entries.get_mut(key) {
                *last_used = now;
                return Some(val);
            }
        }
        None
    }

    /// Inserts or updates `key`, evicting least-recently-used entries if `len() > capacity`.
    /// Returns evicted `(K, V)` pairs so callers (or drops) immediately release GPU memory.
    pub fn insert(&mut self, key: K, value: V) -> Vec<(K, V)> {
        self.tick = self.tick.wrapping_add(1);
        let now = self.tick;
        self.entries.insert(key, (value, now));
        self.evict_excess()
    }

    /// Dynamically updates capacity (e.g. when DPI crosses 1.5x threshold), evicting excess slots.
    pub fn set_capacity(&mut self, new_capacity: usize) -> Vec<(K, V)> {
        self.capacity = new_capacity.max(1);
        self.evict_excess()
    }

    /// Drops every cached entry immediately.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Removes a specific key immediately.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.entries.remove(key).map(|(v, _)| v)
    }

    fn evict_excess(&mut self) -> Vec<(K, V)> {
        let mut evicted = Vec::new();
        while self.entries.len() > self.capacity {
            let oldest_key = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest_key {
                if let Some((v, _)) = self.entries.remove(&k) {
                    evicted.push((k, v));
                }
            } else {
                break;
            }
        }
        evicted
    }
}

struct DecodeJob {
    wallpaper_id: String,
    title: String,
    kind: WallpaperKind,
    source_path: String,
    entry_file: String,
    preview_path: Option<String>,
    target_px: [u32; 2],
}

struct DecodedThumb {
    wallpaper_id: String,
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

/// Manages bounded 2-thread background thumbnail decoding, `rwe_core::ThumbCache` disk storage,
/// and strict GPU `TextureHandle` LRU eviction (`80` @ 1x, `48` @ HiDPI).
pub struct ThumbnailManager {
    cache: LruTextureCache<String, TextureHandle>,
    in_flight: HashSet<String>,
    job_tx: Sender<DecodeJob>,
    done_rx: Receiver<DecodedThumb>,
    shutdown: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
    hidpi_mode: bool,
    target_px: [u32; 2],
    px_1x: [u32; 2],
    px_hidpi: [u32; 2],
    max_slots_1x: usize,
    thumb_cache: ThumbCache,
}

impl ThumbnailManager {
    pub fn new(
        ctx: egui::Context,
        thumb_cache: ThumbCache,
        initial_ppp: f32,
        budget: crate::theme::GpuBudgetTokens,
    ) -> Self {
        let max_slots_1x = budget.max_gpu_thumbnail_slots.clamp(16, MAX_SLOTS_1X);
        let px_1x = budget.thumbnail_decode_px;
        let px_hidpi = budget.thumbnail_hidpi_px;
        let hidpi_mode = initial_ppp >= 1.5;
        let (cap, target_px) = tier_for_dpi(hidpi_mode, max_slots_1x, px_1x, px_hidpi);

        let (job_tx, job_rx) = mpsc::channel::<DecodeJob>();
        let (done_tx, done_rx) = mpsc::channel::<DecodedThumb>();
        let shared_rx = Arc::new(Mutex::new(job_rx));
        let shutdown = Arc::new(AtomicBool::new(false));

        let mut workers = Vec::with_capacity(DECODE_WORKER_THREADS);
        for idx in 0..DECODE_WORKER_THREADS {
            let rx = Arc::clone(&shared_rx);
            let tx = done_tx.clone();
            let stop = Arc::clone(&shutdown);
            let disk_cache = thumb_cache.clone();
            let egui_ctx = ctx.clone();

            if let Ok(handle) = thread::Builder::new()
                .name(format!("rwe-thumb-{idx}"))
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let job = {
                            let Ok(guard) = rx.lock() else {
                                break;
                            };
                            guard.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let (w, h, rgba) = load_or_generate_thumbnail(&job, &disk_cache);
                        if tx
                            .send(DecodedThumb {
                                wallpaper_id: job.wallpaper_id,
                                width: w as usize,
                                height: h as usize,
                                rgba,
                            })
                            .is_ok()
                        {
                            egui_ctx.request_repaint();
                        }
                    }
                })
            {
                workers.push(handle);
            }
        }

        Self {
            cache: LruTextureCache::new(cap),
            in_flight: HashSet::new(),
            job_tx,
            done_rx,
            shutdown,
            workers,
            hidpi_mode,
            target_px,
            px_1x,
            px_hidpi,
            max_slots_1x,
            thumb_cache,
        }
    }

    /// Synchronizes LRU capacity & decode resolution tier with current DPI scale (`1x` vs `HiDPI`)
    /// and uploads at most `4` completed RGBA thumbnails to GPU per frame.
    pub fn poll_uploads(&mut self, ctx: &egui::Context) {
        let is_hidpi = ctx.pixels_per_point() >= 1.5;
        if is_hidpi != self.hidpi_mode {
            self.hidpi_mode = is_hidpi;
            let (new_cap, new_px) =
                tier_for_dpi(is_hidpi, self.max_slots_1x, self.px_1x, self.px_hidpi);
            self.target_px = new_px;
            // Dropping evicted TextureHandles frees GPU VRAM immediately.
            let _evicted = self.cache.set_capacity(new_cap);
        }

        let mut uploaded = 0usize;
        while uploaded < MAX_UPLOADS_PER_FRAME {
            let Ok(done) = self.done_rx.try_recv() else {
                break;
            };
            self.in_flight.remove(&done.wallpaper_id);
            let color_image = ColorImage::from_rgba_unmultiplied([done.width, done.height], &done.rgba);
            let handle = ctx.load_texture(
                format!("thumb:{}", done.wallpaper_id),
                color_image,
                TextureOptions::LINEAR,
            );
            let _evicted = self.cache.insert(done.wallpaper_id, handle);
            uploaded += 1;
        }
    }

    /// Returns a cached GPU `TextureId` for `wallpaper`, or queues an async decode job if absent.
    pub fn request_texture(&mut self, wp: &Wallpaper) -> Option<TextureId> {
        if let Some(handle) = self.cache.get(&wp.id) {
            return Some(handle.id());
        }
        if !self.in_flight.contains(&wp.id) {
            self.in_flight.insert(wp.id.clone());
            let _ = self.job_tx.send(DecodeJob {
                wallpaper_id: wp.id.clone(),
                title: wp.title.clone(),
                kind: wp.kind,
                source_path: wp.source_path.clone(),
                entry_file: wp.entry_file.clone(),
                preview_path: wp.preview_path.clone(),
                target_px: self.target_px,
            });
        }
        None
    }

    /// Clears GPU LRU cache & disk cache (`S06` Clear Cache action).
    pub fn clear_all(&mut self) -> Result<u64, String> {
        self.cache.clear();
        self.in_flight.clear();
        self.thumb_cache
            .clear()
            .map(|s| s.bytes_freed)
            .map_err(|e| e.to_string())
    }

    /// Removes a single wallpaper's GPU slot (e.g. after delete).
    pub fn invalidate(&mut self, wallpaper_id: &str) {
        self.cache.remove(&wallpaper_id.to_string());
        self.in_flight.remove(wallpaper_id);
    }

    pub fn gpu_slot_count(&self) -> usize {
        self.cache.len()
    }

    pub fn gpu_slot_cap(&self) -> usize {
        self.cache.capacity()
    }

    pub fn disk_cache_bytes(&self) -> u64 {
        self.thumb_cache.total_bytes().unwrap_or(0)
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.cache.clear();
    }
}

impl Drop for ThumbnailManager {
    fn drop(&mut self) {
        self.stop();
        // Workers exit once `job_tx` drops; no blocking join required on exit.
        let _ = &self.workers;
    }
}

pub const fn tier_for_dpi(
    is_hidpi: bool,
    max_slots_1x: usize,
    px_1x: [u32; 2],
    px_hidpi: [u32; 2],
) -> (usize, [u32; 2]) {
    if is_hidpi {
        (MAX_SLOTS_HIDPI, px_hidpi)
    } else {
        (max_slots_1x, px_1x)
    }
}

fn load_or_generate_thumbnail(job: &DecodeJob, disk_cache: &ThumbCache) -> (u32, u32, Vec<u8>) {
    let [tw, th] = job.target_px;

    // 1. Determine candidate source image path (preview image first, else static/animated entry file).
    let image_source: Option<PathBuf> = job
        .preview_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            if matches!(
                job.kind,
                WallpaperKind::StaticImage | WallpaperKind::AnimatedImage
            ) {
                let p = PathBuf::from(&job.entry_file);
                if p.is_file() {
                    return Some(p);
                }
            }
            None
        });

    if let Some(src_path) = image_source
        && let Some(rgba) = decode_with_disk_cache(&src_path, tw, th, disk_cache) {
            return (tw, th, rgba);
        }

    // 2. Fallback: crisp programmatic clean-room preview for WGSL shaders & video without preview.
    let rgba = match job.kind {
        WallpaperKind::WgslShader => {
            generate_shader_preview(&job.source_path, &job.title, tw, th)
        }
        WallpaperKind::Video => generate_video_placeholder(&job.title, tw, th),
        WallpaperKind::AnimatedImage | WallpaperKind::StaticImage => {
            generate_missing_or_fallback_preview(&job.title, tw, th)
        }
    };
    (tw, th, rgba)
}

fn decode_with_disk_cache(
    src_path: &Path,
    tw: u32,
    th: u32,
    disk_cache: &ThumbCache,
) -> Option<Vec<u8>> {
    let base_key = ThumbCache::compute_key_for_file(src_path).ok();
    let cache_key = base_key.map(|k| {
        ThumbCache::compute_key(&format!("{k}:{tw}x{th}"), 0, u64::from(tw) * u64::from(th))
    });

    if let Some(ref key) = cache_key
        && let Ok(Some(cached_path)) = disk_cache.get(key, "jpg")
            && let Ok(img) = image::open(&cached_path) {
                let rgba = img.to_rgba8();
                if rgba.width() == tw && rgba.height() == th {
                    return Some(rgba.into_raw());
                }
            }

    let decoded = image::open(src_path).ok()?;
    let resized = decoded.resize_to_fill(tw, th, FilterType::Triangle);

    if let Some(ref key) = cache_key {
        let mut encoded = Cursor::new(Vec::new());
        if resized.to_rgb8().write_to(&mut encoded, ImageFormat::Jpeg).is_ok()
            && disk_cache.put_atomic(key, "jpg", encoded.get_ref()).is_ok() {
                let _ = disk_cache.evict_to_budget();
            }
    }

    Some(resized.to_rgba8().into_raw())
}

/// Generates a clean-room procedural 16:9 RGBA preview texture for WGSL shaders without preview images.
pub fn generate_shader_preview(source_path: &str, title: &str, width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    let lower = format!("{source_path} {title}").to_ascii_lowercase();

    let style = if lower.contains("signal_grid") || lower.contains("grid") {
        1
    } else if lower.contains("aurora") {
        2
    } else {
        0 // obsidian_waves / default teal ribbon
    };

    let w_f = width.max(1) as f32;
    let h_f = height.max(1) as f32;

    for y in 0..height {
        let ny = (y as f32) / h_f;
        for x in 0..width {
            let nx = (x as f32) / w_f;
            let (r, g, b) = match style {
                1 => {
                    // Signal Grid: Pure Void (#000000) & Midnight Blue (#00174B) horizon
                    // with Electric Blue (#296CFF), Sky Pulse (#2DB7F2) & Ice Cyan (#8CE7FF) perspective grid
                    let horizon = 0.42;
                    let sky_fade = (1.0 - (ny / horizon).min(1.0)).powf(1.6);
                    let mut col = [
                        0.0,
                        (23.0 / 255.0) * (1.0 - sky_fade * 0.75),
                        (75.0 / 255.0) * (1.0 - sky_fade * 0.75),
                    ];
                    let horizon_glow = (-(ny - horizon).abs() * 14.0).exp() * 0.65;
                    col[0] += (45.0 / 255.0) * horizon_glow;
                    col[1] += (183.0 / 255.0) * horizon_glow;
                    col[2] += (242.0 / 255.0) * horizon_glow;

                    if ny > horizon {
                        let depth = (ny - horizon) / (1.0 - horizon);
                        let gx = ((nx - 0.5) / (depth + 0.14) * 5.0).fract().abs();
                        let gy = (1.0 / (depth + 0.12) * 1.4).fract().abs();
                        let line_x: f32 = if gx < 0.06 || gx > 0.94 { 1.0 } else { 0.0 };
                        let line_y: f32 = if gy < 0.07 || gy > 0.93 { 1.0 } else { 0.0 };
                        let line = (line_x + line_y).min(1.0_f32) * (0.28 + 0.72 * depth);
                        // Blend Electric Blue (#296CFF) to Ice Cyan (#8CE7FF) across perspective lines
                        let edge = ((nx - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                        col[0] += ((140.0 / 255.0) * (1.0 - edge) + (41.0 / 255.0) * edge) * line;
                        col[1] += ((231.0 / 255.0) * (1.0 - edge) + (108.0 / 255.0) * edge) * line;
                        col[2] += 1.0 * line;
                    }
                    (col[0], col[1], col[2])
                }
                2 => {
                    // Aurora Drift: Ice Cyan (#8CE7FF), Sky Pulse (#2DB7F2) & Electric Blue (#296CFF)
                    // northern light curtains over Pure Void (#000000) & Midnight Blue (#00174B)
                    let wave1 =
                        0.42 + 0.12 * (nx * std::f32::consts::TAU).sin() + 0.05 * (nx * 14.0).cos();
                    let wave2 = 0.58 + 0.10 * (nx * 5.0 + 1.4).cos();
                    let d1 = (-(ny - wave1).abs() * 8.5).exp();
                    let d2 = (-(ny - wave2).abs() * 6.5).exp();
                    let curtain = 0.65 + 0.35 * (nx * 24.0 + ny * 3.0).sin();
                    let r = 0.00 + (140.0 / 255.0) * d1 * curtain * 0.75 + (41.0 / 255.0) * d2 * 0.85;
                    let g = (14.0 / 255.0) * (1.0 - ny * 0.5)
                        + (231.0 / 255.0) * d1 * curtain * 0.85
                        + (108.0 / 255.0) * d2 * 0.90;
                    let b = (42.0 / 255.0) * (1.0 - ny * 0.4)
                        + 1.0 * d1 * curtain * 0.95
                        + 1.0 * d2 * 0.95;
                    (r, g, b)
                }
                _ => {
                    // Obsidian Waves: Pure Void (#000000) + Midnight Blue (#00174B) with
                    // luminous Ice Cyan (#8CE7FF), Sky Pulse (#2DB7F2) & Electric Blue (#296CFF) ribbons
                    let w1 = 0.48 + 0.15 * (nx * 5.2).sin() * (0.6 + 0.4 * (nx * 2.1).cos());
                    let w2 = 0.56 + 0.13 * (nx * 4.4 + 1.8).cos();
                    let w3 = 0.37 + 0.09 * (nx * 7.5 + 0.7).sin();
                    let b1 = (-(ny - w1).abs() * 11.0).exp();
                    let b2 = (-(ny - w2).abs() * 9.5).exp();
                    let b3 = (-(ny - w3).abs() * 13.0).exp();
                    let r = 0.01
                        + (41.0 / 255.0) * b1
                        + (45.0 / 255.0) * b2 * 0.85
                        + (140.0 / 255.0) * b3 * 0.75;
                    let g = 0.03
                        + (108.0 / 255.0) * b1
                        + (183.0 / 255.0) * b2 * 0.90
                        + (231.0 / 255.0) * b3 * 0.85;
                    let b = 0.08
                        + 1.0 * b1 * 0.95
                        + (242.0 / 255.0) * b2 * 0.95
                        + 1.0 * b3 * 0.95;
                    (r, g, b)
                }
            };

            let idx = ((y * width + x) * 4) as usize;
            out[idx] = (r.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 3] = 255;
        }
    }

    out
}

fn generate_video_placeholder(title: &str, width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut hash: u32 = 2_166_136_261;
    for b in title.bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(16_777_619);
    }
    let hue_shift = ((hash & 0xFF) as f32) / 255.0;
    let w_f = width.max(1) as f32;
    let h_f = height.max(1) as f32;

    for y in 0..height {
        let ny = (y as f32) / h_f;
        let scanline = if y % 4 == 0 { 0.92 } else { 1.0 };
        for x in 0..width {
            let nx = (x as f32) / w_f;
            let diag = ((nx * 0.7 + ny * 0.5) * std::f32::consts::PI).sin().abs();
            let r = (0.07 + 0.08 * diag * (0.4 + 0.6 * hue_shift)) * scanline;
            let g = (0.11 + 0.22 * diag * (1.0 - 0.3 * hue_shift)) * scanline;
            let b = (0.17 + 0.28 * diag) * scanline;
            let idx = ((y * width + x) * 4) as usize;
            out[idx] = (r.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
            out[idx + 3] = 255;
        }
    }
    out
}

fn generate_missing_or_fallback_preview(title: &str, width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    let seed = title.bytes().fold(0u8, |acc, b| acc.wrapping_add(b));
    let accent = (seed as f32) / 255.0;
    let w_f = width.max(1) as f32;
    let h_f = height.max(1) as f32;

    for y in 0..height {
        let ny = (y as f32) / h_f;
        for x in 0..width {
            let nx = (x as f32) / w_f;
            let v = 0.08 + 0.08 * (nx * 0.6 + ny * 0.4);
            let idx = ((y * width + x) * 4) as usize;
            out[idx] = ((v + 0.03 * accent) * 255.0) as u8;
            out[idx + 1] = ((v + 0.06) * 255.0) as u8;
            out[idx + 2] = ((v + 0.10) * 255.0) as u8;
            out[idx + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_eviction_respects_cap_80_for_120_inserts() {
        let mut cache: LruTextureCache<String, usize> = LruTextureCache::new(MAX_SLOTS_1X);
        assert_eq!(cache.capacity(), 80);

        let mut total_evicted = 0usize;
        for i in 0..120 {
            let evicted = cache.insert(format!("wp-{i:03}"), i);
            total_evicted += evicted.len();
            assert!(
                cache.len() <= MAX_SLOTS_1X,
                "LRU must never exceed cap=80 (was {})",
                cache.len()
            );
        }

        assert_eq!(cache.len(), 80);
        assert_eq!(total_evicted, 40);
        // Oldest 40 keys (0..40) must have been evicted; newest 80 (40..120) must remain.
        for i in 0..40 {
            assert!(
                !cache.contains_key(&format!("wp-{i:03}")),
                "expected wp-{i:03} to be evicted"
            );
        }
        for i in 40..120 {
            assert!(
                cache.contains_key(&format!("wp-{i:03}")),
                "expected wp-{i:03} to remain"
            );
        }
    }

    #[test]
    fn lru_eviction_respects_hidpi_cap_48_and_preserves_recently_touched_keys() {
        let mut cache: LruTextureCache<String, usize> = LruTextureCache::new(MAX_SLOTS_HIDPI);
        assert_eq!(cache.capacity(), 48);

        for i in 0..48 {
            cache.insert(format!("wp-{i:03}"), i);
        }
        // Touch wp-000 so it becomes most-recently-used and survives the next eviction wave.
        assert_eq!(cache.get(&"wp-000".to_string()), Some(&0));

        for i in 48..120 {
            let _ = cache.insert(format!("wp-{i:03}"), i);
            assert!(cache.len() <= MAX_SLOTS_HIDPI);
        }
        assert_eq!(cache.len(), 48);
        assert!(!cache.contains_key(&"wp-001".to_string()));
        assert!(cache.contains_key(&"wp-119".to_string()));

        // Verify dynamic DPI switch downsizes immediately from 80 -> 48
        let mut dynamic: LruTextureCache<usize, usize> = LruTextureCache::new(MAX_SLOTS_1X);
        for i in 0..80 {
            dynamic.insert(i, i);
        }
        let evicted = dynamic.set_capacity(MAX_SLOTS_HIDPI);
        assert_eq!(evicted.len(), 32);
        assert_eq!(dynamic.len(), 48);
    }

    #[test]
    fn programmatic_shader_preview_generates_valid_rgba_buffers() {
        for (slug, title, w, h) in [
            ("bundled://obsidian_waves", "Obsidian Waves", 320, 180),
            ("bundled://signal_grid", "Signal Grid", 320, 180),
            ("bundled://aurora_drift", "Aurora Drift", 480, 270),
        ] {
            let rgba = generate_shader_preview(slug, title, w, h);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            // Must be opaque and non-uniform
            assert!(rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
            let first = &rgba[0..3];
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|px| &px[0..3] != first),
                "shader preview for {title} must have visual detail"
            );
            // Sora Aura Blue & Black palette: average blue channel must dominate red
            let mut sum_r = 0u64;
            let mut sum_b = 0u64;
            for px in rgba.as_chunks::<4>().0 {
                sum_r += u64::from(px[0]);
                sum_b += u64::from(px[2]);
            }
            assert!(
                sum_b > sum_r * 2,
                "Sora Aura shader preview for {title} must be distinctly Blue & Black (sum_b={sum_b}, sum_r={sum_r})"
            );
        }
    }
}
