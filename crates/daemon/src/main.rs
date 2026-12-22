//! Headless 24/7 Sora Aura Windows Wallpaper Engine daemon (`SoraAuraDaemon.exe`).
//!
//! Architecture:
//! - Single-instance Win32 mutex (`Local\RustWallpaperEngineDaemon`) forwarding `OpenUi` when relaunched.
//! - Panic-safe `WallpaperGuard` restoring the user's native static Windows wallpaper on exit or panic.
//! - Hidden top-level STA Win32 event window receiving `TaskbarCreated`, `WM_DISPLAYCHANGE`,
//!   `WM_DPICHANGED`, `WM_POWERBROADCAST`, `WM_WTSSESSION_CHANGE`, `WM_HOTKEY`, and `WM_QUERYENDSESSION`.
//! - Dedicated Named Pipe IPC server thread (`\\.\pipe\sora-aura-v1`, per-user DACL).
//! - Native Win32 System Tray (`S08`) + PerMonitorV2 manifest + live RAM/VRAM/FPS telemetry.
//! - `--headless` mode using `MockDesktopHost` + `MockBackendFactory` for automated tests & RAM benchmarks.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_widgets;
mod engine;
mod pipe_server;
mod taskbar_widget;
mod telemetry;
mod tray;
mod tray_menu;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, c_void};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rwe_core::config::AppPaths;
use rwe_core::ipc::{IpcRequest, PIPE_NAME};
use rwe_core::model::{
    GpuPreference, HotkeyAction, HotkeyBinding, MonitorIdMode, MonitorInfo, ProcessSummary,
};
use rwe_win_desktop::{
    APP_USER_MODEL_ID, DebounceTracker, DesktopHost, DesktopWindowInfo, MockDesktopHost,
    OcclusionEngine, PhysicalRect, PowerSnapshot, PowerWatcher, RecoveryBackoff,
    SystemMetricsCollector, TaskbarStyler, UserNotificationState, WallpaperGuard, Win32Host,
    enable_win32_dark_mode_menus, enumerate_monitors, evaluate_monitor_window_flags,
    list_running_processes, query_cursor_norm, query_night_light_factor,
    query_windows_accent_rgba, register_global_hotkey, register_taskbar_created_message,
    restore_all_taskbars, set_autostart, set_process_app_user_model_id,
    show_monitor_identify_overlay, unregister_global_hotkey,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, INVALID_HANDLE_VALUE,
    LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostMessageW,
    QS_ALLINPUT, RegisterClassExW, SW_RESTORE, SetForegroundWindow, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_HOTKEY,
    WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPED,
};
use windows_core::{PCWSTR, w};

use crate::desktop_widgets::{DesktopWidgetEvent, DesktopWidgetManager};
use crate::engine::{
    DaemonEngine, HeadlessSystemHooks, MockBackendFactory, MockBackendStats, PauseDecision,
    RealBackendFactory, SystemHooks,
};
use crate::pipe_server::{PipeServerHandle, WakeCallback, send_pipe_request};
use crate::taskbar_widget::TaskbarWidgetOverlay;
use crate::tray::{DaemonTray, format_tray_compact_header_i18n};
use crate::tray_menu::TrayMenuStateSnapshot;

const SINGLE_INSTANCE_MUTEX_NAME: &str = r"Local\SoraAuraDaemon";
const WM_APP_IPC_WAKE: u32 = WM_APP + 1;
const CRASH_WINDOW_SECS: i64 = 600;
const MAX_CRASHES_IN_WINDOW: usize = 3;

static CRASH_LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static SENTINEL_PATH: OnceLock<PathBuf> = OnceLock::new();

fn append_local_crash_log(summary: &str) {
    if let Some(path) = CRASH_LOG_PATH.get() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let ts = rwe_core::utc_now_rfc3339();
            let _ = writeln!(f, "[{ts}] [SoraAuraDaemon v{}] {summary}", rwe_core::APP_VERSION);
        }
    }
}

/// Checks for an uncleaned `daemon.sentinel` from an unexpected crash, restores stock taskbar
/// and static wallpaper immediately, and enforces the 3-crashes-in-10-min safe recovery threshold.
/// Returns `true` if the crash loop limit was reached (`>= 3` crashes in 10 minutes).
fn check_and_arm_crash_sentinel(paths: &AppPaths) -> bool {
    let sentinel = paths.base_dir().join("daemon.sentinel");
    let history_path = paths.base_dir().join("crash_history.json");
    let mut crash_loop_tripped = false;

    if sentinel.is_file() {
        tracing::warn!(
            sentinel = %sentinel.display(),
            "Previous SoraAuraDaemon exited unexpectedly; restoring stock taskbar and recording recovery event"
        );
        restore_all_taskbars();
        append_local_crash_log("Detected dirty exit sentinel on startup; restored stock taskbar.");

        let now_unix = chrono::Utc::now().timestamp();
        let mut timestamps: Vec<i64> = std::fs::read_to_string(&history_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        timestamps.retain(|&ts| now_unix.saturating_sub(ts) <= CRASH_WINDOW_SECS && ts <= now_unix + 60);
        timestamps.push(now_unix);
        crash_loop_tripped = timestamps.len() >= MAX_CRASHES_IN_WINDOW;
        if let Ok(bytes) = serde_json::to_vec(&timestamps) {
            let _ = rwe_core::config::atomic_write_bytes(&history_path, &bytes);
        }
        if crash_loop_tripped {
            tracing::error!(
                crashes = timestamps.len(),
                "SoraAuraDaemon crash loop limit (>=3 crashes in 10 min) reached; entering safe recovery mode"
            );
            append_local_crash_log("Crash loop limit reached (>=3 crashes in 10 min); disabling experimental TAP.");
        }
    }

    let _ = std::fs::create_dir_all(paths.base_dir());
    let _ = std::fs::write(&sentinel, format!("pid={}", std::process::id()));
    crash_loop_tripped
}

fn clear_crash_sentinel(paths: &AppPaths) {
    let _ = std::fs::remove_file(paths.base_dir().join("daemon.sentinel"));
}

// ============================================================================
// Process-Global WallpaperGuard & Panic Restoration Hook
// ============================================================================

static GLOBAL_WALLPAPER_GUARD: OnceLock<Mutex<Option<WallpaperGuard>>> = OnceLock::new();

fn wallpaper_guard_slot() -> &'static Mutex<Option<WallpaperGuard>> {
    GLOBAL_WALLPAPER_GUARD.get_or_init(|| Mutex::new(None))
}

fn install_wallpaper_guard_and_panic_hook() {
    match WallpaperGuard::capture_current() {
        Ok(mut guard) => {
            guard.set_restore_on_drop(true);
            if let Ok(mut slot) = wallpaper_guard_slot().lock() {
                *slot = Some(guard);
            }
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to capture original Windows wallpaper for WallpaperGuard");
        }
    }

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        tracing::error!("SoraAuraDaemon panicked: {panic_info}");
        append_local_crash_log(&format!("PANIC: {panic_info}"));
        restore_all_taskbars();
        restore_static_wallpaper_once();
        prev_hook(panic_info);
    }));
}

fn restore_static_wallpaper_once() {
    if let Ok(mut slot) = wallpaper_guard_slot().lock()
        && let Some(guard) = slot.as_mut()
            && let Err(err) = guard.restore() {
                tracing::warn!(error = %err, "WallpaperGuard::restore failed");
            }
}

// ============================================================================
// Thread-Local STA Event Window State
// ============================================================================

static TASKBAR_CREATED_MSG: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED_ID: OnceLock<u32> = OnceLock::new();
static DISPLAY_CHANGE_FLAG: AtomicBool = AtomicBool::new(false);
static POWER_DIRTY_FLAG: AtomicBool = AtomicBool::new(false);
static ENDSESSION_FLAG: AtomicBool = AtomicBool::new(false);

thread_local! {
    static STA_POWER_WATCHER: RefCell<Option<PowerWatcher>> = const { RefCell::new(None) };
    static FIRED_HOTKEYS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn daemon_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_msg = *TASKBAR_CREATED_ID.get_or_init(register_taskbar_created_message);
    if taskbar_msg != 0 && msg == taskbar_msg {
        TASKBAR_CREATED_MSG.store(true, Ordering::Release);
        return LRESULT(0);
    }

    match msg {
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            DISPLAY_CHANGE_FLAG.store(true, Ordering::Release);
            LRESULT(0)
        }
        WM_POWERBROADCAST | WM_WTSSESSION_CHANGE => {
            STA_POWER_WATCHER.with(|cell| {
                if let Ok(mut borrow) = cell.try_borrow_mut()
                    && let Some(watcher) = borrow.as_mut()
                    && watcher.handle_window_message(msg, wparam.0, lparam.0)
                {
                    POWER_DIRTY_FLAG.store(true, Ordering::Release);
                }
            });
            LRESULT(1)
        }
        WM_HOTKEY => {
            FIRED_HOTKEYS.with(|cell| {
                if let Ok(mut list) = cell.try_borrow_mut() {
                    list.push(wparam.0 as i32);
                }
            });
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            ENDSESSION_FLAG.store(true, Ordering::Release);
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                ENDSESSION_FLAG.store(true, Ordering::Release);
                restore_all_taskbars();
                restore_static_wallpaper_once();
                if let Some(sentinel) = SENTINEL_PATH.get() {
                    let _ = std::fs::remove_file(sentinel);
                }
            }
            LRESULT(0)
        }
        WM_APP_IPC_WAKE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct HiddenEventWindow {
    hwnd: HWND,
}

impl HiddenEventWindow {
    fn create() -> Result<Self, String> {
        let _ = TASKBAR_CREATED_ID.get_or_init(register_taskbar_created_message);
        let hinstance = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map(|m| HINSTANCE(m.0))
                .unwrap_or_default()
        };

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(daemon_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("SoraAuraDaemonEventWindow"),
            ..Default::default()
        };

        // SAFETY: Valid `WNDCLASSEXW` pointing to static class name & `daemon_wnd_proc`.
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let code = unsafe { GetLastError().0 };
            // 1410 = ERROR_CLASS_ALREADY_EXISTS
            if code != 1410 {
                return Err(format!("RegisterClassExW failed (code {code})"));
            }
        }

        // Hidden top-level window (NOT HWND_MESSAGE) so broadcast shell/display/power messages arrive.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("SoraAuraDaemonEventWindow"),
                w!("SoraAuraDaemon"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(SoraAuraDaemonEventWindow) failed: {e}"))?;

        Ok(Self { hwnd })
    }

    fn raw(&self) -> isize {
        self.hwnd.0 as isize
    }
}

impl Drop for HiddenEventWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            // SAFETY: Window owned exclusively by `HiddenEventWindow` on the STA thread.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

// ============================================================================
// Live Win32 SystemHooks Implementation
// ============================================================================

#[derive(Debug, Clone)]
struct RegisteredHotkey {
    action: HotkeyAction,
    target_id: Option<String>,
}

struct Win32SystemHooks {
    event_hwnd: isize,
    hotkey_registry: Arc<Mutex<HashMap<i32, RegisteredHotkey>>>,
    next_hotkey_id: i32,
    cached_accent: [f32; 4],
    cached_night_light: f32,
    last_theme_poll: Instant,
}

impl Win32SystemHooks {
    fn new(
        event_hwnd: isize,
        hotkey_registry: Arc<Mutex<HashMap<i32, RegisteredHotkey>>>,
    ) -> Self {
        Self {
            event_hwnd,
            hotkey_registry,
            next_hotkey_id: 1,
            cached_accent: query_windows_accent_rgba(),
            cached_night_light: query_night_light_factor(),
            last_theme_poll: Instant::now(),
        }
    }
}

impl SystemHooks for Win32SystemHooks {
    fn enumerate_monitors(&mut self, id_mode: MonitorIdMode) -> Vec<MonitorInfo> {
        match enumerate_monitors(id_mode) {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!(error = %err, "enumerate_monitors failed");
                Vec::new()
            }
        }
    }

    fn list_running_processes(&mut self) -> Vec<ProcessSummary> {
        list_running_processes()
    }

    fn spawn_ui(&mut self) -> Result<(), String> {
        // Focus existing UI window if already open (matches `SoraAura.exe` viewport title).
        if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR::null(), w!("Sora Aura")) }
            && !hwnd.0.is_null()
        {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(());
        }

        let current_exe = std::env::current_exe()
            .map_err(|e| format!("failed to locate current daemon executable: {e}"))?;
        let dir = current_exe
            .parent()
            .ok_or_else(|| "daemon executable has no parent directory".to_string())?;
        let ui_exe = resolve_ui_executable(dir).ok_or_else(|| {
            format!(
                "sibling UI executable not found at `{}` or `{}`",
                dir.join("SoraAura.exe").display(),
                dir.join("wallpaper-ui.exe").display()
            )
        })?;

        Command::new(&ui_exe)
            .spawn()
            .map_err(|e| format!("failed to launch `{}`: {e}", ui_exe.display()))?;
        tracing::info!(ui_exe = %ui_exe.display(), "launched ephemeral Sora Aura UI");
        Ok(())
    }

    fn apply_autostart(&mut self, enabled: bool) -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to resolve daemon exe path: {e}"))?;
        set_autostart(enabled, &exe).map_err(|e| e.to_string())
    }

    fn sync_hotkeys(&mut self, bindings: &[HotkeyBinding]) -> Vec<String> {
        let mut conflicts = Vec::new();
        if let Ok(mut reg) = self.hotkey_registry.lock() {
            for &old_id in reg.keys() {
                let _ = unregister_global_hotkey(self.event_hwnd, old_id);
            }
            reg.clear();

            for binding in bindings {
                if !binding.enabled || binding.virtual_key == 0 {
                    continue;
                }
                let id = self.next_hotkey_id;
                self.next_hotkey_id = self.next_hotkey_id.wrapping_add(1).max(1);
                match register_global_hotkey(
                    self.event_hwnd,
                    id,
                    binding.modifiers_mask,
                    binding.virtual_key,
                ) {
                    Ok(()) => {
                        reg.insert(
                            id,
                            RegisteredHotkey {
                                action: binding.action,
                                target_id: binding.target_id.clone(),
                            },
                        );
                    }
                    Err(err) => {
                        conflicts.push(format!(
                            "{} (mod=0x{:X}, vk=0x{:X}): {err}",
                            binding.action.as_str(),
                            binding.modifiers_mask,
                            binding.virtual_key
                        ));
                    }
                }
            }
        }
        conflicts
    }

    fn identify_monitors(&mut self, monitors: &[MonitorInfo]) {
        if let Err(err) = show_monitor_identify_overlay(monitors, Duration::from_secs(2)) {
            tracing::warn!(error = %err, "show_monitor_identify_overlay failed");
        }
    }

    fn accent_and_night_light(&mut self) -> ([f32; 4], f32) {
        if self.last_theme_poll.elapsed() >= Duration::from_secs(2) {
            self.cached_accent = query_windows_accent_rgba();
            self.cached_night_light = query_night_light_factor();
            self.last_theme_poll = Instant::now();
        }
        (self.cached_accent, self.cached_night_light)
    }

    fn cursor_norm_for_monitor(&mut self, monitor: &MonitorInfo) -> [f32; 2] {
        query_cursor_norm(PhysicalRect::from(monitor))
    }
}

// ============================================================================
// Daemon CLI Args & Single-Instance Guard
// ============================================================================

#[derive(Debug, Default, PartialEq, Eq)]
struct DaemonCliArgs {
    headless: bool,
    safe_mode: bool,
    pipe_name: Option<String>,
    data_dir: Option<PathBuf>,
}

fn parse_daemon_args_from(args: &[String]) -> DaemonCliArgs {
    let mut parsed = DaemonCliArgs::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--headless" => {
                parsed.headless = true;
                i += 1;
            }
            "--safe" => {
                parsed.safe_mode = true;
                i += 1;
            }
            "--pipe" => {
                if let Some(val) = args.get(i + 1) {
                    parsed.pipe_name = Some(val.clone());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            "--data-dir" => {
                if let Some(val) = args.get(i + 1) {
                    parsed.data_dir = Some(PathBuf::from(val));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    parsed
}

fn parse_daemon_args() -> DaemonCliArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    parse_daemon_args_from(&args)
}

/// Returns `true` if the user is holding `Shift` while launching `SoraAuraDaemon.exe`
/// (Safe Start recovery hatch that restores stock taskbar and skips experimental TAP).
fn is_shift_held_at_startup() -> bool {
    windows_core::link!("user32.dll" "system" fn GetAsyncKeyState(vkey: i32) -> i16);
    const VK_SHIFT: i32 = 0x10;
    let state = unsafe { GetAsyncKeyState(VK_SHIFT) } as u16;
    (state & 0x8000) != 0
}

/// Releases cold startup pages back to the OS standby list so idle Working Set stays `<= 20 MB`.
fn trim_process_working_set() {
    windows_core::link!("kernel32.dll" "system" fn K32EmptyWorkingSet(hprocess: HANDLE) -> windows_core::BOOL);
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    /// Acquires the per-session named Win32 mutex. Returns `Ok(None)` if another daemon is already running.
    fn try_acquire(name: &str) -> Result<Option<Self>, String> {
        let wide: Vec<u16> = OsStr::new(name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: `wide` is a valid null-terminated UTF-16 string.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("CreateMutexW(`{name}`) failed: {e}"))?;

        if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
            return Err("CreateMutexW returned invalid handle".into());
        }

        // SAFETY: Reading thread-local last error immediately after `CreateMutexW`.
        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Ok(None);
        }

        Ok(Some(Self { handle }))
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() && self.handle != INVALID_HANDLE_VALUE {
            // SAFETY: Handle exclusively owned by `SingleInstanceGuard`.
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct FileLogWriter {
    file: Arc<Mutex<std::fs::File>>,
}

impl std::io::Write for FileLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .file
            .lock()
            .map_err(|_| std::io::Error::other("daemon log file mutex poisoned"))?;
        let written = guard.write(buf)?;
        let _ = guard.flush();
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut guard = self
            .file
            .lock()
            .map_err(|_| std::io::Error::other("daemon log file mutex poisoned"))?;
        guard.flush()
    }
}

#[derive(Clone)]
struct FileLogMakeWriter {
    file: Arc<Mutex<std::fs::File>>,
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for FileLogMakeWriter {
    type Writer = FileLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        FileLogWriter {
            file: Arc::clone(&self.file),
        }
    }
}

fn open_daemon_log_file(paths: &AppPaths) -> std::io::Result<std::fs::File> {
    let _ = paths.ensure_dirs();
    let log_path = paths.logs_dir().join("daemon.log");
    let truncate = std::fs::metadata(&log_path)
        .map(|m| m.len() > MAX_LOG_FILE_BYTES)
        .unwrap_or(false);
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true);
    if truncate {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    opts.open(log_path)
}

fn init_logging(paths: &AppPaths) {
    let _ = paths.ensure_dirs();
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

    match open_daemon_log_file(paths) {
        Ok(file) => {
            let make_writer = FileLogMakeWriter {
                file: Arc::new(Mutex::new(file)),
            };
            let _ = tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_target(false)
                .with_ansi(false)
                .with_writer(make_writer)
                .try_init();
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(env_filter)
                .with_target(false)
                .with_ansi(false)
                .try_init();
        }
    }
}

// ============================================================================
// Runtime Modes: Live Win32 Desktop & Headless Benchmark/Test Mode
// ============================================================================

fn attach_win32_host_with_backoff() -> Result<Win32Host, String> {
    let mut backoff = RecoveryBackoff::default();
    loop {
        match Win32Host::attach() {
            Ok(host) => return Ok(host),
            Err(err) => {
                if let Some(delay) = backoff.next_delay() {
                    tracing::warn!(
                        error = %err,
                        retry_ms = delay.as_millis() as u64,
                        "Win32Host::attach waiting for Windows Explorer shell"
                    );
                    std::thread::sleep(delay);
                } else {
                    return Err(format!("Win32Host::attach failed after retries: {err}"));
                }
            }
        }
    }
}

fn run_live_desktop(paths: AppPaths, pipe_name: &str, safe_mode: bool) -> Result<(), String> {
    install_wallpaper_guard_and_panic_hook();

    let event_window = HiddenEventWindow::create()?;
    let event_hwnd_raw = event_window.raw();

    // Initialize PowerWatcher on the STA thread and subscribe to WTS + Display Power broadcasts.
    let mut watcher = PowerWatcher::new();
    watcher.register_window(event_hwnd_raw);
    STA_POWER_WATCHER.with(|cell| {
        *cell.borrow_mut() = Some(watcher);
    });

    let host = attach_win32_host_with_backoff()?;
    let hotkey_registry: Arc<Mutex<HashMap<i32, RegisteredHotkey>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let hooks = Win32SystemHooks::new(event_hwnd_raw, Arc::clone(&hotkey_registry));

    let sentinel_paths = paths.clone();
    let mut engine = DaemonEngine::new(
        paths,
        host,
        Box::new(RealBackendFactory::new(GpuPreference::AutoLowPower)),
        Box::new(hooks),
    )?;

    // Register persisted hotkeys from SQLite immediately on startup.
    if let Ok(saved_hotkeys) = engine.db().list_hotkeys()
        && !saved_hotkeys.is_empty() {
            let settings_snapshot = engine.config().settings.clone();
            let _ = engine.handle_request(IpcRequest::UpdateSettings {
                settings: settings_snapshot,
                hotkeys: Some(saved_hotkeys),
            });
        }

    // Start Named Pipe IPC server with immediate Win32 message-loop wakeup callback.
    let wake_cb: WakeCallback = Arc::new(move || {
        // SAFETY: `PostMessageW` is thread-safe for waking the STA window message queue.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(event_hwnd_raw as *mut c_void)),
                WM_APP_IPC_WAKE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    });
    let (mut pipe_server, cmd_rx) = PipeServerHandle::start(pipe_name, Some(wake_cb))?;

    // Initialize native Win32 System Tray (S08) with Win11 Fluent Acrylic popup menu.
    enable_win32_dark_mode_menus();
    let initial_lang = engine.config().settings.ui_language;
    let initial_tel = engine.build_telemetry(Instant::now());
    let initial_snapshot = TrayMenuStateSnapshot {
        status_header: format_tray_compact_header_i18n(&initial_tel, initial_lang),
        lang: initial_lang,
        global_paused: initial_tel.global_paused,
        global_muted: initial_tel.global_muted,
        has_active_playlist: engine.has_active_playlist(),
        widgets_locked: engine.desktop_widgets_settings().layout_locked,
        taskbar_enabled: engine.taskbar_settings().enabled,
        taskbar_style: engine.taskbar_settings().desktop.style,
        fps_cap: engine.config().performance.fps_cap,
    };
    let mut tray = match DaemonTray::new(initial_snapshot) {
        Ok(t) => Some(t),
        Err(err) => {
            tracing::warn!(error = %err, "failed to initialize S08 system tray icon; continuing headless");
            None
        }
    };

    // Event-driven full-Z-order occlusion engine (`SetWinEventHook`), Taskbar Styler,
    // 1 Hz System Metrics Collector, and Pure-Rust Taskbar Telemetry Widget.
    const ZORDER_HEAL_THROTTLE: Duration = Duration::from_millis(250);
    const LOCATION_EVAL_THROTTLE: Duration = Duration::from_millis(150);
    let occlusion = OcclusionEngine::with_win_event_hooks();
    let mut taskbar_styler = TaskbarStyler::new();
    let mut sysmetrics = SystemMetricsCollector::new();
    let mut taskbar_widget = TaskbarWidgetOverlay::new();
    let mut desktop_widgets =
        DesktopWidgetManager::with_widgets_dir(engine.cache_dir(), engine.widgets_dir());
    engine.set_taskbar_status(taskbar_styler.last_status().clone());
    engine.set_system_metrics(sysmetrics.last_snapshot());
    engine.set_desktop_widgets_status(
        desktop_widgets.runtime_status(engine.desktop_widgets_settings()),
    );

    let mut last_windows: Vec<DesktopWindowInfo> = Vec::new();
    let mut last_quns = UserNotificationState::AcceptsNotifications;
    let mut display_debounce = DebounceTracker::for_display_change();
    let started_at = Instant::now();
    let mut boot_reconcile_1s_done = false;
    let mut boot_reconcile_3s_done = false;
    let mut last_occlusion_eval = Instant::now() - Duration::from_secs(2);
    let mut last_zorder_heal = Instant::now() - ZORDER_HEAL_THROTTLE;
    let mut last_tray_refresh = Instant::now() - Duration::from_secs(2);
    let mut last_metrics_tick = Instant::now() - Duration::from_secs(2);
    let mut last_desktop_widget_tick = Instant::now();
    let mut last_audio_widget_tick = Instant::now();
    let mut last_ws_trim = Instant::now();
    let mut last_has_active_shader = false;
    let mut was_widget_dragging = false;

    tracing::info!(
        pipe = %pipe_name,
        strategy = engine.host().attach_strategy().as_str(),
        taskbar_arch = taskbar_styler.architecture().as_str(),
        "SoraAuraDaemon live desktop loop running"
    );

    while !engine.is_shutdown_requested() && !ENDSESSION_FLAG.load(Ordering::Acquire) {
        // 1. Drain all queued Win32 messages (tray, power, display, hotkeys, widget, IPC wakeups).
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() } {
            unsafe {
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }
        }

        let now = Instant::now();
        let mut taskbar_force_reapply = false;

        // 2. Self-heal after `explorer.exe` crash/restart (`TaskbarCreated`) + TAP kill-switch.
        if TASKBAR_CREATED_MSG.swap(false, Ordering::AcqRel) {
            tracing::info!("Received TaskbarCreated; rebuilding tray icon, desktop attachment, and taskbar");
            if engine.on_explorer_restarted_check_tap_kill_switch() {
                restore_all_taskbars();
            }
            if let Some(t) = tray.as_mut()
                && let Err(err) = t.rebuild_after_taskbar_created()
            {
                tracing::warn!(error = %err, "failed to rebuild tray icon after TaskbarCreated");
            }
            std::thread::sleep(Duration::from_millis(200));
            let _ = engine.handle_request(IpcRequest::ReloadDesktopAttachment);
            taskbar_styler.reset_after_explorer_restart();
            desktop_widgets.reassert_zorder();
            taskbar_force_reapply = true;
        }

        // 3. Debounced `WM_DISPLAYCHANGE` / `WM_DPICHANGED` + t+1s / t+3s slow-boot TV reconciler.
        if DISPLAY_CHANGE_FLAG.swap(false, Ordering::AcqRel) {
            display_debounce.trigger_at(now);
        }
        let elapsed_boot = now.saturating_duration_since(started_at);
        let boot_sync_due = (!boot_reconcile_1s_done && elapsed_boot >= Duration::from_secs(1))
            || (!boot_reconcile_3s_done && elapsed_boot >= Duration::from_secs(3));
        if boot_sync_due {
            if elapsed_boot >= Duration::from_secs(1) {
                boot_reconcile_1s_done = true;
            }
            if elapsed_boot >= Duration::from_secs(3) {
                boot_reconcile_3s_done = true;
                trim_process_working_set();
                last_ws_trim = now;
            }
            engine.refresh_monitors();
            let _ = engine.host_mut().verify_and_heal_zorder();
            taskbar_force_reapply = true;
        }
        if display_debounce.poll_ready_at(now) {
            tracing::info!("Display topology/DPI change settled (250ms debounce); refreshing monitors");
            engine.refresh_monitors();
            let _ = engine.host_mut().verify_and_heal_zorder();
            POWER_DIRTY_FLAG.store(true, Ordering::Release);
            taskbar_force_reapply = true;
        }

        // 4. Drain inbound Named Pipe IPC requests immediately.
        let mut state_mutated = false;
        while let Ok(cmd) = cmd_rx.try_recv() {
            let resp = engine.handle_envelope(cmd.envelope);
            let _ = cmd.reply_tx.send(resp);
            state_mutated = true;
        }

        // 5. Process System Tray (S08) menu & double-click actions.
        if let Some(t) = tray.as_ref() {
            for action in t.poll_actions() {
                engine.handle_tray_action(action);
                state_mutated = true;
            }
        }

        // 5b. Process interactive Taskbar Utility Widget click actions.
        for action in taskbar_widget.poll_actions() {
            engine.handle_widget_action(action);
            state_mutated = true;
        }

        // 6. Process global Windows hotkeys (`WM_HOTKEY`).
        let fired_ids: Vec<i32> = FIRED_HOTKEYS.with(|cell| cell.borrow_mut().drain(..).collect());
        if !fired_ids.is_empty() {
            let actions: Vec<RegisteredHotkey> = hotkey_registry
                .lock()
                .map(|reg| {
                    fired_ids
                        .iter()
                        .filter_map(|id| reg.get(id).cloned())
                        .collect()
                })
                .unwrap_or_default();
            for hk in actions {
                engine.handle_hotkey_action(hk.action, hk.target_id.as_deref());
                state_mutated = true;
            }
        }

        // 7. Event-driven occlusion, Z-order `Win+D` self-healing & power rule evaluation.
        let widget_dragging = desktop_widgets.is_any_dragging();
        let drag_just_ended = was_widget_dragging && !widget_dragging;
        was_widget_dragging = widget_dragging;

        let power_dirty = POWER_DIRTY_FLAG.swap(false, Ordering::AcqRel);
        let allow_location_eval =
            now.saturating_duration_since(last_occlusion_eval) >= LOCATION_EVAL_THROTTLE;
        let (urgent_win_event, loc_win_event) = occlusion.take_dirty_split(allow_location_eval);
        let win_event_dirty = urgent_win_event || loc_win_event;
        let taskbar_settings_dirty = engine.take_taskbar_dirty();
        let mut desktop_widgets_dirty = engine.take_desktop_widgets_dirty();
        let taskbar_or_widget_active =
            engine.taskbar_settings().enabled || engine.taskbar_widget_settings().enabled;
        let any_desktop_widget_enabled = engine
            .desktop_widgets_settings()
            .instances
            .iter()
            .any(|i| i.enabled);
        let metrics_tick_due = now.saturating_duration_since(last_metrics_tick) >= Duration::from_secs(1);

        let fallback_reconcile_due = ((engine.has_any_assigned_monitor() && !engine.is_global_paused())
            || taskbar_or_widget_active
            || any_desktop_widget_enabled)
            && now.saturating_duration_since(last_occlusion_eval) >= Duration::from_secs(1);

        let power_snapshot = STA_POWER_WATCHER.with(|cell| {
            cell.borrow()
                .as_ref()
                .map(PowerWatcher::snapshot)
                .unwrap_or_else(PowerSnapshot::default)
        });
        let monitors = engine.connected_monitors();

        // 5c. Drain interactive Desktop Widget clicks, drags, and IPC-queued widget actions.
        let mut dw_interaction_dirty = desktop_widgets.take_interaction_dirty();
        let dw_events = desktop_widgets.poll_events(engine.desktop_widgets_settings(), &monitors);
        for ev in dw_events {
            dw_interaction_dirty = true;
            match ev {
                DesktopWidgetEvent::DragCommitted {
                    kind,
                    monitor_key,
                    x_px,
                    y_px,
                } => {
                    engine.commit_desktop_widget_position(kind, monitor_key, x_px, y_px);
                }
                DesktopWidgetEvent::Media(action) => {
                    desktop_widgets.handle_media_action(action);
                }
                DesktopWidgetEvent::Timer(action) => {
                    let timer_cfg = engine.desktop_widgets_settings().timer.clone();
                    desktop_widgets.handle_timer_action(action, &timer_cfg);
                }
                DesktopWidgetEvent::TimerAddMinutes(mins) => {
                    desktop_widgets.handle_timer_add_minutes(mins);
                }
                DesktopWidgetEvent::CalendarPrevMonth => desktop_widgets.step_calendar_month(-1),
                DesktopWidgetEvent::CalendarNextMonth => desktop_widgets.step_calendar_month(1),
                DesktopWidgetEvent::CalendarResetMonth => desktop_widgets.step_calendar_month(0),
                DesktopWidgetEvent::WeatherRefresh => {
                    let w_cfg = engine.desktop_widgets_settings().weather.clone();
                    desktop_widgets.refresh_weather_now(&w_cfg);
                }
            }
        }
        for action in engine.take_pending_timer_actions() {
            let timer_cfg = engine.desktop_widgets_settings().timer.clone();
            desktop_widgets.handle_timer_action(action, &timer_cfg);
            dw_interaction_dirty = true;
        }
        for action in engine.take_pending_media_actions() {
            desktop_widgets.handle_media_action(action);
        }
        if engine.take_pending_weather_refresh() {
            let w_cfg = engine.desktop_widgets_settings().weather.clone();
            desktop_widgets.refresh_weather_now(&w_cfg);
            dw_interaction_dirty = true;
        }

        if !widget_dragging
            && (power_dirty
                || win_event_dirty
                || fallback_reconcile_due
                || state_mutated
                || taskbar_settings_dirty
                || drag_just_ended)
        {
            if (win_event_dirty || drag_just_ended)
                && now.saturating_duration_since(last_zorder_heal) >= ZORDER_HEAL_THROTTLE
            {
                // Heal Z-order silently if `Win+D` or shell theme refresh buried render HWNDs
                // (throttled to at most once per 250 ms on WinEvent bursts as defense-in-depth).
                let _ = engine.host_mut().verify_and_heal_zorder();
                desktop_widgets.reassert_zorder();
                last_zorder_heal = now;
            }
            let (windows, quns, raw_decisions) = occlusion.sample_windows_and_evaluate(
                &monitors,
                &power_snapshot,
                engine.performance_rules(),
                engine.enabled_app_rules(),
                engine.is_global_paused(),
            );
            last_windows = windows;
            last_quns = quns;
            let mapped: HashMap<String, PauseDecision> = raw_decisions
                .iter()
                .map(|(k, v)| (k.clone(), PauseDecision::from(v)))
                .collect();
            engine.apply_pause_decisions(&mapped, now);
            last_occlusion_eval = now;
        }

        // 7b. 1 Hz System Metrics + Event-Driven Taskbar Styler & Telemetry Widget refresh.
        if metrics_tick_due {
            let snap = sysmetrics.sample();
            engine.set_system_metrics(snap);
            last_metrics_tick = now;
        }

        let widget_hover_dirty = taskbar_widget.take_hover_dirty();
        let taskbar_refresh_due = !widget_dragging
            && (taskbar_settings_dirty
                || taskbar_force_reapply
                || (taskbar_or_widget_active
                    && (metrics_tick_due
                        || win_event_dirty
                        || power_dirty
                        || state_mutated
                        || widget_hover_dirty
                        || drag_just_ended)));

        if taskbar_refresh_due {
            let mut tb_settings = engine.taskbar_settings().clone();
            if safe_mode {
                tb_settings.experimental_tap_enabled = false;
            }
            let widget_settings = engine.taskbar_widget_settings().clone();
            let mut runtime_status = taskbar_styler.apply(
                &tb_settings,
                &monitors,
                &last_windows,
                &power_snapshot,
                last_quns,
                taskbar_force_reapply,
            );

            if widget_settings.enabled || taskbar_widget.is_visible() {
                let primary_mon = monitors
                    .iter()
                    .find(|m| m.is_primary)
                    .or_else(|| monitors.first());
                let primary_rect = primary_mon.map(PhysicalRect::from);
                let primary_fullscreen = primary_mon
                    .map(|m| evaluate_monitor_window_flags(m, &last_windows, last_quns).0)
                    .unwrap_or(false);

                let metrics_snap = sysmetrics.last_snapshot();
                let tel_snap = engine.build_telemetry(now);
                taskbar_widget.update(
                    &widget_settings,
                    &metrics_snap,
                    &tel_snap,
                    primary_rect,
                    primary_fullscreen,
                    last_quns,
                    &power_snapshot,
                );
                if win_event_dirty || taskbar_force_reapply {
                    taskbar_widget.reassert_topmost();
                }

                runtime_status.widget_visible = taskbar_widget.is_visible();
                runtime_status.widget_hidden_reason = taskbar_widget.hidden_reason();
            } else {
                runtime_status.widget_visible = false;
                runtime_status.widget_hidden_reason = Some("disabled".to_string());
            }
            engine.set_taskbar_status(runtime_status);
        }

        // 7c. Sora Aura 7 Desktop Widgets (1 Hz + fast audio tick only when active & unoccluded).
        if engine.take_widget_packages_dirty() {
            desktop_widgets.reload_packages();
            desktop_widgets_dirty = true;
        }
        if desktop_widgets.poll_hot_reload() {
            desktop_widgets_dirty = true;
        }
        let has_active_shader = engine.has_any_active_shader();
        if has_active_shader != last_has_active_shader {
            last_has_active_shader = has_active_shader;
            desktop_widgets_dirty = true;
        }
        if desktop_widgets_dirty || taskbar_force_reapply {
            let dw_cfg = engine.desktop_widgets_settings().clone();
            desktop_widgets.apply_settings(&dw_cfg, &monitors, has_active_shader);
            if taskbar_force_reapply && !widget_dragging {
                desktop_widgets.reassert_zorder();
            }
        }
        let dw_1hz_due = !widget_dragging
            && (metrics_tick_due
                || desktop_widgets_dirty
                || dw_interaction_dirty
                || taskbar_force_reapply
                || drag_just_ended
                || (any_desktop_widget_enabled && win_event_dirty));
        if dw_1hz_due {
            let dt_secs = now
                .saturating_duration_since(last_desktop_widget_tick)
                .as_secs_f64();
            last_desktop_widget_tick = now;
            let dw_cfg = engine.desktop_widgets_settings().clone();
            let metrics_snap = sysmetrics.last_snapshot();
            let tel_snap = engine.build_telemetry(now);
            desktop_widgets.tick_1hz(
                &dw_cfg,
                &monitors,
                &last_windows,
                last_quns,
                &metrics_snap,
                &tel_snap,
                dt_secs,
                metrics_tick_due,
            );
            engine.set_desktop_widgets_status(desktop_widgets.runtime_status(&dw_cfg));
        }

        let fast_audio_active = desktop_widgets.needs_fast_audio_tick(
            engine.desktop_widgets_settings(),
            &monitors,
            &last_windows,
            last_quns,
            has_active_shader,
        );
        let fast_anim_active = !widget_dragging
            && (fast_audio_active
                || desktop_widgets.needs_fast_anim_tick(
                    engine.desktop_widgets_settings(),
                    &monitors,
                    &last_windows,
                    last_quns,
                ));
        if fast_audio_active {
            engine.set_audio_bands(desktop_widgets.audio_bands_16());
        } else {
            engine.set_audio_bands([0.0; 16]);
        }
        if fast_anim_active {
            // ~30 FPS (33 ms) when live AudioVisualizer is running; ~24 FPS (42 ms) for subtle
            // surface effects / VinylSpin / timer alert pulse to keep CPU usage ultra-low.
            let target_interval = if fast_audio_active {
                Duration::from_millis(33)
            } else {
                Duration::from_millis(42)
            };
            if now.saturating_duration_since(last_audio_widget_tick) >= target_interval {
                let dt_anim = now
                    .saturating_duration_since(last_audio_widget_tick)
                    .as_secs_f32();
                last_audio_widget_tick = now;
                let dw_cfg = engine.desktop_widgets_settings().clone();
                desktop_widgets.tick_fast_anim(
                    &dw_cfg,
                    &monitors,
                    &last_windows,
                    last_quns,
                    dt_anim,
                );
            }
        }

        // 8. Frame pacing & playlist scheduler tick (`0 FPS` sleep when idle/paused).
        let sleep_budget = engine.tick_frame(now);
        if (engine.is_global_paused() || !engine.has_any_assigned_monitor())
            && now.saturating_duration_since(last_ws_trim) >= Duration::from_secs(30)
        {
            trim_process_working_set();
            last_ws_trim = now;
        }

        // 9. Refresh S08 Fluent tray state snapshot and hover tooltip (`1 Hz` or on change).
        if let Some(t) = tray.as_mut()
            && (state_mutated || now.saturating_duration_since(last_tray_refresh) >= Duration::from_secs(1))
        {
            let tel = engine.build_telemetry(now);
            let lang = engine.config().settings.ui_language;
            let widgets_locked = engine.desktop_widgets_settings().layout_locked;
            let tb = engine.taskbar_settings();
            let fps_cap = engine.config().performance.fps_cap;
            t.update_state(
                &tel,
                engine.has_active_playlist(),
                lang,
                widgets_locked,
                tb.enabled,
                tb.desktop.style,
                fps_cap,
            );
            last_tray_refresh = now;
        }

        if engine.is_shutdown_requested() || ENDSESSION_FLAG.load(Ordering::Acquire) {
            break;
        }

        // 10. Zero-spin wait: wake instantly on ANY Win32/tray/widget/IPC/power/hotkey message or frame deadline.
        // During an active desktop widget drag, cap sleep at 4 ms (up to 240 Hz) for silky drag responsiveness.
        let wait_ms = if widget_dragging {
            4
        } else {
            let mut wait_dur = sleep_budget;
            if fast_audio_active {
                wait_dur = wait_dur.min(Duration::from_millis(33));
            } else if fast_anim_active {
                wait_dur = wait_dur.min(Duration::from_millis(42));
            }
            if let Some(rem) = display_debounce.remaining() {
                wait_dur = wait_dur.min(rem);
            }
            wait_dur.as_millis().clamp(1, 500) as u32
        };
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, wait_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }

    tracing::info!("SoraAuraDaemon shutting down cleanly");
    pipe_server.shutdown();
    desktop_widgets.shutdown();
    drop(taskbar_widget);
    taskbar_styler.restore_all();
    restore_all_taskbars();
    engine.shutdown_and_cleanup();

    if let Ok(mut reg) = hotkey_registry.lock() {
        for &id in reg.keys() {
            let _ = unregister_global_hotkey(event_hwnd_raw, id);
        }
        reg.clear();
    }
    STA_POWER_WATCHER.with(|cell| {
        if let Some(mut w) = cell.borrow_mut().take() {
            w.unregister();
        }
    });
    drop(tray);
    drop(event_window);
    restore_static_wallpaper_once();
    clear_crash_sentinel(&sentinel_paths);
    Ok(())
}

/// Runs the daemon in headless mode (`MockDesktopHost` + `MockBackendFactory`) for automated
/// verification and RAM baseline benchmarks.
fn run_headless(paths: AppPaths, pipe_name: &str) -> Result<(), String> {
    let stats = Arc::new(MockBackendStats::default());
    let mut engine = DaemonEngine::new(
        paths,
        MockDesktopHost::new(),
        Box::new(MockBackendFactory::new(stats)),
        Box::new(HeadlessSystemHooks::single_1080p()),
    )?;

    let (mut pipe_server, cmd_rx) = PipeServerHandle::start(pipe_name, None)?;
    tracing::info!(pipe = %pipe_name, "SoraAuraDaemon running in --headless mode");

    let started_at = Instant::now();
    let mut startup_ws_trimmed = false;

    while !engine.is_shutdown_requested() {
        if !startup_ws_trimmed && started_at.elapsed() >= Duration::from_millis(500) {
            trim_process_working_set();
            startup_ws_trimmed = true;
        }
        let sleep_budget = engine
            .tick_frame(Instant::now())
            .min(Duration::from_millis(50));
        match cmd_rx.recv_timeout(sleep_budget) {
            Ok(cmd) => {
                let resp = engine.handle_envelope(cmd.envelope);
                let _ = cmd.reply_tx.send(resp);
                while let Ok(more) = cmd_rx.try_recv() {
                    let resp = engine.handle_envelope(more.envelope);
                    let _ = more.reply_tx.send(resp);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    pipe_server.shutdown();
    engine.shutdown_and_cleanup();
    Ok(())
}

fn main() -> ExitCode {
    let args = parse_daemon_args();
    let pipe_name = args.pipe_name.unwrap_or_else(|| PIPE_NAME.to_string());

    let paths = match args.data_dir {
        Some(dir) => AppPaths::from_base_dir(dir),
        None => match AppPaths::default_windows() {
            Ok(p) => p,
            Err(err) => {
                eprintln!("Failed to resolve AppPaths: {err}");
                return ExitCode::FAILURE;
            }
        },
    };

    init_logging(&paths);
    let _ = CRASH_LOG_PATH.set(paths.logs_dir().join("crash.log"));
    let _ = SENTINEL_PATH.set(paths.base_dir().join("daemon.sentinel"));
    set_process_app_user_model_id(APP_USER_MODEL_ID);

    // Check dirty-exit sentinel on live startup (restores stock taskbar if previous run crashed).
    let safe_recovery_tripped = if !args.headless {
        check_and_arm_crash_sentinel(&paths)
    } else {
        false
    };
    if safe_recovery_tripped
        && let Ok(mut cfg) = rwe_core::load_config(&paths.settings_path())
    {
        cfg.settings.taskbar.experimental_tap_enabled = false;
        cfg.settings.taskbar.tap_kill_switch_tripped = true;
        let _ = rwe_core::save_config_atomic(&paths.settings_path(), &cfg);
    }

    // Single-instance check (only enforced for default production pipe, allowing parallel test daemons).
    let _instance_guard = if pipe_name == PIPE_NAME && !args.headless {
        match SingleInstanceGuard::try_acquire(SINGLE_INSTANCE_MUTEX_NAME) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => {
                tracing::info!("existing SoraAuraDaemon detected; forwarding OpenUi via IPC");
                if send_pipe_request(&pipe_name, 1, IpcRequest::OpenUi, 500).is_err() {
                    std::thread::sleep(Duration::from_millis(500));
                    let _ = send_pipe_request(&pipe_name, 1, IpcRequest::OpenUi, 1_000);
                }
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                tracing::error!(error = %err, "single-instance mutex initialization failed");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let safe_mode = args.safe_mode || (!args.headless && is_shift_held_at_startup());
    if safe_mode {
        tracing::warn!(
            "SoraAuraDaemon started in Safe Mode (--safe or Shift held); restoring stock taskbar and disabling experimental TAP for this session"
        );
        restore_all_taskbars();
    }

    let result = if args.headless {
        run_headless(paths, &pipe_name)
    } else {
        run_live_desktop(paths, &pipe_name, safe_mode)
    };

    if let Err(err) = result {
        tracing::error!(error = %err, "daemon terminated with error");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

/// Resolves the sibling Studio UI executable next to `SoraAuraDaemon.exe`, preferring
/// `SoraAura.exe` and falling back to legacy `wallpaper-ui.exe` for dev/test ergonomics.
fn resolve_ui_executable(dir: &std::path::Path) -> Option<PathBuf> {
    for candidate in ["SoraAura.exe", "wallpaper-ui.exe"] {
        let path = dir.join(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{DaemonCliArgs, parse_daemon_args_from, resolve_ui_executable};
    use std::path::PathBuf;

    #[test]
    fn parse_daemon_args_from_supports_safe_headless_pipe_and_data_dir() {
        let raw: Vec<String> = [
            "--safe",
            "--headless",
            "--pipe",
            r"\\.\pipe\test-pipe",
            "--data-dir",
            r"D:\tmp\sora",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            parse_daemon_args_from(&raw),
            DaemonCliArgs {
                headless: true,
                safe_mode: true,
                pipe_name: Some(r"\\.\pipe\test-pipe".to_string()),
                data_dir: Some(PathBuf::from(r"D:\tmp\sora")),
            }
        );
    }

    #[test]
    fn resolve_ui_executable_prefers_sora_aura_with_legacy_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "sora-aura-ui-resolve-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        assert!(resolve_ui_executable(&dir).is_none());

        let legacy = dir.join("wallpaper-ui.exe");
        std::fs::write(&legacy, b"legacy").unwrap();
        assert_eq!(resolve_ui_executable(&dir), Some(legacy.clone()));

        let sora = dir.join("SoraAura.exe");
        std::fs::write(&sora, b"sora").unwrap();
        assert_eq!(resolve_ui_executable(&dir), Some(sora));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
