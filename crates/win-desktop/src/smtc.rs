//! Native Windows SMTC (System Media Transport Controls) Music Provider.
//!
//! Zero-overhead lazy background thread:
//! - Only spawns when `set_enabled(true)` is called, and shuts down cleanly on `set_enabled(false)`
//!   or `Drop`.
//! - Polls `GlobalSystemMediaTransportControlsSessionManager` at ~2 Hz (500 ms interval) and
//!   only decodes/resizes album art (`64x64` BGRA cover-crop via `image`) when `(title, artist)`
//!   changes.
//! - Supports `PlayPause`, `Next`, `Prev` commands via `mpsc::Sender<DesktopMediaAction>`.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use image::imageops::FilterType;
use rwe_core::DesktopMediaAction;
use tracing::debug;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

/// Decoded `64x64` BGRA8 album art thumbnail ready for Direct2D / GDI upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtcThumbnail {
    pub width: u32,
    pub height: u32,
    /// Premultiplied-ready or straight BGRA8 pixel data (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
}

/// Snapshot of the current Windows SMTC media session.
#[derive(Debug, Clone, Default)]
pub struct SmtcSnapshot {
    pub has_session: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub thumbnail_bgra: Option<Arc<SmtcThumbnail>>,
    pub thumbnail_key: u64,
    /// Monotonic timestamp when `position_secs` was last sampled from SMTC.
    pub sampled_at: Option<Instant>,
}

impl SmtcSnapshot {
    /// Returns playback position smoothly interpolated to `now` while playing,
    /// clamped to `0.0..=duration_secs`.
    pub fn interpolated_position_secs(&self, now: Instant) -> f64 {
        let base = self.position_secs.max(0.0);
        if !self.has_session || !self.is_playing || self.duration_secs <= 0.0 {
            return base;
        }
        let elapsed = self
            .sampled_at
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        (base + elapsed).clamp(0.0, self.duration_secs)
    }
}

/// Debounces transient 1-tick empty-title SMTC flaps (e.g. YouTube hover previews or
/// browser tab handoffs) so album art and track metadata do not flicker.
#[derive(Debug, Default)]
pub(crate) struct SmtcTrackDebouncer {
    last_valid: Option<SmtcSnapshot>,
    empty_ticks: u8,
}

impl SmtcTrackDebouncer {
    pub(crate) fn update(&mut self, incoming: SmtcSnapshot) -> SmtcSnapshot {
        if incoming.has_session && !incoming.title.trim().is_empty() {
            self.empty_ticks = 0;
            self.last_valid = Some(incoming.clone());
            return incoming;
        }
        if let Some(prev) = &mut self.last_valid
            && self.empty_ticks < 1
        {
            self.empty_ticks += 1;
            prev.is_playing = incoming.is_playing;
            return prev.clone();
        }
        self.empty_ticks = 0;
        self.last_valid = None;
        incoming
    }
}

/// Computes a stable hash key for `(title, artist)` so album art is only decoded on track change.
pub fn compute_track_thumbnail_key(title: &str, artist: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    title.hash(&mut hasher);
    0xffu8.hash(&mut hasher);
    artist.hash(&mut hasher);
    hasher.finish()
}

/// Decodes encoded image bytes (PNG/JPEG/BMP/WebP) into a `64x64` cover-cropped BGRA8 thumbnail.
pub fn decode_thumbnail_to_bgra64(bytes: &[u8]) -> Option<SmtcThumbnail> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_to_fill(64, 64, FilterType::Triangle).to_rgba8();
    let (width, height) = resized.dimensions();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for px in resized.as_chunks::<4>().0 {
        bgra.push(px[2]); // B
        bgra.push(px[1]); // G
        bgra.push(px[0]); // R
        bgra.push(px[3]); // A
    }
    Some(SmtcThumbnail {
        width,
        height,
        bgra,
    })
}

/// Lazy WinRT SMTC music provider. Spawns its COM/WinRT polling thread only while enabled.
pub struct SmtcMusicProvider {
    enabled: bool,
    snapshot: Arc<Mutex<SmtcSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    cmd_tx: Option<mpsc::Sender<DesktopMediaAction>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for SmtcMusicProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SmtcMusicProvider {
    pub fn new() -> Self {
        Self {
            enabled: false,
            snapshot: Arc::new(Mutex::new(SmtcSnapshot::default())),
            stop_flag: Arc::new(AtomicBool::new(false)),
            cmd_tx: None,
            worker: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Starts or stops the lazy SMTC polling thread.
    pub fn set_enabled(&mut self, enable: bool) {
        if enable == self.enabled {
            return;
        }
        self.enabled = enable;
        if enable {
            let stop_flag = Arc::new(AtomicBool::new(false));
            let snapshot = Arc::clone(&self.snapshot);
            let (tx, rx) = mpsc::channel();
            let thread_stop = Arc::clone(&stop_flag);
            let handle = thread::Builder::new()
                .name("sora-smtc-provider".to_string())
                .spawn(move || {
                    smtc_worker_loop(snapshot, thread_stop, rx);
                });
            match handle {
                Ok(h) => {
                    self.stop_flag = stop_flag;
                    self.cmd_tx = Some(tx);
                    self.worker = Some(h);
                }
                Err(err) => {
                    debug!("failed to spawn SMTC worker thread: {err}");
                    self.enabled = false;
                }
            }
        } else {
            self.stop_worker();
            if let Ok(mut guard) = self.snapshot.lock() {
                *guard = SmtcSnapshot::default();
            }
        }
    }

    /// Returns a cloned copy of the latest [`SmtcSnapshot`] with smoothly interpolated position.
    pub fn snapshot(&self) -> SmtcSnapshot {
        self.snapshot
            .lock()
            .map(|g| {
                let mut snap = g.clone();
                snap.position_secs = g.interpolated_position_secs(Instant::now());
                snap
            })
            .unwrap_or_default()
    }

    /// Dispatches a media control action (`PlayPause`, `Next`, `Prev`) to the active SMTC session.
    pub fn send_command(&self, action: DesktopMediaAction) -> bool {
        if let Some(tx) = &self.cmd_tx {
            tx.send(action).is_ok()
        } else {
            false
        }
    }

    fn stop_worker(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.cmd_tx = None;
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SmtcMusicProvider {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn smtc_worker_loop(
    snapshot: Arc<Mutex<SmtcSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    cmd_rx: mpsc::Receiver<DesktopMediaAction>,
) {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let need_uninit = com_hr.is_ok();

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut cached_thumb_key: u64 = 0;
    let mut cached_thumb: Option<Arc<SmtcThumbnail>> = None;
    let mut debouncer = SmtcTrackDebouncer::default();
    let mut mgr_retry_ms: u64 = 500;

    while !stop_flag.load(Ordering::Relaxed) {
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.join().ok());
            if manager.is_some() {
                mgr_retry_ms = 500;
            }
        }

        if let Some(mgr) = &manager {
            // Drain any pending media control commands first for snappy responsiveness.
            while let Ok(action) = cmd_rx.try_recv() {
                if let Ok(session) = mgr.GetCurrentSession() {
                    let _ = dispatch_media_action(&session, action);
                }
            }

            let raw_snap = poll_smtc_session(mgr, &mut cached_thumb_key, &mut cached_thumb);
            let next_snap = debouncer.update(raw_snap);
            if let Ok(mut guard) = snapshot.lock() {
                *guard = next_snap;
            }
        } else {
            // Drain commands so channel doesn't grow unbounded if SMTC is unavailable.
            while cmd_rx.try_recv().is_ok() {}
        }

        // Wait up to 500ms (or backed-off retry window when SMTC manager is still starting).
        let wait_ms = if manager.is_some() {
            500
        } else {
            let cur = mgr_retry_ms;
            mgr_retry_ms = (mgr_retry_ms * 2).min(2_000);
            cur
        };
        match cmd_rx.recv_timeout(Duration::from_millis(wait_ms)) {
            Ok(action) => {
                if let Some(mgr) = &manager
                    && let Ok(session) = mgr.GetCurrentSession()
                {
                    let _ = dispatch_media_action(&session, action);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    if need_uninit {
        unsafe {
            CoUninitialize();
        }
    }
}

fn dispatch_media_action(
    session: &GlobalSystemMediaTransportControlsSession,
    action: DesktopMediaAction,
) -> windows_core::Result<()> {
    let op = match action {
        DesktopMediaAction::PlayPause => session.TryTogglePlayPauseAsync()?,
        DesktopMediaAction::Next => session.TrySkipNextAsync()?,
        DesktopMediaAction::Prev => session.TrySkipPreviousAsync()?,
    };
    let _ = op.join();
    Ok(())
}

fn poll_smtc_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
    cached_thumb_key: &mut u64,
    cached_thumb: &mut Option<Arc<SmtcThumbnail>>,
) -> SmtcSnapshot {
    let Ok(session) = mgr.GetCurrentSession() else {
        *cached_thumb_key = 0;
        *cached_thumb = None;
        return SmtcSnapshot::default();
    };

    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let (position_secs, duration_secs) = session
        .GetTimelineProperties()
        .map(|tl| {
            // WinRT TimeSpan.duration is in 100-nanosecond ticks.
            let pos = tl
                .Position()
                .map(|t| (t.duration.max(0) as f64) / 10_000_000.0)
                .unwrap_or(0.0);
            let end = tl
                .EndTime()
                .map(|t| (t.duration.max(0) as f64) / 10_000_000.0)
                .unwrap_or(0.0);
            (pos, end.max(0.0))
        })
        .unwrap_or((0.0, 0.0));

    let Ok(props) = session
        .TryGetMediaPropertiesAsync()
        .and_then(|op| op.join())
    else {
        return SmtcSnapshot {
            has_session: true,
            is_playing,
            position_secs,
            duration_secs,
            thumbnail_bgra: cached_thumb.clone(),
            thumbnail_key: *cached_thumb_key,
            sampled_at: Some(Instant::now()),
            ..Default::default()
        };
    };

    let title = props
        .Title()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let artist = props
        .Artist()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let album = props
        .AlbumTitle()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();

    let key = compute_track_thumbnail_key(&title, &artist);
    if !title.trim().is_empty() && key != *cached_thumb_key {
        *cached_thumb_key = key;
        *cached_thumb = props
            .Thumbnail()
            .ok()
            .and_then(|thumb_ref| read_thumbnail_stream(&thumb_ref))
            .and_then(|bytes| decode_thumbnail_to_bgra64(&bytes))
            .map(Arc::new);
    }

    SmtcSnapshot {
        has_session: true,
        title,
        artist,
        album,
        is_playing,
        position_secs,
        duration_secs,
        thumbnail_bgra: cached_thumb.clone(),
        thumbnail_key: *cached_thumb_key,
        sampled_at: Some(Instant::now()),
    }
}

fn read_thumbnail_stream(thumb_ref: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = thumb_ref.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    // Guard against unexpectedly large embedded cover art (> 8 MiB).
    if size == 0 || size > 8 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    #[test]
    fn track_thumbnail_key_changes_when_title_or_artist_changes() {
        let k1 = compute_track_thumbnail_key("Midnight City", "M83");
        let k2 = compute_track_thumbnail_key("Midnight City", "M83");
        let k3 = compute_track_thumbnail_key("Wait", "M83");
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }

    #[test]
    fn decode_thumbnail_converts_png_to_64x64_bgra() {
        // Create a tiny 4x2 solid red PNG (R=255, G=10, B=20, A=255).
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4, 2, Rgba([255, 10, 20, 255]));
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();

        let thumb = decode_thumbnail_to_bgra64(&png_bytes).expect("decode must succeed");
        assert_eq!(thumb.width, 64);
        assert_eq!(thumb.height, 64);
        assert_eq!(thumb.bgra.len(), 64 * 64 * 4);
        // Verify BGRA channel order on first pixel: B=20, G=10, R=255, A=255
        assert_eq!(&thumb.bgra[0..4], &[20, 10, 255, 255]);
    }

    #[test]
    fn smtc_provider_starts_disabled_and_handles_disabled_commands() {
        let provider = SmtcMusicProvider::new();
        assert!(!provider.is_enabled());
        assert!(!provider.snapshot().has_session);
        assert!(!provider.send_command(DesktopMediaAction::PlayPause));
    }

    #[test]
    fn interpolated_position_advances_only_while_playing_and_clamps_to_duration() {
        let t0 = Instant::now();
        let playing = SmtcSnapshot {
            has_session: true,
            is_playing: true,
            position_secs: 10.0,
            duration_secs: 12.0,
            sampled_at: Some(t0),
            ..Default::default()
        };
        assert!((playing.interpolated_position_secs(t0 + Duration::from_millis(500)) - 10.5).abs() < 1e-6);
        assert!((playing.interpolated_position_secs(t0 + Duration::from_secs(5)) - 12.0).abs() < 1e-6);

        let paused = SmtcSnapshot {
            is_playing: false,
            ..playing
        };
        assert!((paused.interpolated_position_secs(t0 + Duration::from_secs(5)) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn track_debouncer_holds_single_transient_empty_tick_and_clears_on_second() {
        let mut debouncer = SmtcTrackDebouncer::default();
        let track_a = SmtcSnapshot {
            has_session: true,
            title: "Midnight City".to_string(),
            artist: "M83".to_string(),
            is_playing: true,
            ..Default::default()
        };
        let empty = SmtcSnapshot {
            has_session: true,
            title: String::new(),
            is_playing: false,
            ..Default::default()
        };
        let track_b = SmtcSnapshot {
            has_session: true,
            title: "Wait".to_string(),
            artist: "M83".to_string(),
            is_playing: true,
            ..Default::default()
        };

        assert_eq!(debouncer.update(track_a.clone()).title, "Midnight City");
        // 1st transient empty tick preserves last valid track metadata.
        let held = debouncer.update(empty.clone());
        assert_eq!(held.title, "Midnight City");
        assert!(!held.is_playing);
        // 2nd consecutive empty tick clears cleanly.
        assert_eq!(debouncer.update(empty).title, "");
        // New non-empty track switches immediately.
        assert_eq!(debouncer.update(track_b).title, "Wait");
    }
}
