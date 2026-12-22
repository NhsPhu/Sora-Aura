//! Non-blocking Win32 Named Pipe IPC client, 1 Hz / 2 Hz reactive telemetry poller,
//! daemon launcher, and <= 30 Hz live slider throttler with 300 ms debounced DB persistence.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rwe_core::ipc::{
    IpcEnvelope, IpcRequest, IpcResponse, PIPE_NAME, read_frame, write_frame,
};
use rwe_core::{
    ActivePlaylistState, AppSettings, DaemonTelemetry, DesktopWidgetsSettings, LayoutMode,
    MonitorAssignment, MonitorInfo, PerformanceRules, PlaybackOverride, ProcessSummary,
    TaskbarSettings, TaskbarWidgetSettings, UpdateCheckResult, Wallpaper, WeatherCityMatch,
    WidgetPackageInstallResult, WidgetPackageSummary,
};

use crate::logic::format_mb;

/// Minimum interval between live `persist: false` slider IPC packets (~29.4 Hz <= 30 Hz cap).
pub const LIVE_SLIDER_MIN_INTERVAL: Duration = Duration::from_millis(34);

/// Debounce delay before flushing a final `persist: true` commit after slider drag pauses.
pub const SLIDER_DEBOUNCE_COMMIT: Duration = Duration::from_millis(300);

/// Connection state between `SoraAura` (`wallpaper-ui`) and `SoraAuraDaemon`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonStatus {
    Connecting,
    Online { daemon_pid: u32, version: String },
    Offline { reason: String },
}

impl DaemonStatus {
    pub fn is_online(&self) -> bool {
        matches!(self, Self::Online { .. })
    }
}

/// Commands queued from UI thread to the background IPC worker thread.
enum WorkerCommand {
    Send(Box<IpcRequest>),
    SetPollInterval(Duration),
    Reconnect,
    Shutdown,
}

/// Events emitted by the background IPC worker back to the UI thread.
#[derive(Debug, Clone)]
pub enum IpcEvent {
    StatusChanged(DaemonStatus),
    Telemetry(DaemonTelemetry),
    State {
        monitors: Vec<MonitorInfo>,
        layout_mode: LayoutMode,
        assignments: BTreeMap<String, MonitorAssignment>,
        settings: AppSettings,
        rules: PerformanceRules,
    },
    Applied {
        applied_monitors: Vec<String>,
        warnings: Vec<String>,
    },
    PlaybackState {
        is_paused: bool,
        is_muted: bool,
    },
    ProfileSaved {
        profile_id: String,
    },
    ImportResult {
        imported: Vec<Wallpaper>,
        skipped: Vec<String>,
        errors: Vec<String>,
    },
    PlaylistState(ActivePlaylistState),
    RunningProcesses(Vec<ProcessSummary>),
    SettingsUpdated {
        hotkey_conflicts: Vec<String>,
    },
    Reloaded {
        strategy_used: String,
        monitors_attached: usize,
    },
    WeatherCities(Vec<WeatherCityMatch>),
    UpdateInfo(UpdateCheckResult),
    WidgetPackages(Vec<WidgetPackageSummary>),
    WidgetPackageInstalled(WidgetPackageInstallResult),
    DaemonError {
        code: String,
        message: String,
    },
    CommandAck,
}

/// Non-blocking IPC client owning a single background Win32 Named Pipe worker thread.
pub struct IpcClient {
    cmd_tx: Sender<WorkerCommand>,
    evt_rx: Receiver<IpcEvent>,
    latest_silent_telemetry: Arc<Mutex<Option<DaemonTelemetry>>>,
    watch_system_metrics: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    last_poll_interval: Duration,
}

impl IpcClient {
    /// Starts the background Named Pipe worker thread. Calls `ctx.request_repaint()` ONLY when
    /// an event or visibly changed telemetry arrives so the UI remains at **0 FPS** when idle.
    pub fn start(ctx: egui::Context, base_poll_ms: u64) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let latest_silent_telemetry = Arc::new(Mutex::new(None));
        let silent_tel_worker = Arc::clone(&latest_silent_telemetry);
        let watch_system_metrics = Arc::new(AtomicBool::new(false));
        let watch_metrics_worker = Arc::clone(&watch_system_metrics);
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_worker = Arc::clone(&shutdown);
        let initial_interval = Duration::from_millis(base_poll_ms.clamp(250, 5000));

        let worker = thread::Builder::new()
            .name("rwe-ui-ipc".to_string())
            .spawn(move || {
                run_ipc_worker(
                    cmd_rx,
                    evt_tx,
                    silent_tel_worker,
                    watch_metrics_worker,
                    ctx,
                    shutdown_worker,
                    initial_interval,
                );
            })
            .ok();

        Self {
            cmd_tx,
            evt_rx,
            latest_silent_telemetry,
            watch_system_metrics,
            shutdown,
            worker,
            last_poll_interval: initial_interval,
        }
    }

    /// Queues an `IpcRequest` to be sent asynchronously on the IPC thread (never blocks UI!).
    pub fn send(&self, request: IpcRequest) {
        let _ = self.cmd_tx.send(WorkerCommand::Send(Box::new(request)));
    }

    /// Requests the current list of installed declarative widget packages (built-in & custom).
    pub fn list_widget_packages(&self) {
        self.send(IpcRequest::ListWidgetPackages);
    }

    /// Installs a `.soraw` / `.auraw` widget package via the daemon.
    pub fn install_widget_package(&self, path: PathBuf, force: bool) {
        self.send(IpcRequest::InstallWidgetPackage { path, force });
    }

    /// Uninstalls a user-installed declarative widget package by ID.
    pub fn uninstall_widget_package(&self, package_id: impl Into<String>) {
        self.send(IpcRequest::UninstallWidgetPackage {
            package_id: package_id.into(),
        });
    }

    /// Requests the daemon to rescan and reload declarative widget packages from disk.
    pub fn reload_widget_packages(&self) {
        self.send(IpcRequest::ReloadWidgetPackages);
    }

    /// Triggers an immediate handshake + state refresh.
    pub fn reconnect(&self) {
        let _ = self.cmd_tx.send(WorkerCommand::Reconnect);
    }

    /// Adjusts telemetry poll cadence (`1000 ms` default, `500 ms` on Performance view).
    pub fn set_fast_telemetry(&mut self, fast: bool, base_poll_ms: u64) {
        let target = if fast {
            Duration::from_millis((base_poll_ms / 2).clamp(400, 500))
        } else {
            Duration::from_millis(base_poll_ms.clamp(500, 2000))
        };
        if target != self.last_poll_interval {
            self.last_poll_interval = target;
            let _ = self.cmd_tx.send(WorkerCommand::SetPollInterval(target));
        }
    }

    /// Enables or disables waking the UI thread on host `system_metrics` (CPU/RAM/Network/Battery)
    /// changes — active only on `Taskbar` and `Widgets` views where live system previews render.
    pub fn set_watch_system_metrics(&self, watch: bool) {
        self.watch_system_metrics.store(watch, Ordering::Relaxed);
    }

    /// Drains all pending events without blocking, folding in any silent background telemetry
    /// snapshot that arrived without needing an immediate repaint wake.
    pub fn drain_events(&self) -> Vec<IpcEvent> {
        let mut events = Vec::new();
        if let Ok(mut guard) = self.latest_silent_telemetry.lock()
            && let Some(tel) = guard.take()
        {
            events.push(IpcEvent::Telemetry(tel));
        }
        while let Ok(evt) = self.evt_rx.try_recv() {
            events.push(evt);
        }
        events
    }

    /// Cleanly stops the background IPC worker thread.
    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(WorkerCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for IpcClient {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Resolves the daemon executable path to launch: prefers sibling `SoraAuraDaemon.exe` next to the
/// running UI executable, falls back to legacy sibling `wallpaper-daemon.exe` for dev/test builds,
/// and finally returns `SoraAuraDaemon.exe` for PATH lookup.
pub fn resolve_daemon_exe_path(current_exe: Option<&Path>) -> PathBuf {
    if let Some(dir) = current_exe.and_then(Path::parent) {
        let primary = dir.join("SoraAuraDaemon.exe");
        if primary.is_file() {
            return primary;
        }
        let legacy = dir.join("wallpaper-daemon.exe");
        if legacy.is_file() {
            return legacy;
        }
    }
    PathBuf::from("SoraAuraDaemon.exe")
}

/// Spawns sibling `SoraAuraDaemon.exe` next to `SoraAura.exe` (with fallback to
/// `wallpaper-daemon.exe` for dev/test ergonomics).
pub fn spawn_daemon_process() -> Result<u32, String> {
    let current_exe = std::env::current_exe().ok();
    let exe_path = resolve_daemon_exe_path(current_exe.as_deref());

    let spawn_one = |path: &Path| -> std::io::Result<std::process::Child> {
        let mut cmd = std::process::Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        }
        cmd.spawn()
    };

    match spawn_one(&exe_path) {
        Ok(child) => Ok(child.id()),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && exe_path == Path::new("SoraAuraDaemon.exe") =>
        {
            let fallback = Path::new("wallpaper-daemon.exe");
            let child = spawn_one(fallback).map_err(|fallback_err| {
                format!(
                    "Could not launch '{}' ({err}) or fallback '{}': {fallback_err}",
                    exe_path.display(),
                    fallback.display()
                )
            })?;
            Ok(child.id())
        }
        Err(err) => Err(format!("Could not launch '{}': {err}", exe_path.display())),
    }
}

fn run_ipc_worker(
    cmd_rx: Receiver<WorkerCommand>,
    evt_tx: Sender<IpcEvent>,
    latest_silent_telemetry: Arc<Mutex<Option<DaemonTelemetry>>>,
    watch_system_metrics: Arc<AtomicBool>,
    ctx: egui::Context,
    shutdown: Arc<AtomicBool>,
    mut poll_interval: Duration,
) {
    let req_seq = AtomicU64::new(1);
    let mut is_online = false;
    let mut emitted_offline = false;
    let mut last_reconnect_attempt = Instant::now() - Duration::from_secs(10);
    let last_woken_telemetry: Mutex<Option<DaemonTelemetry>> = Mutex::new(None);

    let emit = |evt: IpcEvent| {
        if let IpcEvent::Telemetry(ref tel) = evt
            && let Ok(mut guard) = last_woken_telemetry.lock()
        {
            *guard = Some(tel.clone());
        }
        if let Ok(mut silent) = latest_silent_telemetry.lock() {
            *silent = None;
        }
        if evt_tx.send(evt).is_ok() {
            ctx.request_repaint();
        }
    };

    // Initial connect + state bootstrap
    if try_bootstrap_connection(&req_seq, &emit, true) {
        is_online = true;
    } else {
        emitted_offline = true;
    }

    let mut next_telemetry_at = Instant::now() + poll_interval;

    while !shutdown.load(Ordering::Relaxed) {
        let now = Instant::now();
        let wait = next_telemetry_at.saturating_duration_since(now).min(Duration::from_millis(500));

        match cmd_rx.recv_timeout(wait) {
            Ok(WorkerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(WorkerCommand::SetPollInterval(new_interval)) => {
                poll_interval = new_interval;
                next_telemetry_at = Instant::now() + poll_interval;
            }
            Ok(WorkerCommand::Reconnect) => {
                last_reconnect_attempt = Instant::now();
                is_online = try_bootstrap_connection(&req_seq, &emit, true);
                emitted_offline = !is_online;
                next_telemetry_at = Instant::now() + poll_interval;
            }
            Ok(WorkerCommand::Send(request)) => {
                let id = req_seq.fetch_add(1, Ordering::Relaxed);
                match pipe_roundtrip(id, &request) {
                    Ok(response) => {
                        if !is_online {
                            is_online = try_bootstrap_connection(&req_seq, &emit, false);
                            emitted_offline = !is_online;
                        }
                        dispatch_response(response, &emit);
                    }
                    Err(err) => {
                        if is_online || !emitted_offline {
                            is_online = false;
                            emitted_offline = true;
                            emit(IpcEvent::StatusChanged(DaemonStatus::Offline {
                                reason: err,
                            }));
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        if shutdown.load(Ordering::Relaxed) {
            break;
        }

        let now = Instant::now();
        if now >= next_telemetry_at {
            if is_online {
                let id = req_seq.fetch_add(1, Ordering::Relaxed);
                match pipe_roundtrip(id, &IpcRequest::GetTelemetry) {
                    Ok(IpcResponse::Telemetry(tel)) => {
                        let watch_sys = watch_system_metrics.load(Ordering::Relaxed);
                        let should_wake = last_woken_telemetry
                            .lock()
                            .ok()
                            .and_then(|g| {
                                g.as_ref()
                                    .map(|prev| telemetry_visibly_changed(prev, &tel, watch_sys))
                            })
                            .unwrap_or(true);
                        if should_wake {
                            emit(IpcEvent::Telemetry(tel));
                        } else if let Ok(mut silent) = latest_silent_telemetry.lock() {
                            *silent = Some(tel);
                        }
                    }
                    Ok(response) => dispatch_response(response, &emit),
                    Err(err) => {
                        is_online = false;
                        emitted_offline = true;
                        emit(IpcEvent::StatusChanged(DaemonStatus::Offline {
                            reason: err,
                        }));
                    }
                }
            } else if now.duration_since(last_reconnect_attempt) >= Duration::from_secs(3) {
                // Low-frequency passive reconnect probe (every 3s while offline).
                // Do not emit duplicate Offline events so idle UI remains strictly at 0 FPS.
                last_reconnect_attempt = now;
                if try_bootstrap_connection(&req_seq, &emit, !emitted_offline) {
                    is_online = true;
                    emitted_offline = false;
                } else {
                    emitted_offline = true;
                }
            }
            next_telemetry_at = Instant::now() + poll_interval;
        }
    }
}

fn try_bootstrap_connection(
    req_seq: &AtomicU64,
    emit: &impl Fn(IpcEvent),
    emit_offline_on_err: bool,
) -> bool {
    let ping_id = req_seq.fetch_add(1, Ordering::Relaxed);
    match pipe_roundtrip(ping_id, &IpcRequest::Ping) {
        Ok(IpcResponse::Pong {
            daemon_pid,
            version,
            ..
        }) => {
            emit(IpcEvent::StatusChanged(DaemonStatus::Online {
                daemon_pid,
                version,
            }));
            let state_id = req_seq.fetch_add(1, Ordering::Relaxed);
            if let Ok(resp) = pipe_roundtrip(state_id, &IpcRequest::GetState) {
                dispatch_response(resp, emit);
            }
            let tel_id = req_seq.fetch_add(1, Ordering::Relaxed);
            if let Ok(resp) = pipe_roundtrip(tel_id, &IpcRequest::GetTelemetry) {
                dispatch_response(resp, emit);
            }
            let pkg_id = req_seq.fetch_add(1, Ordering::Relaxed);
            if let Ok(resp) = pipe_roundtrip(pkg_id, &IpcRequest::ListWidgetPackages) {
                dispatch_response(resp, emit);
            }
            true
        }
        Ok(other) => {
            dispatch_response(other, emit);
            true
        }
        Err(reason) => {
            if emit_offline_on_err {
                emit(IpcEvent::StatusChanged(DaemonStatus::Offline { reason }));
            }
            false
        }
    }
}

fn dispatch_response(response: IpcResponse, emit: &impl Fn(IpcEvent)) {
    match response {
        IpcResponse::Pong {
            daemon_pid,
            version,
            ..
        } => emit(IpcEvent::StatusChanged(DaemonStatus::Online {
            daemon_pid,
            version,
        })),
        IpcResponse::Telemetry(tel) => emit(IpcEvent::Telemetry(tel)),
        IpcResponse::State {
            monitors,
            layout_mode,
            assignments,
            settings,
            rules,
        } => emit(IpcEvent::State {
            monitors,
            layout_mode,
            assignments,
            settings,
            rules,
        }),
        IpcResponse::Applied {
            applied_monitors,
            warnings,
        } => emit(IpcEvent::Applied {
            applied_monitors,
            warnings,
        }),
        IpcResponse::Ok => emit(IpcEvent::CommandAck),
        IpcResponse::PlaybackState {
            is_paused,
            is_muted,
        } => emit(IpcEvent::PlaybackState {
            is_paused,
            is_muted,
        }),
        IpcResponse::ProfileSaved { profile_id } => emit(IpcEvent::ProfileSaved { profile_id }),
        IpcResponse::ImportResult {
            imported,
            skipped,
            errors,
        } => emit(IpcEvent::ImportResult {
            imported,
            skipped,
            errors,
        }),
        IpcResponse::PlaylistState(state) => emit(IpcEvent::PlaylistState(state)),
        IpcResponse::RunningProcesses(procs) => emit(IpcEvent::RunningProcesses(procs)),
        IpcResponse::SettingsUpdated { hotkey_conflicts } => {
            emit(IpcEvent::SettingsUpdated { hotkey_conflicts })
        }
        IpcResponse::Reloaded {
            strategy_used,
            monitors_attached,
        } => emit(IpcEvent::Reloaded {
            strategy_used,
            monitors_attached,
        }),
        IpcResponse::WeatherCities { results } => emit(IpcEvent::WeatherCities(results)),
        IpcResponse::UpdateInfo(info) => emit(IpcEvent::UpdateInfo(info)),
        IpcResponse::WidgetPackages(packages) => emit(IpcEvent::WidgetPackages(packages)),
        IpcResponse::WidgetPackageInstalled(result) => {
            emit(IpcEvent::WidgetPackageInstalled(result))
        }
        IpcResponse::Error { code, message } => emit(IpcEvent::DaemonError { code, message }),
    }
}

/// Returns `true` only when a `DaemonTelemetry` snapshot differs in any UI-displayed field from
/// `prev`, allowing the open Studio UI to sleep at **0 FPS (`0.00%` CPU)** when metrics are steady.
pub fn telemetry_visibly_changed(
    prev: &DaemonTelemetry,
    next: &DaemonTelemetry,
    include_system_metrics: bool,
) -> bool {
    if prev.daemon_pid != next.daemon_pid
        || prev.global_paused != next.global_paused
        || prev.global_muted != next.global_muted
        || prev.attach_strategy != next.attach_strategy
        || prev.taskbar_status != next.taskbar_status
        || prev.desktop_widgets_status != next.desktop_widgets_status
        || format_mb(prev.private_ram_bytes) != format_mb(next.private_ram_bytes)
        || format_mb(prev.vram_bytes) != format_mb(next.vram_bytes)
        || (prev.gpu_percent * 10.0).round() as i32 != (next.gpu_percent * 10.0).round() as i32
        || prev.monitors.len() != next.monitors.len()
    {
        return true;
    }

    for (a, b) in prev.monitors.iter().zip(&next.monitors) {
        if a.monitor_key != b.monitor_key
            || a.wallpaper_id != b.wallpaper_id
            || a.wallpaper_title != b.wallpaper_title
            || a.state != b.state
            || a.pause_reason != b.pause_reason
            || a.fps.round() as i32 != b.fps.round() as i32
            || a.backend_label != b.backend_label
            || a.last_error != b.last_error
        {
            return true;
        }
    }

    if include_system_metrics {
        let pm = &prev.system_metrics;
        let nm = &next.system_metrics;
        if pm.cpu_percent.round() as i32 != nm.cpu_percent.round() as i32
            || pm.ram_percent != nm.ram_percent
            || pm.net_down_bps / 1024 != nm.net_down_bps / 1024
            || pm.net_up_bps / 1024 != nm.net_up_bps / 1024
            || pm.battery_percent != nm.battery_percent
            || pm.battery_charging != nm.battery_charging
            || pm.on_ac_power != nm.on_ac_power
        {
            return true;
        }
    }

    false
}

/// Sends a single framed `IpcRequest` over `\\.\pipe\sora-aura-v1` and reads one response.
#[cfg(windows)]
fn pipe_roundtrip(request_id: u64, request: &IpcRequest) -> Result<IpcResponse, String> {
    use std::fs::File;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Foundation::{ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING,
    };
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::core::PCWSTR;

    let pipe_wide: Vec<u16> = std::ffi::OsStr::new(PIPE_NAME)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut attempts = 0u8;
    let handle = loop {
        // SAFETY: `pipe_wide` is a valid null-terminated UTF-16 pipe path.
        let res = unsafe {
            CreateFileW(
                PCWSTR(pipe_wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        match res {
            Ok(h) => break h,
            Err(err) => {
                attempts += 1;
                if err.code() == ERROR_PIPE_BUSY.to_hresult() && attempts <= 3 {
                    // SAFETY: `pipe_wide` is valid null-terminated UTF-16; bounded 250 ms wait.
                    let waited = unsafe { WaitNamedPipeW(PCWSTR(pipe_wide.as_ptr()), 250) };
                    if waited.as_bool() {
                        continue;
                    }
                }
                return Err(format!("Daemon pipe unavailable ({err})"));
            }
        }
    };

    // SAFETY: `handle` is an exclusively owned valid Win32 file handle returned by `CreateFileW`.
    let mut pipe = unsafe { File::from_raw_handle(handle.0) };

    let envelope = IpcEnvelope::new(request_id, request);
    write_frame(&mut pipe, &envelope).map_err(|e| format!("IPC write error: {e}"))?;
    let reply: IpcEnvelope<IpcResponse> =
        read_frame(&mut pipe).map_err(|e| format!("IPC read error: {e}"))?;
    Ok(reply.payload)
}

#[cfg(not(windows))]
fn pipe_roundtrip(_request_id: u64, _request: &IpcRequest) -> Result<IpcResponse, String> {
    Err("Windows Named Pipes are only available on Windows".to_string())
}

// ============================================================================
// Live Slider Throttler (<= 30 Hz live preview + 300 ms debounced DB persist)
// ============================================================================

#[derive(Debug, Clone)]
struct PendingOverride {
    wallpaper_id: String,
    override_cfg: PlaybackOverride,
    last_live_sent: Option<Instant>,
    last_changed: Instant,
    needs_persist: bool,
}

#[derive(Debug, Clone)]
struct PendingProperty {
    wallpaper_id: String,
    prop_key: String,
    value: serde_json::Value,
    last_live_sent: Option<Instant>,
    last_changed: Instant,
    needs_persist: bool,
}

#[derive(Debug, Clone)]
struct PendingTaskbarUpdate {
    taskbar: Option<TaskbarSettings>,
    widget: Option<TaskbarWidgetSettings>,
    last_live_sent: Option<Instant>,
    last_changed: Instant,
    needs_persist: bool,
}

#[derive(Debug, Clone)]
struct PendingDesktopWidgetsUpdate {
    config: DesktopWidgetsSettings,
    last_live_sent: Option<Instant>,
    last_changed: Instant,
    needs_persist: bool,
}

/// Coalesces live slider drags so IPC pushes stay `<= 30 Hz` (`persist: false`) while ensuring a
/// single final `persist: true` database commit on pointer release or after `300 ms` inactivity.
#[derive(Debug, Default)]
pub struct LiveSliderThrottler {
    pending_override: Option<PendingOverride>,
    pending_props: HashMap<(String, String), PendingProperty>,
    pending_taskbar: Option<PendingTaskbarUpdate>,
    pending_desktop_widgets: Option<PendingDesktopWidgetsUpdate>,
}

impl LiveSliderThrottler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a live playback-override edit; returns an `IpcRequest` immediately only if the
    /// `<= 30 Hz` window has elapsed (`persist: false`).
    pub fn on_override_changed(
        &mut self,
        wallpaper_id: &str,
        override_cfg: PlaybackOverride,
        now: Instant,
    ) -> Option<IpcRequest> {
        let should_send = match &self.pending_override {
            Some(existing) if existing.wallpaper_id == wallpaper_id => existing
                .last_live_sent
                .is_none_or(|t| now.duration_since(t) >= LIVE_SLIDER_MIN_INTERVAL),
            _ => true,
        };

        let last_live_sent = if should_send {
            Some(now)
        } else {
            self.pending_override
                .as_ref()
                .and_then(|p| p.last_live_sent)
        };

        self.pending_override = Some(PendingOverride {
            wallpaper_id: wallpaper_id.to_string(),
            override_cfg: override_cfg.clone(),
            last_live_sent,
            last_changed: now,
            needs_persist: true,
        });

        if should_send {
            Some(IpcRequest::UpdatePlaybackOverride {
                wallpaper_id: wallpaper_id.to_string(),
                override_cfg,
                persist: false,
            })
        } else {
            None
        }
    }

    /// Immediately flushes a final `persist: true` playback-override commit (e.g., on pointer release).
    pub fn commit_override_now(&mut self) -> Option<(String, PlaybackOverride, IpcRequest)> {
        let pending = self.pending_override.take()?;
        if !pending.needs_persist {
            return None;
        }
        let req = IpcRequest::UpdatePlaybackOverride {
            wallpaper_id: pending.wallpaper_id.clone(),
            override_cfg: pending.override_cfg.clone(),
            persist: true,
        };
        Some((pending.wallpaper_id, pending.override_cfg, req))
    }

    /// Records a live dynamic wallpaper property edit (`<= 30 Hz`, `persist: false`).
    pub fn on_property_changed(
        &mut self,
        wallpaper_id: &str,
        prop_key: &str,
        value: serde_json::Value,
        now: Instant,
    ) -> Option<IpcRequest> {
        let map_key = (wallpaper_id.to_string(), prop_key.to_string());
        let should_send = self
            .pending_props
            .get(&map_key)
            .and_then(|p| p.last_live_sent)
            .is_none_or(|t| now.duration_since(t) >= LIVE_SLIDER_MIN_INTERVAL);

        let last_live_sent = if should_send {
            Some(now)
        } else {
            self.pending_props
                .get(&map_key)
                .and_then(|p| p.last_live_sent)
        };

        self.pending_props.insert(
            map_key,
            PendingProperty {
                wallpaper_id: wallpaper_id.to_string(),
                prop_key: prop_key.to_string(),
                value: value.clone(),
                last_live_sent,
                last_changed: now,
                needs_persist: true,
            },
        );

        if should_send {
            Some(IpcRequest::UpdateWallpaperProperty {
                wallpaper_id: wallpaper_id.to_string(),
                prop_key: prop_key.to_string(),
                value,
                persist: false,
            })
        } else {
            None
        }
    }

    /// Immediately flushes a final `persist: true` property commit (e.g., on pointer release).
    pub fn commit_property_now(
        &mut self,
        wallpaper_id: &str,
        prop_key: &str,
    ) -> Option<(String, String, serde_json::Value, IpcRequest)> {
        let key = (wallpaper_id.to_string(), prop_key.to_string());
        let pending = self.pending_props.remove(&key)?;
        if !pending.needs_persist {
            return None;
        }
        let req = IpcRequest::UpdateWallpaperProperty {
            wallpaper_id: pending.wallpaper_id.clone(),
            prop_key: pending.prop_key.clone(),
            value: pending.value.clone(),
            persist: true,
        };
        Some((pending.wallpaper_id, pending.prop_key, pending.value, req))
    }

    /// Records a live taskbar/widget slider edit (`<= 30 Hz` live IPC, `300 ms` debounced persist).
    pub fn on_taskbar_slider_changed(
        &mut self,
        taskbar: Option<TaskbarSettings>,
        widget: Option<TaskbarWidgetSettings>,
        now: Instant,
    ) -> Option<IpcRequest> {
        let should_send = self
            .pending_taskbar
            .as_ref()
            .and_then(|p| p.last_live_sent)
            .is_none_or(|t| now.duration_since(t) >= LIVE_SLIDER_MIN_INTERVAL);

        let existing = self.pending_taskbar.take();
        let last_live_sent = if should_send {
            Some(now)
        } else {
            existing.as_ref().and_then(|p| p.last_live_sent)
        };
        let merged_taskbar = taskbar.or_else(|| existing.as_ref().and_then(|p| p.taskbar.clone()));
        let merged_widget = widget.or_else(|| existing.as_ref().and_then(|p| p.widget.clone()));

        self.pending_taskbar = Some(PendingTaskbarUpdate {
            taskbar: merged_taskbar.clone(),
            widget: merged_widget.clone(),
            last_live_sent,
            last_changed: now,
            needs_persist: true,
        });

        if should_send {
            Some(IpcRequest::UpdateTaskbar {
                taskbar: merged_taskbar,
                widget: merged_widget,
            })
        } else {
            None
        }
    }

    /// Immediately flushes any pending taskbar/widget slider update (e.g., on pointer release).
    pub fn commit_taskbar_now(
        &mut self,
    ) -> Option<(Option<TaskbarSettings>, Option<TaskbarWidgetSettings>, IpcRequest)> {
        let pending = self.pending_taskbar.take()?;
        if !pending.needs_persist {
            return None;
        }
        let req = IpcRequest::UpdateTaskbar {
            taskbar: pending.taskbar.clone(),
            widget: pending.widget.clone(),
        };
        Some((pending.taskbar, pending.widget, req))
    }

    /// Clears any queued taskbar slider update when an immediate non-slider action supersedes it.
    pub fn clear_pending_taskbar(&mut self) {
        self.pending_taskbar = None;
    }

    /// Records a live desktop widgets slider edit (`<= 30 Hz` live IPC, `300 ms` debounced persist).
    pub fn on_desktop_widgets_slider_changed(
        &mut self,
        config: DesktopWidgetsSettings,
        now: Instant,
    ) -> Option<IpcRequest> {
        let should_send = self
            .pending_desktop_widgets
            .as_ref()
            .and_then(|p| p.last_live_sent)
            .is_none_or(|t| now.duration_since(t) >= LIVE_SLIDER_MIN_INTERVAL);

        let last_live_sent = if should_send {
            Some(now)
        } else {
            self.pending_desktop_widgets
                .as_ref()
                .and_then(|p| p.last_live_sent)
        };

        self.pending_desktop_widgets = Some(PendingDesktopWidgetsUpdate {
            config: config.clone(),
            last_live_sent,
            last_changed: now,
            needs_persist: true,
        });

        if should_send {
            Some(IpcRequest::UpdateDesktopWidgets { config })
        } else {
            None
        }
    }

    /// Immediately flushes any pending desktop widgets slider update (e.g., on pointer release).
    pub fn commit_desktop_widgets_now(&mut self) -> Option<(DesktopWidgetsSettings, IpcRequest)> {
        let pending = self.pending_desktop_widgets.take()?;
        if !pending.needs_persist {
            return None;
        }
        let req = IpcRequest::UpdateDesktopWidgets {
            config: pending.config.clone(),
        };
        Some((pending.config, req))
    }

    /// Clears any queued desktop widgets slider update when an immediate non-slider action supersedes it.
    pub fn clear_pending_desktop_widgets(&mut self) {
        self.pending_desktop_widgets = None;
    }

    /// Flushes a dirty desktop widgets slider update that has been idle for `>= 300 ms`.
    pub fn flush_debounced_desktop_widgets(
        &mut self,
        now: Instant,
    ) -> Option<(DesktopWidgetsSettings, IpcRequest)> {
        if self.pending_desktop_widgets.as_ref().is_some_and(|p| {
            p.needs_persist && now.duration_since(p.last_changed) >= SLIDER_DEBOUNCE_COMMIT
        }) {
            self.commit_desktop_widgets_now()
        } else {
            None
        }
    }

    /// Flushes any dirty overrides/properties/taskbar sliders that have been idle for `>= 300 ms`.
    #[allow(clippy::type_complexity)]
    pub fn flush_debounced(
        &mut self,
        now: Instant,
    ) -> (
        Option<(String, PlaybackOverride, IpcRequest)>,
        Vec<(String, String, serde_json::Value, IpcRequest)>,
        Option<(Option<TaskbarSettings>, Option<TaskbarWidgetSettings>, IpcRequest)>,
    ) {
        let committed_override = if self
            .pending_override
            .as_ref()
            .is_some_and(|p| p.needs_persist && now.duration_since(p.last_changed) >= SLIDER_DEBOUNCE_COMMIT)
        {
            self.commit_override_now()
        } else {
            None
        };

        let due_keys: Vec<(String, String)> = self
            .pending_props
            .iter()
            .filter(|(_, p)| {
                p.needs_persist && now.duration_since(p.last_changed) >= SLIDER_DEBOUNCE_COMMIT
            })
            .map(|(k, _)| k.clone())
            .collect();

        let mut committed_props = Vec::with_capacity(due_keys.len());
        for (wp_id, prop_key) in due_keys {
            if let Some(item) = self.commit_property_now(&wp_id, &prop_key) {
                committed_props.push(item);
            }
        }

        let committed_taskbar = if self
            .pending_taskbar
            .as_ref()
            .is_some_and(|p| p.needs_persist && now.duration_since(p.last_changed) >= SLIDER_DEBOUNCE_COMMIT)
        {
            self.commit_taskbar_now()
        } else {
            None
        };

        (committed_override, committed_props, committed_taskbar)
    }

    /// Returns `true` if any pending debounced commit is waiting to flush.
    pub fn has_pending_commits(&self) -> bool {
        self.pending_override
            .as_ref()
            .is_some_and(|p| p.needs_persist)
            || self.pending_props.values().any(|p| p.needs_persist)
            || self
                .pending_taskbar
                .as_ref()
                .is_some_and(|p| p.needs_persist)
            || self
                .pending_desktop_widgets
                .as_ref()
                .is_some_and(|p| p.needs_persist)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slider_throttler_caps_live_updates_at_30hz_and_debounces_persist() {
        let mut throttler = LiveSliderThrottler::new();
        let t0 = Instant::now();

        let mut ov = PlaybackOverride::default_for("wp-1");
        ov.playback_rate = 1.25;

        // First edit sends immediately with persist = false
        let r0 = throttler.on_override_changed("wp-1", ov.clone(), t0);
        assert!(matches!(
            r0,
            Some(IpcRequest::UpdatePlaybackOverride { persist: false, .. })
        ));

        // 10 ms later -> suppressed (faster than 34 ms / 30 Hz window)
        ov.playback_rate = 1.40;
        let r1 = throttler.on_override_changed("wp-1", ov.clone(), t0 + Duration::from_millis(10));
        assert!(r1.is_none());

        // 35 ms later -> allowed with persist = false
        ov.playback_rate = 1.60;
        let r2 = throttler.on_override_changed("wp-1", ov.clone(), t0 + Duration::from_millis(35));
        assert!(matches!(
            r2,
            Some(IpcRequest::UpdatePlaybackOverride { persist: false, .. })
        ));

        // Before 300 ms debounce -> no persist commit yet
        let (early_ov, _, _) = throttler.flush_debounced(t0 + Duration::from_millis(200));
        assert!(early_ov.is_none());
        assert!(throttler.has_pending_commits());

        // At +340 ms (305 ms after last edit at t0+35ms) -> single final persist = true commit
        let (final_ov, _, _) = throttler.flush_debounced(t0 + Duration::from_millis(340));
        let (_, saved_ov, req) = final_ov.expect("expected debounced persist commit");
        assert!((saved_ov.playback_rate - 1.60).abs() < 1e-4);
        assert!(matches!(
            req,
            IpcRequest::UpdatePlaybackOverride { persist: true, .. }
        ));
        assert!(!throttler.has_pending_commits());
    }

    #[test]
    fn property_throttler_commits_immediately_on_pointer_release() {
        let mut throttler = LiveSliderThrottler::new();
        let t0 = Instant::now();

        let live = throttler.on_property_changed("wp-2", "speed", json!(1.5), t0);
        assert!(matches!(
            live,
            Some(IpcRequest::UpdateWallpaperProperty { persist: false, .. })
        ));

        let suppressed = throttler.on_property_changed(
            "wp-2",
            "speed",
            json!(1.8),
            t0 + Duration::from_millis(5),
        );
        assert!(suppressed.is_none());

        let (_, _, val, req) = throttler
            .commit_property_now("wp-2", "speed")
            .expect("commit on pointer release must fire");
        assert_eq!(val, json!(1.8));
        assert!(matches!(
            req,
            IpcRequest::UpdateWallpaperProperty { persist: true, .. }
        ));
        assert!(!throttler.has_pending_commits());
    }

    #[test]
    fn taskbar_slider_throttler_caps_live_updates_and_debounces_persist() {
        let mut throttler = LiveSliderThrottler::new();
        let t0 = Instant::now();

        let mut tb = TaskbarSettings::default();
        tb.desktop.color_rgba[3] = 120;
        let r0 = throttler.on_taskbar_slider_changed(Some(tb.clone()), None, t0);
        assert!(matches!(r0, Some(IpcRequest::UpdateTaskbar { taskbar: Some(_), widget: None })));

        // Within 34ms window -> throttled, merges widget update too
        let w = TaskbarWidgetSettings {
            opacity: 180,
            ..Default::default()
        };
        let r1 = throttler.on_taskbar_slider_changed(
            None,
            Some(w.clone()),
            t0 + Duration::from_millis(12),
        );
        assert!(r1.is_none());

        // Before 300ms -> still pending
        let (_, _, early_tb) = throttler.flush_debounced(t0 + Duration::from_millis(200));
        assert!(early_tb.is_none());
        assert!(throttler.has_pending_commits());

        // After 300ms -> flushes merged taskbar + widget commit
        let (_, _, final_tb) = throttler.flush_debounced(t0 + Duration::from_millis(330));
        let (saved_tb, saved_w, req) = final_tb.expect("expected debounced taskbar commit");
        assert_eq!(saved_tb.unwrap().desktop.color_rgba[3], 120);
        assert_eq!(saved_w.unwrap().opacity, 180);
        assert!(matches!(
            req,
            IpcRequest::UpdateTaskbar {
                taskbar: Some(_),
                widget: Some(_)
            }
        ));
        assert!(!throttler.has_pending_commits());
    }

    #[test]
    fn resolve_daemon_exe_prefers_sora_aura_daemon_with_legacy_fallback() {
        let base = std::env::temp_dir().join(format!(
            "sora_aura_daemon_resolve_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create temp test dir");
        let fake_ui = base.join("SoraAura.exe");

        // Neither sibling exists -> falls back to PATH SoraAuraDaemon.exe
        assert_eq!(
            resolve_daemon_exe_path(Some(&fake_ui)),
            PathBuf::from("SoraAuraDaemon.exe")
        );

        // Only legacy wallpaper-daemon.exe exists -> picks legacy fallback
        let legacy = base.join("wallpaper-daemon.exe");
        std::fs::write(&legacy, b"").expect("write legacy placeholder");
        assert_eq!(resolve_daemon_exe_path(Some(&fake_ui)), legacy);

        // Both exist -> prefers SoraAuraDaemon.exe
        let primary = base.join("SoraAuraDaemon.exe");
        std::fs::write(&primary, b"").expect("write primary placeholder");
        assert_eq!(resolve_daemon_exe_path(Some(&fake_ui)), primary);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn telemetry_visibly_changed_suppresses_idle_uptime_and_offscreen_jitter() {
        let mut t0 = DaemonTelemetry {
            daemon_pid: 4242,
            uptime_secs: 100,
            private_ram_bytes: 40 * 1024 * 1024,
            vram_bytes: 10 * 1024 * 1024,
            gpu_percent: 0.02,
            ..Default::default()
        };
        t0.system_metrics.cpu_percent = 4.2;

        let mut t1 = t0.clone();
        t1.uptime_secs = 101;
        t1.private_ram_bytes += 4096; // +4 KB stays within "40.0 MB"
        t1.system_metrics.cpu_percent = 11.8; // off-screen on Library tab

        assert!(
            !telemetry_visibly_changed(&t0, &t1, false),
            "off-screen system_metrics & uptime ticks must not wake idle Library view"
        );
        assert!(
            telemetry_visibly_changed(&t0, &t1, true),
            "Taskbar/Widgets views watching system_metrics must wake on CPU change"
        );

        t1.taskbar_status.tap_active = true;
        assert!(
            telemetry_visibly_changed(&t0, &t1, false),
            "taskbar status changes must always wake UI immediately"
        );
    }
}
