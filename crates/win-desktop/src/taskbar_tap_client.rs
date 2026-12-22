//! Win11 XAML Diagnostics TAP controller (`WH_CALLWNDPROC` hook loader + kernel Shared Memory).
//!
//! Coordinates with `sora_taskbar_tap.dll` inside `explorer.exe` to hide/restore Win11 22H2–26H2
//! (`Build 26300`) `Rectangle#BackgroundFill` & `Rectangle#BackgroundStroke` per monitor:
//! - Single distribution DLL (`ext\sora_taskbar_tap.dll`), staged to a content-hashed cache copy
//!   (`%LOCALAPPDATA%\SoraAura\cache\tap\sora_taskbar_tap.<hash12>.dll`) so `ext\` is never locked.
//! - Non-blocking `SetWindowsHookExW(WH_CALLWNDPROC, TapHookProc)` + `PostMessageW(WM_NULL)` +
//!   immediate `UnhookWindowsHookEx` once `Local\SoraAura.TaskbarTap.Ready.v1.<pid>` signals.
//! - Kernel-managed per-user SDDL shared memory (`Local\SoraAura.TaskbarClear.v1`): automatically
//!   destroyed by Windows if `SoraAuraDaemon.exe` exits or crashes, causing Explorer's TAP to
//!   restore stock Win11 chrome within 250 ms.
//! - True live confirmation via `Local\SoraAura.TaskbarTap.Cleared.v1.<pid>`.

use std::ffi::{OsStr, c_void};
use std::fs;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};
use windows::Win32::Foundation::{
    CloseHandle, FALSE, FreeLibrary, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, PostMessageW, WM_NULL};
use windows_core::{BOOL, GUID, PCWSTR, PWSTR, s};

/// Unique Sora Aura Taskbar TAP COM CLSID (matches `crates/taskbar-tap/src/xamlom.rs`).
pub const RWE_TASKBAR_TAP_CLSID: GUID = GUID::from_u128(0x9a4f3c21_7b8e_4d1a_9c6f_3e2b1a8d5f40);

/// Legacy TAP Named Pipe constant retained for compatibility tests.
pub const TAP_PIPE_NAME: &str = r"\\.\pipe\sora-aura-tap-v1";

/// Fixed TAP DLL filename deployed in `ext\sora_taskbar_tap.dll`.
pub const TAP_DLL_FILENAME: &str = "sora_taskbar_tap.dll";

/// Shared memory & named event IPC contract (must match `crates/taskbar-tap/src/watcher.rs`).
pub const TAP_TARGETS_SHM_NAME: &str = r"Local\SoraAura.TaskbarClear.v1";
pub const TAP_READY_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Ready.v1.";
pub const TAP_BUILD_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Build.v1.";
pub const TAP_WATCHING_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Watching.v1.";
pub const TAP_CLEARED_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Cleared.v1.";
pub const TAP_RETIRE_EVENT_NAME: &str = r"Local\SoraAura.TaskbarTap.Retire.v1";
pub const TAP_MAX_TARGETS: usize = 16;
pub const TAP_SHM_VERSION_MAGIC: u32 = 0x534F_5241; // "SORA"

const PAGE_READWRITE_VAL: u32 = 0x04;
const FILE_MAP_WRITE_VAL: u32 = 0x0002;
const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000;
const WAIT_OBJECT_0_VAL: u32 = 0;
const WH_CALLWNDPROC_VAL: i32 = 4;
const LOAD_RETRY_COOLDOWN: Duration = Duration::from_secs(15);
const READY_WAIT_TIMEOUT: Duration = Duration::from_secs(15);

/// Per-monitor taskbar target entry written into `Local\SoraAura.TaskbarClear.v1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TapTargetEntry {
    pub hwnd: u64,
    pub fill_opacity_milli: u32,
    pub stroke_opacity_milli: u32,
}

/// Kernel-managed shared memory block listing exact taskbar HWNDs to clear.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TapTargetList {
    pub count: u32,
    pub version_magic: u32,
    pub targets: [TapTargetEntry; TAP_MAX_TARGETS],
}

impl Default for TapTargetList {
    fn default() -> Self {
        Self {
            count: 0,
            version_magic: TAP_SHM_VERSION_MAGIC,
            targets: [TapTargetEntry::default(); TAP_MAX_TARGETS],
        }
    }
}

const _: () = {
    assert!(size_of::<TapTargetEntry>() == 16);
    assert!(size_of::<TapTargetList>() == 8 + 16 * TAP_MAX_TARGETS);
};

windows_core::link!("kernel32.dll" "system" fn CreateFileMappingW(
    hfile: HANDLE,
    lpfilemappingattributes: *const SECURITY_ATTRIBUTES,
    flprotect: u32,
    dwmaximumsizehigh: u32,
    dwmaximumsizelow: u32,
    lpname: *const u16
) -> HANDLE);
windows_core::link!("kernel32.dll" "system" fn MapViewOfFile(
    hfilemappingobject: HANDLE,
    dwdesiredaccess: u32,
    dwfileoffsethigh: u32,
    dwfileoffsetlow: u32,
    dwnumberofbytestomap: usize
) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn UnmapViewOfFile(lpbaseaddress: *const c_void) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn CreateEventW(
    lpeventattributes: *const c_void,
    bmanualreset: BOOL,
    binitialstate: BOOL,
    lpname: *const u16
) -> HANDLE);
windows_core::link!("kernel32.dll" "system" fn OpenEventW(
    dwdesiredaccess: u32,
    binherithandle: BOOL,
    lpname: *const u16
) -> HANDLE);
windows_core::link!("kernel32.dll" "system" fn SetEvent(hevent: HANDLE) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn ResetEvent(hevent: HANDLE) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn WaitForSingleObject(
    hhandle: HANDLE,
    dwmilliseconds: u32
) -> u32);
windows_core::link!("user32.dll" "system" fn SetWindowsHookExW(
    idhook: i32,
    lpfn: *const c_void,
    hmod: *mut c_void,
    dwthreadid: u32
) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn UnhookWindowsHookEx(hhk: *mut c_void) -> BOOL);

/// Returns `true` for Windows 11 builds verified with `sora_taskbar_tap.dll` (22H2–26H2+).
pub const fn is_tested_tap_windows_build(os_build: u32) -> bool {
    os_build >= 22621 && os_build <= 27999
}

/// Legacy handshake helper retained for unit-test compatibility.
pub fn parse_tap_hello_version(line: &str) -> Option<&str> {
    let mut parts = line.split_whitespace();
    let verb = parts.next()?;
    if !verb.eq_ignore_ascii_case("HELLO") {
        return None;
    }
    let ver = parts.next()?;
    (!ver.is_empty() && parts.next().is_none()).then_some(ver)
}

/// Legacy handshake verifier retained for unit-test compatibility.
pub fn verify_tap_hello_version(line: &str, expected_version: &str) -> bool {
    parse_tap_hello_version(line).is_some_and(|v| v == expected_version)
}

/// Legacy status line parser retained for unit-test compatibility.
pub fn parse_tap_status_line(line: &str) -> Option<(usize, bool)> {
    let mut parts = line.split_whitespace();
    let verb = parts.next()?;
    if !verb.eq_ignore_ascii_case("STATUS") {
        return None;
    }
    let mut surfaces: Option<usize> = None;
    let mut cleared: Option<bool> = None;
    for tok in parts {
        if let Some(val) = tok.strip_prefix("surfaces=") {
            surfaces = val.parse::<usize>().ok();
        } else if let Some(val) = tok.strip_prefix("cleared=") {
            cleared = match val {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            };
        }
    }
    Some((surfaces?, cleared?))
}

/// Legacy command formatter retained for unit-test compatibility.
pub fn format_tap_apply_command(fill_opacity: f32, stroke_opacity: f32) -> String {
    let f = fill_opacity.clamp(0.0, 1.0);
    let s = stroke_opacity.clamp(0.0, 1.0);
    format!("APPLY {f:.3} {s:.3}\n")
}

/// Resolves `sora_taskbar_tap.dll` from `<exe_dir>\..\ext\` (standard install layout) first,
/// falling back to `<exe_dir>\sora_taskbar_tap.dll` for portable/dev builds.
pub fn resolve_tap_dll_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if let Some(parent) = dir.parent() {
        let ext_candidate = parent.join("ext").join(TAP_DLL_FILENAME);
        if ext_candidate.is_file() {
            return Some(ext_candidate);
        }
    }
    let sibling = dir.join(TAP_DLL_FILENAME);
    sibling.is_file().then_some(sibling)
}

/// Deterministic 64-bit FNV-1a content hash used for lock-free DLL staging filenames.
fn content_hash_hex12(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")[..12].to_string()
}

/// Copies `src_dll` to `<cache_dir>\sora_taskbar_tap.<hash12>.dll` so `ext\sora_taskbar_tap.dll`
/// is never locked by `explorer.exe` during upgrades or rebuilds.
pub fn stage_tap_dll_copy(src_dll: &Path, cache_dir: &Path) -> Result<PathBuf, String> {
    let bytes = fs::read(src_dll)
        .map_err(|e| format!("failed to read TAP DLL `{}`: {e}", src_dll.display()))?;
    let hash12 = content_hash_hex12(&bytes);
    fs::create_dir_all(cache_dir)
        .map_err(|e| format!("failed to create TAP cache dir `{}`: {e}", cache_dir.display()))?;
    let staged = cache_dir.join(format!("sora_taskbar_tap.{hash12}.dll"));
    if !staged.is_file() {
        fs::write(&staged, &bytes)
            .map_err(|e| format!("failed to stage TAP DLL `{}`: {e}", staged.display()))?;
    }
    // Opportunistically clean up older unlocked copies.
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p != staged
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("sora_taskbar_tap.") && n.ends_with(".dll"))
            {
                let _ = fs::remove_file(&p);
            }
        }
    }
    Ok(staged)
}

fn default_tap_cache_dir() -> PathBuf {
    if let Ok(paths) = rwe_core::config::AppPaths::default_windows() {
        return paths.base_dir().join("cache").join("tap");
    }
    std::env::temp_dir().join("SoraAura").join("tap")
}

// ============================================================================
// Per-User SDDL Shared Memory Mapping (`Local\SoraAura.TaskbarClear.v1`)
// ============================================================================

struct TapSharedMem {
    handle: HANDLE,
    view: *mut TapTargetList,
}

// SAFETY: `TapSharedMem` is protected by `Mutex` and exclusively owned.
unsafe impl Send for TapSharedMem {}

impl TapSharedMem {
    fn open_or_create() -> Result<Self, String> {
        let owned_sd = build_per_user_security_descriptor()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: owned_sd.0.0,
            bInheritHandle: FALSE,
        };
        let wide = to_wide_null(TAP_TARGETS_SHM_NAME);
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &sa,
                PAGE_READWRITE_VAL,
                0,
                size_of::<TapTargetList>() as u32,
                wide.as_ptr(),
            )
        };
        if handle.is_invalid() || handle.0.is_null() {
            let err = windows_core::Error::from_thread();
            return Err(format!("CreateFileMappingW(`{TAP_TARGETS_SHM_NAME}`) failed: {err}"));
        }
        let view = unsafe {
            MapViewOfFile(
                handle,
                FILE_MAP_WRITE_VAL,
                0,
                0,
                size_of::<TapTargetList>(),
            )
        };
        if view.is_null() {
            let err = windows_core::Error::from_thread();
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(format!("MapViewOfFile(`{TAP_TARGETS_SHM_NAME}`) failed: {err}"));
        }
        let typed = view.cast::<TapTargetList>();
        unsafe {
            core::ptr::write_volatile(typed, TapTargetList::default());
        }
        Ok(Self {
            handle,
            view: typed,
        })
    }

    fn write_targets(&mut self, targets: &[TapTargetEntry]) {
        let n = targets.len().min(TAP_MAX_TARGETS);
        unsafe {
            // Write targets and version magic first, then count last so Explorer never reads a torn list.
            for (i, entry) in targets.iter().take(n).enumerate() {
                core::ptr::write_volatile(&mut (*self.view).targets[i], *entry);
            }
            core::ptr::write_volatile(&mut (*self.view).version_magic, TAP_SHM_VERSION_MAGIC);
            core::ptr::write_volatile(&mut (*self.view).count, n as u32);
        }
    }

    fn clear(&mut self) {
        unsafe {
            core::ptr::write_volatile(&mut (*self.view).count, 0);
        }
    }
}

impl Drop for TapSharedMem {
    fn drop(&mut self) {
        self.clear();
        if !self.view.is_null() {
            unsafe {
                let _ = UnmapViewOfFile(self.view.cast());
            }
            self.view = core::ptr::null_mut();
        }
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}

static GLOBAL_TAP_SHM: OnceLock<Mutex<Option<Arc<Mutex<TapSharedMem>>>>> = OnceLock::new();

fn global_tap_slot() -> &'static Mutex<Option<Arc<Mutex<TapSharedMem>>>> {
    GLOBAL_TAP_SHM.get_or_init(|| Mutex::new(None))
}

/// Panic-safe global TAP restore called from [`crate::taskbar::restore_all_taskbars`].
pub fn restore_global_tap() {
    let shm_opt = match global_tap_slot().lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    if let Some(shm) = shm_opt {
        match shm.lock() {
            Ok(mut guard) => guard.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        }
    }
}

// ============================================================================
// Named Event Probes (`Ready` & `Cleared`) + Non-Blocking Hook Loader
// ============================================================================

fn event_is_signaled(name: &str) -> Option<bool> {
    let wide = to_wide_null(name);
    let h = unsafe { OpenEventW(SYNCHRONIZE_ACCESS, BOOL(0), wide.as_ptr()) };
    if h.is_invalid() || h.0.is_null() {
        return None;
    }
    let signaled = unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0_VAL;
    unsafe {
        let _ = CloseHandle(h);
    }
    Some(signaled)
}

fn is_ready_in_explorer(pid: u32) -> bool {
    pid != 0 && event_is_signaled(&format!("{TAP_READY_EVENT_PREFIX}{pid}")).is_some()
}

fn is_build_ready_in_explorer(pid: u32, hash12: &str) -> bool {
    pid != 0
        && !hash12.is_empty()
        && is_ready_in_explorer(pid)
        && event_is_signaled(&format!("{TAP_BUILD_EVENT_PREFIX}{hash12}.{pid}")).is_some()
}

fn is_cleared_in_explorer(pid: u32) -> bool {
    pid != 0 && event_is_signaled(&format!("{TAP_CLEARED_EVENT_PREFIX}{pid}")) == Some(true)
}

fn compute_dll_hash12(dll_path: &Path) -> Option<String> {
    let bytes = fs::read(dll_path).ok()?;
    Some(content_hash_hex12(&bytes))
}

/// Signals `Local\SoraAura.TaskbarTap.Retire.v1` so an older in-process `sora_taskbar_tap.dll`
/// unhooks its XAML watcher, restores surfaces, and drops `Ready.v1.<pid>` without restarting Explorer.
fn retire_stale_tap_in_explorer(pid: u32) {
    if !is_ready_in_explorer(pid) {
        return;
    }
    let wide = to_wide_null(TAP_RETIRE_EVENT_NAME);
    let h = unsafe { CreateEventW(core::ptr::null(), BOOL(1), BOOL(1), wide.as_ptr()) };
    if h.is_invalid() || h.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetEvent(h);
    }
    let started = Instant::now();
    while is_ready_in_explorer(pid) && started.elapsed() < Duration::from_millis(2_500) {
        thread::sleep(Duration::from_millis(50));
    }
    unsafe {
        let _ = ResetEvent(h);
        let _ = CloseHandle(h);
    }
    // Brief grace window after closing Retire event before hooking the replacement DLL.
    thread::sleep(Duration::from_millis(60));
}

fn load_tap_into_explorer_sync(
    shell_tray_raw: isize,
    pid: u32,
    tid: u32,
    dll_path: &Path,
    expected_hash12: &str,
) {
    if is_ready_in_explorer(pid) && !is_build_ready_in_explorer(pid, expected_hash12) {
        info!(
            explorer_pid = pid,
            expected_build = expected_hash12,
            "Retiring older in-process sora_taskbar_tap.dll before hot-loading updated build"
        );
        retire_stale_tap_in_explorer(pid);
    }

    let staged = match stage_tap_dll_copy(dll_path, &default_tap_cache_dir()) {
        Ok(p) => p,
        Err(err) => {
            warn!(explorer_pid = pid, error = %err, "Failed to stage sora_taskbar_tap.dll");
            return;
        }
    };

    let dll_wide = to_wide_null_os(staged.as_os_str());
    let hmod = match unsafe { LoadLibraryW(PCWSTR(dll_wide.as_ptr())) } {
        Ok(m) => m,
        Err(err) => {
            warn!(explorer_pid = pid, dll = %staged.display(), error = %err, "LoadLibraryW failed for TAP DLL");
            return;
        }
    };

    let proc = unsafe { GetProcAddress(hmod, s!("TapHookProc")) };
    let Some(raw_fn) = proc else {
        warn!(explorer_pid = pid, "TapHookProc export not found in sora_taskbar_tap.dll");
        unsafe {
            let _ = FreeLibrary(hmod);
        }
        return;
    };

    let hook = unsafe { SetWindowsHookExW(WH_CALLWNDPROC_VAL, raw_fn as *const c_void, hmod.0, tid) };
    if hook.is_null() {
        let err = windows_core::Error::from_thread();
        warn!(explorer_pid = pid, tid, error = %err, "SetWindowsHookExW(WH_CALLWNDPROC) failed for TAP");
        unsafe {
            let _ = FreeLibrary(hmod);
        }
        return;
    }

    // Wake taskbar's message queue so Windows loads `sora_taskbar_tap.dll` into `explorer.exe`.
    let hwnd = HWND(shell_tray_raw as *mut c_void);
    let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0)) };

    let started = Instant::now();
    let check_ready = || {
        if expected_hash12.is_empty() {
            is_ready_in_explorer(pid)
        } else {
            is_build_ready_in_explorer(pid, expected_hash12)
        }
    };
    while !check_ready() && started.elapsed() < READY_WAIT_TIMEOUT {
        thread::sleep(Duration::from_millis(100));
    }

    unsafe {
        let _ = UnhookWindowsHookEx(hook);
        let _ = FreeLibrary(hmod);
    }

    if check_ready() {
        info!(
            explorer_pid = pid,
            elapsed_ms = started.elapsed().as_millis() as u64,
            dll = %staged.display(),
            "Attached Win11 XAML Taskbar TAP into explorer.exe"
        );
    } else {
        warn!(
            explorer_pid = pid,
            timeout_s = READY_WAIT_TIMEOUT.as_secs(),
            "Win11 XAML Taskbar TAP did not signal Ready within timeout"
        );
    }
}

// ============================================================================
// High-Level Stateful Controller Owned by `TaskbarStyler`
// ============================================================================

/// Stateful Win11 XAML TAP lifecycle controller owned by [`crate::taskbar::TaskbarStyler`].
pub struct TaskbarTapClient {
    shm: Option<Arc<Mutex<TapSharedMem>>>,
    explorer_pid: Option<u32>,
    expected_dll_hash12: Option<String>,
    last_published: Vec<TapTargetEntry>,
    last_load_attempt: Option<Instant>,
    loading: Arc<AtomicBool>,
}

impl std::fmt::Debug for TaskbarTapClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskbarTapClient")
            .field("ready", &self.is_ready())
            .field("cleared", &self.is_confirmed_cleared())
            .field("explorer_pid", &self.explorer_pid)
            .finish()
    }
}

impl Default for TaskbarTapClient {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarTapClient {
    pub fn new() -> Self {
        Self {
            shm: None,
            explorer_pid: None,
            expected_dll_hash12: None,
            last_published: Vec::new(),
            last_load_attempt: None,
            loading: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns `true` if the current build of `sora_taskbar_tap.dll` is attached inside `explorer.exe`.
    pub fn is_ready(&self) -> bool {
        let Some(pid) = self.explorer_pid else {
            return false;
        };
        match self.expected_dll_hash12.as_deref() {
            Some(hash12) if !hash12.is_empty() => is_build_ready_in_explorer(pid, hash12),
            _ => is_ready_in_explorer(pid),
        }
    }

    /// Returns `true` ONLY when `sora_taskbar_tap.dll` confirms >= 1 taskbar background is hidden.
    pub fn is_confirmed_cleared(&self) -> bool {
        self.explorer_pid.is_some_and(is_cleared_in_explorer)
    }

    /// Returns `true` when TAP is attached and actively clearing (or ready inside Explorer).
    pub fn is_active(&self) -> bool {
        self.is_confirmed_cleared() || self.is_ready()
    }

    fn ensure_shm(&mut self) -> bool {
        if self.shm.is_some() {
            return true;
        }
        match TapSharedMem::open_or_create() {
            Ok(mem) => {
                let arc = Arc::new(Mutex::new(mem));
                if let Ok(mut slot) = global_tap_slot().lock() {
                    *slot = Some(Arc::clone(&arc));
                }
                self.shm = Some(arc);
                true
            }
            Err(err) => {
                warn!(error = %err, "Failed to create TAP shared memory mapping");
                false
            }
        }
    }

    /// Publishes the exact per-monitor taskbar targets (`hwnd`, `fill_opacity_milli`,
    /// `stroke_opacity_milli`) into kernel shared memory. Passing `&[]` restores all taskbars.
    pub fn publish_targets(&mut self, targets: &[TapTargetEntry]) {
        if targets.is_empty() {
            if let Some(shm) = self.shm.as_ref()
                && let Ok(mut guard) = shm.lock()
            {
                guard.clear();
            }
            self.last_published.clear();
            return;
        }
        if !self.ensure_shm() {
            return;
        }
        if self.last_published == targets {
            return;
        }
        if let Some(shm) = self.shm.as_ref()
            && let Ok(mut guard) = shm.lock()
        {
            guard.write_targets(targets);
            self.last_published = targets.to_vec();
        }
    }

    /// Ensures `sora_taskbar_tap.dll` is loaded into the `explorer.exe` process owning
    /// `shell_tray_hwnd`. Non-blocking: spawns a background hook loader with 15s cooldown.
    pub fn ensure_injected(&mut self, shell_tray_hwnd: HWND) -> bool {
        if shell_tray_hwnd.0.is_null() {
            return false;
        }
        let mut pid: u32 = 0;
        let tid = unsafe { GetWindowThreadProcessId(shell_tray_hwnd, Some(&mut pid)) };
        if pid == 0 || tid == 0 {
            return false;
        }

        if self.explorer_pid != Some(pid) {
            self.explorer_pid = Some(pid);
            self.last_load_attempt = None;
        }

        if self.expected_dll_hash12.is_none()
            && let Some(ref p) = resolve_tap_dll_path()
        {
            self.expected_dll_hash12 = compute_dll_hash12(p);
        }

        if self.is_ready() {
            return true;
        }

        if let Some(last) = self.last_load_attempt
            && last.elapsed() < LOAD_RETRY_COOLDOWN
        {
            return false;
        }
        if self
            .loading
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        self.last_load_attempt = Some(Instant::now());

        let Some(dll_path) = resolve_tap_dll_path() else {
            self.loading.store(false, Ordering::Release);
            warn!(
                dll = TAP_DLL_FILENAME,
                "sora_taskbar_tap.dll not found in ext/ or next to daemon executable; using SWCA-only"
            );
            return false;
        };
        let expected_hash = compute_dll_hash12(&dll_path).unwrap_or_default();
        if !expected_hash.is_empty() {
            self.expected_dll_hash12 = Some(expected_hash.clone());
        }

        let loading_flag = Arc::clone(&self.loading);
        let hwnd_raw = shell_tray_hwnd.0 as isize;
        let spawn = thread::Builder::new()
            .name("sora-tap-loader".to_string())
            .spawn(move || {
                load_tap_into_explorer_sync(hwnd_raw, pid, tid, &dll_path, &expected_hash);
                loading_flag.store(false, Ordering::Release);
            });
        if let Err(err) = spawn {
            self.loading.store(false, Ordering::Release);
            debug!(error = %err, "failed to spawn sora-tap-loader thread");
        }

        self.is_ready()
    }

    /// Restores all taskbar surfaces by clearing the shared memory target list.
    pub fn send_restore(&mut self) {
        self.publish_targets(&[]);
    }

    /// Clears cached Explorer PID state after `TaskbarCreated` so TAP re-attaches cleanly.
    pub fn reset_after_explorer_restart(&mut self) {
        self.explorer_pid = None;
        self.last_load_attempt = None;
        self.last_published.clear();
    }

    /// Cleanly clears and closes shared memory (called on `TaskbarStyler::drop`).
    pub fn shutdown(&mut self) {
        self.publish_targets(&[]);
        if let Ok(mut slot) = global_tap_slot().lock() {
            *slot = None;
        }
        self.shm = None;
        self.explorer_pid = None;
        self.last_published.clear();
    }
}

impl Drop for TaskbarTapClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ============================================================================
// Per-User DACL Security Descriptor Helpers
// ============================================================================

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.0)));
            }
        }
    }
}

fn current_user_sid_string() -> Result<String, String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;
    let token_guard = OwnedHandle(token);

    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token_guard.0, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err("GetTokenInformation(TokenUser) returned zero length".into());
    }

    let mut buf = vec![0u8; needed as usize];
    unsafe {
        GetTokenInformation(
            token_guard.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| format!("GetTokenInformation(TokenUser) failed: {e}"))?;

    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut sid_pwstr = PWSTR::null();
    unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }
        .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))?;

    let sid_str = unsafe { sid_pwstr.to_string() }
        .map_err(|e| format!("invalid UTF-16 SID string: {e}"))?;
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sid_pwstr.0.cast())));
    }
    Ok(sid_str)
}

fn build_per_user_security_descriptor() -> Result<OwnedSecurityDescriptor, String> {
    let sid = current_user_sid_string()?;
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_w = to_wide_null(&sddl);

    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;

    Ok(OwnedSecurityDescriptor(sd))
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}

fn to_wide_null_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(core::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tap_status_line_handles_valid_and_invalid_inputs() {
        assert_eq!(
            parse_tap_status_line("STATUS surfaces=2 cleared=1\n"),
            Some((2, true))
        );
        assert_eq!(
            parse_tap_status_line("STATUS surfaces=0 cleared=0"),
            Some((0, false))
        );
        assert_eq!(parse_tap_status_line("HELLO 1.0.0\n"), None);
    }

    #[test]
    fn parse_and_verify_tap_hello_version() {
        assert_eq!(parse_tap_hello_version("HELLO 1.0.0\n"), Some("1.0.0"));
        assert!(verify_tap_hello_version("HELLO 1.0.0\n", "1.0.0"));
        assert!(!verify_tap_hello_version("HELLO 0.9.0\n", "1.0.0"));
    }

    #[test]
    fn stage_tap_dll_copy_uses_deterministic_content_hash_and_cleans_old() {
        let root = std::env::temp_dir().join(format!("sora-tap-stage-{}", std::process::id()));
        let src = root.join("sora_taskbar_tap.dll");
        let cache = root.join("cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(&src, b"dummy-tap-dll-bytes-v1").unwrap();
        let stale = cache.join("sora_taskbar_tap.000000000000.dll");
        fs::write(&stale, b"old").unwrap();

        let staged1 = stage_tap_dll_copy(&src, &cache).unwrap();
        let staged2 = stage_tap_dll_copy(&src, &cache).unwrap();
        assert_eq!(staged1, staged2);
        assert!(staged1.is_file());
        assert!(!stale.exists(), "stale unlocked copy should be cleaned up");

        let _ = fs::remove_dir_all(&root);
    }
}
