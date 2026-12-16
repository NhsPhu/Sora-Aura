//! Streaming animated GIF (`gif 0.14`) and animated WebP (`image-webp 0.2`) renderer with a
//! strict bounded `sync_channel(3)` ring buffer — NEVER collects all frames into memory!

use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gif::{ColorOutput, DecodeOptions, DisposalMethod};
use image_webp::{DecodingError as WebpDecodingError, WebPDecoder};
use rwe_core::{GpuPreference, PlaybackOverride};
use tracing::{debug, warn};

use crate::backend::{FrameContext, MonitorBackend, RenderOutcome, RendererError};
use crate::d3d11_surface::D3D11Surface;
use crate::static_image::compose_rgba_to_bgra;

/// Hard upper bound on decoded frames in flight in the streaming ring buffer (`architecture.md` §2 & §7).
pub const MAX_INFLIGHT_FRAMES: usize = 3;

const MIN_FRAME_DELAY_MS: u64 = 16;
const DEFAULT_ZERO_DELAY_MS: u64 = 100;

/// Single decoded, viewport-scaled BGRA8 animation frame passed through the bounded channel.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub delay: Duration,
    pub frame_index: u64,
}

#[derive(Debug, Clone)]
enum AnimationSource {
    File(PathBuf),
    Memory(Arc<[u8]>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimFormat {
    Gif,
    Webp,
}

#[derive(Debug, Clone)]
struct RenderParams {
    dst_w: u32,
    dst_h: u32,
    override_cfg: PlaybackOverride,
    uv_rect: [f32; 4],
}

struct DecoderControl {
    stop: AtomicBool,
    paused: AtomicBool,
    /// Protected slot counter (`in_flight` strictly in `0..=MAX_INFLIGHT_FRAMES`).
    slot_mu: Mutex<usize>,
    wake_cv: Condvar,
    params: Mutex<RenderParams>,
    frames_decoded: AtomicU64,
    peak_in_flight: AtomicUsize,
}

impl DecoderControl {
    /// Parks cleanly while paused OR while all [`MAX_INFLIGHT_FRAMES`] slots are occupied,
    /// reserving 1 frame slot BEFORE decoding the next frame so at most 3 decoded frames
    /// ever exist in memory simultaneously.
    fn acquire_decode_slot(&self) -> bool {
        let mut in_flight = self.slot_mu.lock().unwrap_or_else(|e| e.into_inner());
        while !self.stop.load(Ordering::Acquire)
            && (self.paused.load(Ordering::Acquire) || *in_flight >= MAX_INFLIGHT_FRAMES)
        {
            in_flight = self.wake_cv.wait(in_flight).unwrap_or_else(|e| e.into_inner());
        }
        if self.stop.load(Ordering::Acquire) {
            return false;
        }
        *in_flight += 1;
        let _ = self.peak_in_flight.fetch_max(*in_flight, Ordering::AcqRel);
        true
    }

    fn release_decode_slot(&self) {
        let mut in_flight = self.slot_mu.lock().unwrap_or_else(|e| e.into_inner());
        *in_flight = in_flight.saturating_sub(1);
        self.wake_cv.notify_all();
    }

    fn current_in_flight(&self) -> usize {
        *self.slot_mu.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Standalone bounded streaming animation decoder running on a dedicated worker thread.
///
/// Exposed publicly so headless unit tests can verify strict `<= 3`-frame buffering, pause,
/// and deadlock-free stop/join without requiring a Win32 HWND or GPU.
pub struct StreamingAnimationDecoder {
    control: Arc<DecoderControl>,
    rx: Option<Receiver<DecodedFrame>>,
    worker: Option<JoinHandle<()>>,
}

impl StreamingAnimationDecoder {
    /// Starts streaming an animated GIF or WebP file into a bounded `sync_channel(3)`.
    pub fn from_file(
        path: PathBuf,
        dst_w: u32,
        dst_h: u32,
        override_cfg: PlaybackOverride,
    ) -> Result<Self, RendererError> {
        let format = detect_format_from_file(&path)?;
        Self::spawn(
            AnimationSource::File(path),
            format,
            dst_w,
            dst_h,
            override_cfg,
        )
    }

    /// Starts streaming an in-memory animated GIF or WebP buffer (for unit tests).
    pub fn from_bytes(
        bytes: Vec<u8>,
        format: AnimFormat,
        dst_w: u32,
        dst_h: u32,
        override_cfg: PlaybackOverride,
    ) -> Result<Self, RendererError> {
        Self::spawn(
            AnimationSource::Memory(bytes.into()),
            format,
            dst_w,
            dst_h,
            override_cfg,
        )
    }

    fn spawn(
        source: AnimationSource,
        format: AnimFormat,
        dst_w: u32,
        dst_h: u32,
        override_cfg: PlaybackOverride,
    ) -> Result<Self, RendererError> {
        let (tx, rx) = mpsc::sync_channel::<DecodedFrame>(MAX_INFLIGHT_FRAMES);
        let control = Arc::new(DecoderControl {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            slot_mu: Mutex::new(0),
            wake_cv: Condvar::new(),
            params: Mutex::new(RenderParams {
                dst_w: dst_w.max(1),
                dst_h: dst_h.max(1),
                override_cfg: override_cfg.clamped(),
                uv_rect: [0.0, 0.0, 1.0, 1.0],
            }),
            frames_decoded: AtomicU64::new(0),
            peak_in_flight: AtomicUsize::new(0),
        });

        let thread_ctrl = Arc::clone(&control);
        let worker = thread::Builder::new()
            .name("rwe-anim-decoder".to_string())
            .spawn(move || {
                decoder_thread_main(source, format, tx, thread_ctrl);
            })
            .map_err(|e| {
                RendererError::MediaDecode(format!("failed to spawn animation decoder thread: {e}"))
            })?;

        Ok(Self {
            control,
            rx: Some(rx),
            worker: Some(worker),
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.control.paused.store(paused, Ordering::Release);
        if !paused {
            let _guard = self
                .control
                .slot_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.control.wake_cv.notify_all();
        }
    }

    pub fn update_viewport(&self, dst_w: u32, dst_h: u32) {
        let mut p = self
            .control
            .params
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        p.dst_w = dst_w.max(1);
        p.dst_h = dst_h.max(1);
    }

    pub fn update_override(&self, ov: &PlaybackOverride) {
        let mut p = self
            .control
            .params
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        p.override_cfg = ov.clone().clamped();
    }

    pub fn update_uv_rect(&self, uv_rect: [f32; 4]) {
        let mut p = self
            .control
            .params
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        p.uv_rect = uv_rect;
    }

    /// Non-blocking receive of the next buffered frame.
    pub fn try_recv_frame(&self) -> Result<DecodedFrame, TryRecvError> {
        let Some(rx) = &self.rx else {
            return Err(TryRecvError::Disconnected);
        };
        let frame = rx.try_recv()?;
        self.control.release_decode_slot();
        Ok(frame)
    }

    /// Bounded blocking receive (used for the very first frame or deterministic unit tests).
    pub fn recv_frame_timeout(&self, timeout: Duration) -> Option<DecodedFrame> {
        let rx = self.rx.as_ref()?;
        match rx.recv_timeout(timeout) {
            Ok(frame) => {
                self.control.release_decode_slot();
                Some(frame)
            }
            Err(_) => None,
        }
    }

    pub fn frames_decoded(&self) -> u64 {
        self.control.frames_decoded.load(Ordering::Acquire)
    }

    pub fn in_flight_count(&self) -> usize {
        self.control.current_in_flight()
    }

    pub fn peak_in_flight(&self) -> usize {
        self.control.peak_in_flight.load(Ordering::Acquire)
    }

    /// Signals shutdown, drops the receiver FIRST to unblock any full-channel send immediately,
    /// and joins the background decoder thread cleanly.
    pub fn stop_and_join(&mut self) {
        self.control.stop.store(true, Ordering::SeqCst);
        {
            let _guard = self
                .control
                .slot_mu
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            self.control.wake_cv.notify_all();
        }
        // CRITICAL: Dropping `rx` before `join()` guarantees a blocked `SyncSender::send`
        // wakes immediately with `Err(SendError)` — zero possibility of shutdown deadlock!
        self.rx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StreamingAnimationDecoder {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn detect_format_from_file(path: &Path) -> Result<AnimFormat, RendererError> {
    let mut f = File::open(path)?;
    let mut magic = [0u8; 12];
    let n = f.read(&mut magic)?;
    if n >= 4 && &magic[..4] == b"GIF8" {
        return Ok(AnimFormat::Gif);
    }
    if n >= 12 && &magic[..4] == b"RIFF" && &magic[8..12] == b"WEBP" {
        return Ok(AnimFormat::Webp);
    }

    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("gif") => Ok(AnimFormat::Gif),
        Some("webp") => Ok(AnimFormat::Webp),
        _ => Err(RendererError::UnsupportedFormat(format!(
            "animated image backend supports GIF and animated WebP only: {}",
            path.display()
        ))),
    }
}

fn decoder_thread_main(
    source: AnimationSource,
    format: AnimFormat,
    tx: SyncSender<DecodedFrame>,
    ctrl: Arc<DecoderControl>,
) {
    let mut global_frame_idx = 0u64;

    while !ctrl.stop.load(Ordering::Acquire) {
        let loop_res = match (&source, format) {
            (AnimationSource::File(path), AnimFormat::Gif) => match File::open(path) {
                Ok(file) => stream_gif_pass(BufReader::new(file), &tx, &ctrl, &mut global_frame_idx),
                Err(err) => Err(RendererError::Io(err)),
            },
            (AnimationSource::Memory(bytes), AnimFormat::Gif) => stream_gif_pass(
                Cursor::new(bytes.as_ref()),
                &tx,
                &ctrl,
                &mut global_frame_idx,
            ),
            (AnimationSource::File(path), AnimFormat::Webp) => match File::open(path) {
                Ok(file) => {
                    stream_webp_pass(BufReader::new(file), &tx, &ctrl, &mut global_frame_idx)
                }
                Err(err) => Err(RendererError::Io(err)),
            },
            (AnimationSource::Memory(bytes), AnimFormat::Webp) => stream_webp_pass(
                Cursor::new(bytes.as_ref()),
                &tx,
                &ctrl,
                &mut global_frame_idx,
            ),
        };

        match loop_res {
            Ok(StreamPassResult::CompletedLoop) => {
                // Infinite wallpaper loop; restart stream cleanly from byte 0.
                continue;
            }
            Ok(StreamPassResult::StaticSingleFrame) => {
                // Single-frame image: wait silently until stopped.
                let mut guard = ctrl.slot_mu.lock().unwrap_or_else(|e| e.into_inner());
                while !ctrl.stop.load(Ordering::Acquire) {
                    guard = ctrl.wake_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                break;
            }
            Ok(StreamPassResult::Stopped) => break,
            Err(err) => {
                warn!("Streaming animation decoder stopped on error: {err}");
                break;
            }
        }
    }
    debug!("Animation decoder thread exited cleanly");
}

enum StreamPassResult {
    CompletedLoop,
    StaticSingleFrame,
    Stopped,
}

fn send_frame_with_slot(
    tx: &SyncSender<DecodedFrame>,
    ctrl: &DecoderControl,
    frame: DecodedFrame,
) -> bool {
    if ctrl.stop.load(Ordering::Acquire) {
        ctrl.release_decode_slot();
        return false;
    }
    match tx.send(frame) {
        Ok(()) => {
            ctrl.frames_decoded.fetch_add(1, Ordering::AcqRel);
            true
        }
        Err(_) => {
            ctrl.release_decode_slot();
            false
        }
    }
}

fn stream_gif_pass<R: Read>(
    reader: R,
    tx: &SyncSender<DecodedFrame>,
    ctrl: &DecoderControl,
    global_frame_idx: &mut u64,
) -> Result<StreamPassResult, RendererError> {
    let mut opts = DecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);

    let mut decoder = opts
        .read_info(reader)
        .map_err(|e| RendererError::MediaDecode(format!("GIF header decode error: {e}")))?;

    let canvas_w = decoder.width().max(1) as usize;
    let canvas_h = decoder.height().max(1) as usize;
    let mut canvas = vec![0u8; canvas_w * canvas_h * 4];
    let mut prev_backup: Option<Vec<u8>> = None;
    let mut frames_in_pass = 0u64;

    loop {
        if !ctrl.acquire_decode_slot() {
            return Ok(StreamPassResult::Stopped);
        }

        let next = decoder
            .read_next_frame()
            .map_err(|e| RendererError::MediaDecode(format!("GIF frame decode error: {e}")));
        let frame = match next {
            Ok(Some(f)) => f,
            Ok(None) => {
                ctrl.release_decode_slot();
                break;
            }
            Err(err) => {
                ctrl.release_decode_slot();
                return Err(err);
            }
        };

        let dispose = frame.dispose;
        let left = frame.left as usize;
        let top = frame.top as usize;
        let fw = frame.width as usize;
        let fh = frame.height as usize;

        if dispose == DisposalMethod::Previous {
            let backup = prev_backup.get_or_insert_with(|| vec![0u8; canvas.len()]);
            backup.copy_from_slice(&canvas);
        }

        // Composite RGBA sub-rectangle onto canvas respecting GIF transparency.
        for row in 0..fh {
            let cy = top + row;
            if cy >= canvas_h {
                break;
            }
            for col in 0..fw {
                let cx = left + col;
                if cx >= canvas_w {
                    break;
                }
                let src_idx = (row * fw + col) * 4;
                if src_idx + 3 >= frame.buffer.len() {
                    break;
                }
                let alpha = frame.buffer[src_idx + 3];
                if alpha > 0 {
                    let dst_idx = (cy * canvas_w + cx) * 4;
                    canvas[dst_idx..dst_idx + 4].copy_from_slice(&frame.buffer[src_idx..src_idx + 4]);
                }
            }
        }

        let delay_ms = if frame.delay == 0 {
            DEFAULT_ZERO_DELAY_MS
        } else {
            (frame.delay as u64 * 10).max(MIN_FRAME_DELAY_MS)
        };

        let params = ctrl
            .params
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let bgra = compose_rgba_to_bgra(
            &canvas,
            canvas_w as u32,
            canvas_h as u32,
            params.dst_w,
            params.dst_h,
            &params.override_cfg,
            params.uv_rect,
        );

        let decoded = DecodedFrame {
            bgra,
            width: params.dst_w,
            height: params.dst_h,
            delay: Duration::from_millis(delay_ms),
            frame_index: *global_frame_idx,
        };
        *global_frame_idx += 1;
        frames_in_pass += 1;

        if !send_frame_with_slot(tx, ctrl, decoded) {
            return Ok(StreamPassResult::Stopped);
        }

        // Apply post-frame GIF disposal method
        match dispose {
            DisposalMethod::Background => {
                for row in 0..fh {
                    let cy = top + row;
                    if cy >= canvas_h {
                        break;
                    }
                    for col in 0..fw {
                        let cx = left + col;
                        if cx >= canvas_w {
                            break;
                        }
                        let dst_idx = (cy * canvas_w + cx) * 4;
                        canvas[dst_idx..dst_idx + 4].fill(0);
                    }
                }
            }
            DisposalMethod::Previous => {
                if let Some(backup) = &prev_backup {
                    canvas.copy_from_slice(backup);
                }
            }
            DisposalMethod::Keep | DisposalMethod::Any => {}
        }
    }

    if frames_in_pass <= 1 {
        Ok(StreamPassResult::StaticSingleFrame)
    } else {
        Ok(StreamPassResult::CompletedLoop)
    }
}

fn stream_webp_pass<R: BufRead + Seek>(
    reader: R,
    tx: &SyncSender<DecodedFrame>,
    ctrl: &DecoderControl,
    global_frame_idx: &mut u64,
) -> Result<StreamPassResult, RendererError> {
    let mut decoder = WebPDecoder::new(reader)
        .map_err(|e| RendererError::MediaDecode(format!("WebP header decode error: {e}")))?;

    let (w, h) = decoder.dimensions();
    let has_alpha = decoder.has_alpha();
    let out_size = decoder
        .output_buffer_size()
        .ok_or_else(|| RendererError::MediaDecode("WebP dimensions overflow".to_string()))?;

    let mut raw_buf = vec![0u8; out_size];
    let mut rgba_scratch = if has_alpha {
        Vec::new()
    } else {
        vec![255u8; (w as usize) * (h as usize) * 4]
    };

    if !decoder.is_animated() {
        if !ctrl.acquire_decode_slot() {
            return Ok(StreamPassResult::Stopped);
        }
        if let Err(err) = decoder.read_image(&mut raw_buf) {
            ctrl.release_decode_slot();
            return Err(RendererError::MediaDecode(format!(
                "WebP image decode error: {err}"
            )));
        }
        let rgba_slice = ensure_rgba_slice(&raw_buf, has_alpha, &mut rgba_scratch);
        let params = ctrl
            .params
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let bgra = compose_rgba_to_bgra(
            rgba_slice,
            w,
            h,
            params.dst_w,
            params.dst_h,
            &params.override_cfg,
            params.uv_rect,
        );
        let decoded = DecodedFrame {
            bgra,
            width: params.dst_w,
            height: params.dst_h,
            delay: Duration::from_millis(DEFAULT_ZERO_DELAY_MS),
            frame_index: *global_frame_idx,
        };
        *global_frame_idx += 1;
        let _ = send_frame_with_slot(tx, ctrl, decoded);
        return Ok(StreamPassResult::StaticSingleFrame);
    }

    loop {
        if !ctrl.acquire_decode_slot() {
            return Ok(StreamPassResult::Stopped);
        }

        match decoder.read_frame(&mut raw_buf) {
            Ok(delay_ms) => {
                let effective_ms = if delay_ms == 0 {
                    DEFAULT_ZERO_DELAY_MS
                } else {
                    (delay_ms as u64).max(MIN_FRAME_DELAY_MS)
                };
                let rgba_slice = ensure_rgba_slice(&raw_buf, has_alpha, &mut rgba_scratch);
                let params = ctrl
                    .params
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let bgra = compose_rgba_to_bgra(
                    rgba_slice,
                    w,
                    h,
                    params.dst_w,
                    params.dst_h,
                    &params.override_cfg,
                    params.uv_rect,
                );
                let decoded = DecodedFrame {
                    bgra,
                    width: params.dst_w,
                    height: params.dst_h,
                    delay: Duration::from_millis(effective_ms),
                    frame_index: *global_frame_idx,
                };
                *global_frame_idx += 1;
                if !send_frame_with_slot(tx, ctrl, decoded) {
                    return Ok(StreamPassResult::Stopped);
                }
            }
            Err(WebpDecodingError::NoMoreFrames) => {
                ctrl.release_decode_slot();
                decoder.reset_animation();
                if ctrl.stop.load(Ordering::Acquire) {
                    return Ok(StreamPassResult::Stopped);
                }
            }
            Err(err) => {
                ctrl.release_decode_slot();
                return Err(RendererError::MediaDecode(format!(
                    "WebP animation frame error: {err}"
                )));
            }
        }
    }
}

fn ensure_rgba_slice<'a>(raw: &'a [u8], has_alpha: bool, scratch: &'a mut [u8]) -> &'a [u8] {
    if has_alpha {
        raw
    } else {
        let (rgb_chunks, _) = raw.as_chunks::<3>();
        let (rgba_chunks, _) = scratch.as_chunks_mut::<4>();
        for (rgb, rgba) in rgb_chunks.iter().zip(rgba_chunks.iter_mut()) {
            rgba[0] = rgb[0];
            rgba[1] = rgb[1];
            rgba[2] = rgb[2];
            rgba[3] = 255;
        }
        scratch
    }
}

/// D3D11 streaming animated GIF / WebP backend (`<= 3` frames in flight).
pub struct AnimatedImageBackend {
    surface: Option<D3D11Surface>,
    decoder: Option<StreamingAnimationDecoder>,
    width: u32,
    height: u32,
    playback_rate: f32,
    last_uv_rect: [f32; 4],
    next_frame_at: Option<Instant>,
    paused: bool,
    presented_first_frame: bool,
}

impl AnimatedImageBackend {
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
        let clamped = override_cfg.clamped();
        let surface = D3D11Surface::new(hwnd, w, h, gpu_pref, false)?;
        let decoder = StreamingAnimationDecoder::from_file(path, w, h, clamped.clone())?;

        Ok(Self {
            surface: Some(surface),
            decoder: Some(decoder),
            width: w,
            height: h,
            playback_rate: clamped.playback_rate,
            last_uv_rect: [0.0, 0.0, 1.0, 1.0],
            next_frame_at: None,
            paused: false,
            presented_first_frame: false,
        })
    }
}

impl MonitorBackend for AnimatedImageBackend {
    fn backend_label(&self) -> &'static str {
        "Animated D3D11"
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
        if let Some(decoder) = &self.decoder {
            decoder.update_viewport(w, h);
        }
        self.width = w;
        self.height = h;
        Ok(())
    }

    fn apply_playback_override(
        &mut self,
        ov: &rwe_core::PlaybackOverride,
    ) -> Result<(), RendererError> {
        let clamped = ov.clone().clamped();
        self.playback_rate = clamped.playback_rate;
        if let Some(decoder) = &self.decoder {
            decoder.update_override(&clamped);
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
        if let Some(decoder) = &self.decoder {
            decoder.set_paused(paused);
        }
        if !paused {
            // Present promptly on resume rather than waiting out a stale timestamp.
            self.next_frame_at = None;
        }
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
            if let Some(decoder) = &self.decoder {
                decoder.update_uv_rect(ctx.uv_rect);
            }
        }

        let now = Instant::now();
        if let Some(deadline) = self.next_frame_at
            && now < deadline
        {
            return Ok(RenderOutcome::Skipped);
        }

        let Some(decoder) = &self.decoder else {
            return Ok(RenderOutcome::IdleNoRedraw);
        };
        let Some(surface) = &mut self.surface else {
            return Ok(RenderOutcome::IdleNoRedraw);
        };

        let frame = if !self.presented_first_frame {
            match decoder.try_recv_frame() {
                Ok(f) => Some(f),
                Err(TryRecvError::Empty) => decoder.recv_frame_timeout(Duration::from_millis(50)),
                Err(TryRecvError::Disconnected) => None,
            }
        } else {
            decoder.try_recv_frame().ok()
        };

        let Some(frame) = frame else {
            return Ok(RenderOutcome::Skipped);
        };

        // Ignore stale-sized frames produced just before a resize.
        if frame.width != self.width || frame.height != self.height {
            return Ok(RenderOutcome::Skipped);
        }

        let outcome = surface.upload_and_present_bgra(&frame.bgra, frame.width, frame.height, 0)?;
        if outcome == RenderOutcome::Presented {
            self.presented_first_frame = true;
            let rate = self.playback_rate.clamp(0.25, 2.0) as f64;
            let scaled_secs = (frame.delay.as_secs_f64() / rate).max(0.010);
            self.next_frame_at = Some(now + Duration::from_secs_f64(scaled_secs));
        }
        Ok(outcome)
    }

    fn stop_and_free_memory(mut self: Box<Self>) {
        if let Some(mut dec) = self.decoder.take() {
            dec.stop_and_join();
        }
        self.surface = None;
    }

    fn vram_usage_bytes(&self) -> u64 {
        self.surface
            .as_ref()
            .map(D3D11Surface::query_adapter_vram_bytes)
            .unwrap_or(0)
    }
}

impl Drop for AnimatedImageBackend {
    fn drop(&mut self) {
        if let Some(mut dec) = self.decoder.take() {
            dec.stop_and_join();
        }
        self.surface = None;
    }
}
