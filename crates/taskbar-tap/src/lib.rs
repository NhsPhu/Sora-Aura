//! Clean-Room Pure-Rust Windows 11 XAML Diagnostics TAP DLL (`sora_taskbar_tap.dll`) for Sora Aura.
//!
//! Architecture (inspired by MusicBar & TranslucentTB, written clean-room in Pure Rust):
//! 1. `SoraAuraDaemon.exe` loads a content-hashed copy of `sora_taskbar_tap.dll` into `explorer.exe`
//!    via a brief `WH_CALLWNDPROC` hook (`TapHookProc`) on `Shell_TrayWnd`'s thread, then unhooks.
//! 2. Inside `explorer.exe`, `DllMain` pins the module and spawns a bootstrap thread that probes
//!    `VisualDiagConnection1..=100+` across fresh per-try threads (using `Windows.UI.Xaml.dll`,
//!    with `Microsoft.Internal.FrameworkUdk.dll` fallback) until an instance actually contains
//!    `Taskbar.TaskbarFrame` -> `BackgroundFill` / `BackgroundStroke`.
//! 3. `SetSite` returns immediately and calls `AdviseVisualTreeChange` on a dedicated watcher thread
//!    (never hanging `SetSite`), tolerating `E_UNEXPECTED` blind-mode when another consumer holds
//!    the diagnostics slot after walking the tree.
//! 4. Each XAML UI thread gets its own `HWND_MESSAGE` pump (`pumps: HashMap<u32, isize>`) so all
//!    property mutations run on the exact owning STA thread (zero `RPC_E_WRONG_THREAD` across
//!    multi-monitor taskbars).
//! 5. Each taskbar background rectangle resolves its owning `Shell_TrayWnd`/`Shell_SecondaryTrayWnd`
//!    `HWND` via `DesktopWindowXamlSource` (`IDesktopWindowXamlSourceNative::get_WindowHandle` ->
//!    `GetAncestor(GA_ROOT)`), and reads the kernel-managed shared memory list
//!    `Local\SoraAura.TaskbarClear.v1`. If `SoraAuraDaemon.exe` exits or crashes, Windows destroys
//!    the mapping automatically and every taskbar restores its original opacity within 250 ms.
//! 6. Strictly Opacity-only (never mutates `Fill` brush so Win11 Light/Dark mode transitions stay
//!    100% intact), pins `Windows.Foundation.Double` via `keep_zero`, and wraps all FFI/COM entry
//!    points in `std::panic::catch_unwind`.

mod watcher;
mod xamlom;

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, c_void};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, CloseHandle, E_FAIL, E_INVALIDARG,
    E_NOINTERFACE, E_POINTER, HANDLE, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, IClassFactory, IClassFactory_Impl,
};
use windows::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32,
    LoadLibraryExW,
};
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows_core::{
    BOOL, BSTR, GUID, HRESULT, IInspectable, IUnknown, Interface, PCWSTR, Ref, implement, s, w,
};

use crate::watcher::{
    TAP_BUILD_EVENT_PREFIX, TAP_CLEARED_EVENT_PREFIX, TAP_MAX_TARGETS, TAP_READY_EVENT_PREFIX,
    TAP_RETIRE_EVENT_NAME, TAP_SHM_VERSION_MAGIC, TAP_TARGETS_SHM_NAME, TAP_WATCHING_EVENT_PREFIX,
    TapTargetEntry, TapTargetList, TargetElementKind, VisualTreeTracker, extract_tap_dll_build_tag,
    resolve_target_opacity,
};
use crate::xamlom::{
    BASE_VALUE_SOURCE_LOCAL, IDesktopWindowXamlSource, IDesktopWindowXamlSourceNative,
    IVisualTreeService, IVisualTreeService2, IVisualTreeServiceCallback,
    IVisualTreeServiceCallback_Impl, IVisualTreeServiceCallback2, IVisualTreeServiceCallback2_Impl,
    IXamlDiagnostics, InstanceHandle, ParentChildRelation, PropertyChainSource, PropertyChainValue,
    RWE_TASKBAR_TAP_CLSID, RawBstr, VisualElement, VisualElementState, VisualMutationType,
};

const DLL_PROCESS_ATTACH: u32 = 1;
const TAP_LOG_MAX_BYTES: u64 = 256 * 1024;
const MAX_DIAGNOSTIC_NODE_LOGS: usize = 40;
const E_NOTFOUND_HR: HRESULT = HRESULT(0x8007_0490_u32 as i32);

const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000;
const FILE_MAP_READ_ACCESS: u32 = 0x0004;
const WAIT_OBJECT_0_VAL: u32 = 0;
const GA_ROOT_VAL: u32 = 2;
const GET_MODULE_HANDLE_EX_FLAG_PIN_VAL: u32 = 0x0000_0001;
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS_VAL: u32 = 0x0000_0004;

static G_MODULE: AtomicIsize = AtomicIsize::new(0);
static INSTALL_STARTED: AtomicBool = AtomicBool::new(false);
static SAW_TASKBAR: AtomicBool = AtomicBool::new(false);
static WALK_COUNT: AtomicU32 = AtomicU32::new(0);
static DLL_OBJECTS: AtomicU32 = AtomicU32::new(0);
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Cross-connection ownership & hidden-state registry inside `explorer.exe`.
/// Prevents two XAML connections from claiming the same rectangle or mistaking our `0` for its own.
#[derive(Default)]
struct GlobalSurfaceRegistry {
    owner: HashMap<InstanceHandle, usize>,
    hidden: HashMap<InstanceHandle, OwnOpacity>,
}

static GLOBAL_REGISTRY: OnceLock<Mutex<GlobalSurfaceRegistry>> = OnceLock::new();

fn global_registry() -> &'static Mutex<GlobalSurfaceRegistry> {
    GLOBAL_REGISTRY.get_or_init(|| Mutex::new(GlobalSurfaceRegistry::default()))
}

#[inline]
fn inc_dll_objects() {
    DLL_OBJECTS.fetch_add(1, Ordering::AcqRel);
}

#[inline]
fn dec_dll_objects() {
    DLL_OBJECTS.fetch_sub(1, Ordering::AcqRel);
}

// ============================================================================
// Raw Win32 Links (Zero Extra Crate Features)
// ============================================================================

windows_core::link!("kernel32.dll" "system" fn GetCurrentProcessId() -> u32);
windows_core::link!("kernel32.dll" "system" fn GetCurrentThreadId() -> u32);
windows_core::link!("kernel32.dll" "system" fn GetModuleFileNameW(
    hmodule: *mut c_void,
    lpfilename: *mut u16,
    nsize: u32
) -> u32);
windows_core::link!("kernel32.dll" "system" fn GetModuleHandleExW(
    dwflags: u32,
    lpmodulename: *const c_void,
    phmodule: *mut *mut c_void
) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn CreateThread(
    lpthreadattributes: *const c_void,
    dwstacksize: usize,
    lpstartaddress: unsafe extern "system" fn(*mut c_void) -> u32,
    lpparameter: *mut c_void,
    dwcreationflags: u32,
    lpthreadid: *mut u32
) -> HANDLE);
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
windows_core::link!("kernel32.dll" "system" fn OpenFileMappingW(
    dwdesiredaccess: u32,
    binherithandle: BOOL,
    lpname: *const u16
) -> HANDLE);
windows_core::link!("kernel32.dll" "system" fn MapViewOfFile(
    hfilemappingobject: HANDLE,
    dwdesiredaccess: u32,
    dwfileoffsethigh: u32,
    dwfileoffsetlow: u32,
    dwnumberofbytestomap: usize
) -> *const c_void);
windows_core::link!("kernel32.dll" "system" fn UnmapViewOfFile(lpbaseaddress: *const c_void) -> BOOL);
windows_core::link!("user32.dll" "system" fn CallNextHookEx(
    hhk: *mut c_void,
    ncode: i32,
    wparam: usize,
    lparam: isize
) -> isize);
windows_core::link!("user32.dll" "system" fn GetAncestor(
    hwnd: *mut c_void,
    gaflags: u32
) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn FindWindowW(
    lpclassname: *const u16,
    lpwindowname: *const u16
) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn FindWindowExW(
    hwndparent: *mut c_void,
    hwndchildafter: *mut c_void,
    lpszclass: *const u16,
    lpszwindow: *const u16
) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn GetClassNameW(
    hwnd: *mut c_void,
    lpclassname: *mut u16,
    nmaxcount: i32
) -> i32);
windows_core::link!("user32.dll" "system" fn CreateWindowExW(
    dwexstyle: u32,
    lpclassname: *const u16,
    lpwindowname: *const u16,
    dwstyle: u32,
    x: i32,
    y: i32,
    nwidth: i32,
    nheight: i32,
    hwndparent: *mut c_void,
    hmenu: *mut c_void,
    hinstance: *mut c_void,
    lpparam: *mut c_void
) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn SetWindowLongPtrW(
    hwnd: *mut c_void,
    nindex: i32,
    dwnewlong: isize
) -> isize);
windows_core::link!("user32.dll" "system" fn GetWindowLongPtrW(
    hwnd: *mut c_void,
    nindex: i32
) -> isize);
windows_core::link!("user32.dll" "system" fn DefWindowProcW(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize
) -> isize);
windows_core::link!("user32.dll" "system" fn DestroyWindow(hwnd: *mut c_void) -> BOOL);
windows_core::link!("user32.dll" "system" fn PostMessageW(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize
) -> BOOL);
windows_core::link!("user32.dll" "system" fn SendMessageTimeoutW(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
    fuflags: u32,
    utimeout: u32,
    lpdwresult: *mut usize
) -> isize);
windows_core::link!("oleaut32.dll" "system" fn SysFreeString(bstr_string: *mut u16));
windows_core::link!("ole32.dll" "system" fn CoTaskMemFree(pv: *mut c_void));

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(core::iter::once(0))
        .collect()
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct ComThreadGuard(bool);

impl ComThreadGuard {
    fn init_mta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComThreadGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

// ============================================================================
// Panic-Safe Diagnostic File Logger (`%LOCALAPPDATA%\SoraAura\logs\tap.log`)
// ============================================================================

fn tap_log_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("SoraAura")
            .join("logs")
            .join("tap.log"),
    )
}

pub(crate) fn tap_log(msg: &str) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(path) = tap_log_path() else {
            return;
        };
        let Ok(_guard) = LOG_LOCK.lock() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let should_truncate = fs::metadata(&path)
            .map(|m| m.len() > TAP_LOG_MAX_BYTES)
            .unwrap_or(false);
        let mut opts = OpenOptions::new();
        opts.create(true).write(true);
        if should_truncate {
            opts.truncate(true);
        } else {
            opts.append(true);
        }
        let Ok(mut file) = opts.open(&path) else {
            return;
        };
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let pid = unsafe { GetCurrentProcessId() };
        let tid = unsafe { GetCurrentThreadId() };
        let _ = writeln!(file, "[{ts_ms}] [pid={pid} tid={tid}] {msg}");
    }));
}

fn is_interesting_node(elem_type: &str, elem_name: &str) -> bool {
    elem_type.contains("Taskbar")
        || elem_type.ends_with("DesktopWindowXamlSource")
        || elem_name.contains("Background")
        || elem_name.contains("Fill")
        || elem_name.contains("Stroke")
}

// ============================================================================
// Kernel Event & Shared Memory Helpers
// ============================================================================

fn event_exists(name: &str) -> bool {
    let wide = to_wide_null(name);
    let h = unsafe { OpenEventW(SYNCHRONIZE_ACCESS, BOOL(0), wide.as_ptr()) };
    if !h.is_invalid() && !h.0.is_null() {
        unsafe {
            let _ = CloseHandle(h);
        }
        true
    } else {
        false
    }
}

fn create_named_event(name: &str, initial_signaled: bool) -> Option<OwnedHandle> {
    let wide = to_wide_null(name);
    let h = unsafe {
        CreateEventW(
            core::ptr::null(),
            BOOL(1),
            BOOL(if initial_signaled { 1 } else { 0 }),
            wide.as_ptr(),
        )
    };
    if !h.is_invalid() && !h.0.is_null() {
        Some(OwnedHandle(h))
    } else {
        None
    }
}

fn retire_requested() -> bool {
    let wide = to_wide_null(TAP_RETIRE_EVENT_NAME);
    let h = unsafe { OpenEventW(SYNCHRONIZE_ACCESS, BOOL(0), wide.as_ptr()) };
    if h.is_invalid() || h.0.is_null() {
        return false;
    }
    let signaled = unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0_VAL;
    unsafe {
        let _ = CloseHandle(h);
    }
    signaled
}

/// Reads the live per-monitor target list from `Local\SoraAura.TaskbarClear.v1`.
/// Returns an empty vector if `SoraAuraDaemon.exe` is not running or has cleared the list.
fn read_wanted_targets() -> Vec<TapTargetEntry> {
    read_wanted_targets_from(TAP_TARGETS_SHM_NAME)
}

fn read_wanted_targets_from(mapping_name: &str) -> Vec<TapTargetEntry> {
    let wide = to_wide_null(mapping_name);
    let mapping = unsafe { OpenFileMappingW(FILE_MAP_READ_ACCESS, BOOL(0), wide.as_ptr()) };
    if mapping.is_invalid() || mapping.0.is_null() {
        return Vec::new();
    }
    let _guard = OwnedHandle(mapping);
    let view = unsafe {
        MapViewOfFile(
            mapping,
            FILE_MAP_READ_ACCESS,
            0,
            0,
            core::mem::size_of::<TapTargetList>(),
        )
    };
    if view.is_null() {
        return Vec::new();
    }
    let list = unsafe { core::ptr::read_volatile(view.cast::<TapTargetList>()) };
    unsafe {
        let _ = UnmapViewOfFile(view);
    }
    if list.version_magic != TAP_SHM_VERSION_MAGIC {
        return Vec::new();
    }
    let n = (list.count as usize).min(TAP_MAX_TARGETS);
    list.targets[..n].to_vec()
}

fn count_explorer_taskbar_windows() -> usize {
    let mut n = 0usize;
    let primary = unsafe { FindWindowW(w!("Shell_TrayWnd").as_ptr(), core::ptr::null()) };
    if !primary.is_null() {
        n += 1;
    }
    let mut cursor = core::ptr::null_mut();
    loop {
        let next = unsafe {
            FindWindowExW(
                core::ptr::null_mut(),
                cursor,
                w!("Shell_SecondaryTrayWnd").as_ptr(),
                core::ptr::null(),
            )
        };
        if next.is_null() {
            break;
        }
        n += 1;
        cursor = next;
    }
    n
}

fn current_module_build_tag(hmod: *mut c_void) -> Option<String> {
    if hmod.is_null() {
        return None;
    }
    let mut path_buf = [0u16; 520];
    let path_len =
        unsafe { GetModuleFileNameW(hmod, path_buf.as_mut_ptr(), path_buf.len() as u32) } as usize;
    if path_len == 0 || path_len >= path_buf.len() {
        return None;
    }
    let dll_path = String::from_utf16_lossy(&path_buf[..path_len]);
    extract_tap_dll_build_tag(&dll_path)
}

fn is_in_explorer_exe() -> bool {
    let mut buf = [0u16; 260];
    let len = unsafe { GetModuleFileNameW(core::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) }
        as usize;
    if len == 0 || len >= buf.len() {
        return false;
    }
    let full = String::from_utf16_lossy(&buf[..len]);
    full.rsplit('\\')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

// ============================================================================
// Send-Safe COM Interface Wrapper (Always Cloned & Unlocked Before COM Calls!)
// ============================================================================

struct SendCom<T>(T);

// SAFETY: `IXamlDiagnostics` and `IVisualTreeService2` are agile in-proc services; all UI-thread
// XAML element mutations are marshaled onto the exact owning XAML thread via per-thread `HWND_MESSAGE`.
unsafe impl<T> Send for SendCom<T> {}

impl<T: Clone> Clone for SendCom<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

// ============================================================================
// DLL Entry Points (`DllMain`, `TapHookProc`, `DllGetClassObject`, `DllCanUnloadNow`)
// ============================================================================

/// Hook procedure used ONLY so `SetWindowsHookExW(WH_CALLWNDPROC)` loads this DLL into `explorer.exe`.
///
/// # Safety
/// Standard Win32 `WH_CALLWNDPROC` hook callback contract.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn TapHookProc(code: i32, wparam: usize, lparam: isize) -> isize {
    unsafe { CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam) }
}

/// Windows DLL entrypoint. Strictly minimal under loader lock.
///
/// # Safety
/// Invoked by the Windows loader with valid `hinst` and reason code.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(
    hinst: HMODULE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason != DLL_PROCESS_ATTACH {
        return BOOL(1);
    }
    G_MODULE.store(hinst.0 as isize, Ordering::Release);
    unsafe {
        let _ = DisableThreadLibraryCalls(hinst);
    }

    // When `SoraAuraDaemon.exe` loads this DLL to resolve `TapHookProc`, do nothing.
    if !is_in_explorer_exe() {
        return BOOL(1);
    }

    // Already attached with this exact DLL build in this Explorer instance -> nothing more to do.
    let pid = unsafe { GetCurrentProcessId() };
    if let Some(tag) = current_module_build_tag(hinst.0) {
        let build_ev = format!("{TAP_BUILD_EVENT_PREFIX}{tag}.{pid}");
        if event_exists(&build_ev) {
            return BOOL(1);
        }
    } else if event_exists(&format!("{TAP_READY_EVENT_PREFIX}{pid}")) {
        return BOOL(1);
    }

    if INSTALL_STARTED.swap(true, Ordering::AcqRel) {
        return BOOL(1);
    }

    // Pin module so Explorer never unloads code while our watcher thread is running.
    let mut pinned: *mut c_void = core::ptr::null_mut();
    unsafe {
        let _ = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS_VAL | GET_MODULE_HANDLE_EX_FLAG_PIN_VAL,
            DllMain as *const c_void,
            &mut pinned,
        );
        let thread = CreateThread(
            core::ptr::null(),
            0,
            install_xaml_tap_entry,
            core::ptr::null_mut(),
            0,
            core::ptr::null_mut(),
        );
        if !thread.is_invalid() && !thread.0.is_null() {
            let _ = CloseHandle(thread);
        }
    }
    BOOL(1)
}

/// COM in-proc class factory export invoked by `Windows.UI.Xaml.dll` via `InitializeXamlDiagnosticsEx`.
///
/// # Safety
/// `rclsid`, `riid`, and `ppv` must follow standard COM `DllGetClassObject` pointer contracts.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
        if ppv.is_null() {
            return E_POINTER;
        }
        *ppv = core::ptr::null_mut();
        if rclsid.is_null() || riid.is_null() {
            return E_INVALIDARG;
        }
        if *rclsid != RWE_TASKBAR_TAP_CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = TapClassFactory::new().into();
        let hr = factory.query(riid, ppv);
        if hr.is_err() {
            *ppv = core::ptr::null_mut();
        }
        hr
    }));
    result.unwrap_or(E_FAIL)
}

/// COM unload eligibility export; returns `S_FALSE` while pinned inside `explorer.exe`.
///
/// # Safety
/// Invoked by the COM runtime per standard `DllCanUnloadNow` semantics.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    let result = catch_unwind(|| {
        if INSTALL_STARTED.load(Ordering::Acquire) || DLL_OBJECTS.load(Ordering::Acquire) > 0 {
            S_FALSE
        } else {
            S_OK
        }
    });
    result.unwrap_or(S_FALSE)
}

// ============================================================================
// In-Process Multi-Instance XAML Diagnostics Bootstrap (Runs Inside `explorer.exe`)
// ============================================================================

type InitializeXamlDiagnosticsExFn = unsafe extern "system" fn(
    end_point_name: PCWSTR,
    pid: u32,
    wsz_dll_xaml_diagnostics: PCWSTR,
    wsz_tap_dll_name: PCWSTR,
    tap_clsid: GUID,
    wsz_initialization_data: PCWSTR,
) -> HRESULT;

unsafe extern "system" fn install_xaml_tap_entry(_param: *mut c_void) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(install_xaml_tap_thread));
    0
}

fn install_xaml_tap_thread() {
    let hmod = G_MODULE.load(Ordering::Acquire) as *mut c_void;
    let mut path_buf = [0u16; 520];
    let path_len = unsafe { GetModuleFileNameW(hmod, path_buf.as_mut_ptr(), path_buf.len() as u32) }
        as usize;
    if path_len == 0 || path_len >= path_buf.len() {
        tap_log("install: GetModuleFileNameW failed");
        return;
    }
    let dll_path = String::from_utf16_lossy(&path_buf[..path_len]);
    tap_log(&format!("install: loaded into explorer.exe from {dll_path}"));

    // If an older TAP DLL build is mid-retire, wait up to 1.5s for the retire signal to clear.
    for _ in 0..30 {
        if !retire_requested() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let (fw_name, init_fn) = match resolve_xaml_diag_init() {
        Some(pair) => pair,
        None => {
            tap_log("install: InitializeXamlDiagnosticsEx unavailable in this Explorer");
            return;
        }
    };

    let pid = unsafe { GetCurrentProcessId() };
    let dll_wide = to_wide_null(&dll_path);
    let mut next_num: u32 = 1;
    let mut connected_any = false;

    // Probe XAML instances one at a time across fresh per-try threads until one shows a taskbar.
    for round in 1..=60u32 {
        if SAW_TASKBAR.load(Ordering::Acquire) || retire_requested() {
            break;
        }
        while !SAW_TASKBAR.load(Ordering::Acquire) && !retire_requested() {
            let start_num = next_num;
            let walks_before = WALK_COUNT.load(Ordering::Acquire);
            let dll_w_clone = dll_wide.clone();

            let probe_res = std::thread::spawn(move || -> (HRESULT, u32) {
                let mut hr = E_NOTFOUND_HR;
                let mut num = start_num;
                let last = start_num.saturating_add(100);
                while num <= last {
                    let ep_wide = to_wide_null(&format!("VisualDiagConnection{num}"));
                    hr = unsafe {
                        init_fn(
                            PCWSTR(ep_wide.as_ptr()),
                            pid,
                            w!(""),
                            PCWSTR(dll_w_clone.as_ptr()),
                            RWE_TASKBAR_TAP_CLSID,
                            PCWSTR::null(),
                        )
                    };
                    if hr != E_NOTFOUND_HR {
                        break;
                    }
                    num += 1;
                }
                (hr, num)
            })
            .join();

            let (hr, matched_num) = match probe_res {
                Ok(v) => v,
                Err(_) => break,
            };

            if hr == E_NOTFOUND_HR {
                if round == 1 && !connected_any {
                    tap_log(&format!("install: {fw_name}: no VisualDiagConnection ready yet"));
                }
                break;
            }

            next_num = matched_num.saturating_add(1);
            if hr.is_err() {
                tap_log(&format!(
                    "install: {fw_name} VisualDiagConnection{matched_num} -> hr=0x{:08X}",
                    hr.0 as u32
                ));
                continue;
            }

            connected_any = true;
            tap_log(&format!(
                "install: connected to {fw_name} via VisualDiagConnection{matched_num}"
            ));
            // Wait up to 5s for this connection's visual tree walk to complete before probing next.
            for _ in 0..50 {
                if SAW_TASKBAR.load(Ordering::Acquire)
                    || WALK_COUNT.load(Ordering::Acquire) > walks_before
                    || retire_requested()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        if !SAW_TASKBAR.load(Ordering::Acquire) && !retire_requested() {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    if !SAW_TASKBAR.load(Ordering::Acquire) {
        tap_log("install: finished probing without finding taskbar background surfaces");
    }
}

fn resolve_xaml_diag_init() -> Option<(&'static str, InitializeXamlDiagnosticsExFn)> {
    unsafe {
        if let Ok(wux) = LoadLibraryExW(
            w!("Windows.UI.Xaml.dll"),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        ) && let Some(proc) = GetProcAddress(wux, s!("InitializeXamlDiagnosticsEx"))
        {
            let f: InitializeXamlDiagnosticsExFn = core::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                InitializeXamlDiagnosticsExFn,
            >(proc);
            return Some(("system XAML", f));
        }
        if let Ok(udk) = GetModuleHandleW(w!("Microsoft.Internal.FrameworkUdk.dll"))
            && let Some(proc) = GetProcAddress(udk, s!("InitializeXamlDiagnosticsEx"))
        {
            let f: InitializeXamlDiagnosticsExFn = core::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                InitializeXamlDiagnosticsExFn,
            >(proc);
            return Some(("WinUI 3", f));
        }
    }
    None
}

// ============================================================================
// Per-Surface State, Own-Opacity Preservation & Per-Thread Message Pumps
// ============================================================================

#[derive(Debug, Clone, Default)]
struct OwnOpacity {
    is_local: bool,
    value_text: String,
}

struct SurfaceState {
    handle: InstanceHandle,
    kind: TargetElementKind,
    thread_id: u32,
    opacity_idx: u32,
    value_type: String,
    cached_double_key: Option<u32>,
    cached_double_handle: InstanceHandle,
    keep_double: Option<SendCom<IInspectable>>,
    taskbar_hwnd: Option<u64>,
    reported_unknown_hwnd: bool,
    last_failed_hr: HRESULT,
}

#[derive(Default)]
struct TapState {
    tracker: VisualTreeTracker,
    surfaces: HashMap<InstanceHandle, SurfaceState>,
    pumps: HashMap<u32, isize>,
    wanted: Vec<TapTargetEntry>,
    surface_lost: bool,
    diag: Option<SendCom<IXamlDiagnostics>>,
    vts2: Option<SendCom<IVisualTreeService2>>,
    watcher_cb: Option<SendCom<IVisualTreeServiceCallback>>,
    logged_nodes: HashSet<(String, String)>,
}

struct TapShared {
    owner_id: usize,
    state: Mutex<TapState>,
}

static NEXT_OWNER_ID: AtomicU32 = AtomicU32::new(1);

impl TapShared {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            owner_id: NEXT_OWNER_ID.fetch_add(1, Ordering::Relaxed) as usize,
            state: Mutex::new(TapState::default()),
        })
    }
}

const WM_NCDESTROY: u32 = 0x0082;
const WM_TAP_SYNC: u32 = 0x8001;
const GWLP_WNDPROC: i32 = -4;
const GWLP_USERDATA: i32 = -21;
const HWND_MESSAGE_RAW: isize = -3;
const SMTO_ABORTIFHUNG_VAL: u32 = 0x0002;

fn ensure_pump_for_current_thread(shared: &Arc<TapShared>) {
    let tid = unsafe { GetCurrentThreadId() };
    if let Ok(guard) = shared.state.lock()
        && guard.pumps.contains_key(&tid)
    {
        return;
    }

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            w!("STATIC").as_ptr(),
            w!("SoraAuraTapPump").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE_RAW as *mut c_void,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    inc_dll_objects();
    let raw_shared = Arc::into_raw(Arc::clone(shared)) as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_shared);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, tap_pump_wndproc as *const () as isize);
    }
    if let Ok(mut guard) = shared.state.lock() {
        guard.pumps.insert(tid, hwnd as isize);
    }
}

unsafe extern "system" fn tap_pump_wndproc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let res = catch_unwind(AssertUnwindSafe(|| unsafe {
        let user_data = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if msg == WM_NCDESTROY {
            if user_data != 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = Arc::from_raw(user_data as *const TapShared);
                dec_dll_objects();
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        if msg == WM_TAP_SYNC && user_data != 0 {
            let shared = &*(user_data as *const TapShared);
            apply_on_current_thread(shared);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }));
    res.unwrap_or(0)
}

// ============================================================================
// XAML Property Chain, Own-Opacity & Per-Monitor HWND Resolution (XAML Thread)
// ============================================================================

fn free_raw_bstr(bstr: RawBstr) {
    if !bstr.0.is_null() {
        unsafe { SysFreeString(bstr.0.cast_mut()) };
    }
}

fn for_each_property_value<F>(
    vts: &IVisualTreeService2,
    handle: InstanceHandle,
    mut visit: F,
) -> HRESULT
where
    F: FnMut(&PropertyChainValue, Option<&PropertyChainSource>),
{
    let mut source_count: u32 = 0;
    let mut sources: *mut PropertyChainSource = core::ptr::null_mut();
    let mut prop_count: u32 = 0;
    let mut values: *mut PropertyChainValue = core::ptr::null_mut();

    let hr = unsafe {
        vts.GetPropertyValuesChain(
            handle,
            &mut source_count,
            &mut sources,
            &mut prop_count,
            &mut values,
        )
    };
    if hr.is_err() {
        return hr;
    }

    unsafe {
        let src_slice = if !sources.is_null() && source_count > 0 {
            core::slice::from_raw_parts(sources, source_count as usize)
        } else {
            &[]
        };
        if !values.is_null() && prop_count > 0 {
            let val_slice = core::slice::from_raw_parts(values, prop_count as usize);
            for prop in val_slice {
                let src = src_slice.get(prop.property_chain_index as usize);
                visit(prop, src);
            }
            for prop in val_slice {
                free_raw_bstr(prop.r#type);
                free_raw_bstr(prop.declaring_type);
                free_raw_bstr(prop.value_type);
                free_raw_bstr(prop.item_type);
                free_raw_bstr(prop.value);
                free_raw_bstr(prop.property_name);
            }
            CoTaskMemFree(values.cast());
        }
        if !sources.is_null() && source_count > 0 {
            for src in src_slice {
                free_raw_bstr(src.target_type);
                free_raw_bstr(src.name);
                free_raw_bstr(src.src_info.file_name);
                free_raw_bstr(src.src_info.hash);
            }
            CoTaskMemFree(sources.cast());
        }
    }
    S_OK
}

fn find_opacity_property_index(vts: &IVisualTreeService2, handle: InstanceHandle) -> Option<u32> {
    let mut idx: u32 = 0;
    if unsafe { vts.GetPropertyIndex(handle, w!("Opacity"), &mut idx) }.is_ok() {
        return Some(idx);
    }
    let mut found = None;
    let _ = for_each_property_value(vts, handle, |prop, _| {
        if found.is_none() {
            let name = unsafe { prop.property_name.to_string_lossy() };
            if name == "Opacity" || name.ends_with(".Opacity") {
                found = Some(prop.index);
            }
        }
    });
    found
}

fn read_own_opacity(
    vts: &IVisualTreeService2,
    handle: InstanceHandle,
    value_type_out: &mut String,
) -> OwnOpacity {
    let mut own = OwnOpacity::default();
    let _ = for_each_property_value(vts, handle, |prop, src| {
        let name = unsafe { prop.property_name.to_string_lossy() };
        if name != "Opacity" && !name.ends_with(".Opacity") {
            return;
        }
        if value_type_out.is_empty() {
            let vt = unsafe { prop.value_type.to_string_lossy() };
            if !vt.is_empty() {
                *value_type_out = vt;
            }
        }
        if !own.is_local
            && let Some(s) = src
            && s.source == BASE_VALUE_SOURCE_LOCAL
        {
            let val_txt = unsafe { prop.value.to_string_lossy() };
            // Never mistake a leftover 0.0 from a helper for the taskbar's own opacity.
            if let Ok(parsed) = val_txt.trim().parse::<f64>()
                && parsed > 0.001
            {
                own.is_local = true;
                own.value_text = val_txt;
            }
        }
    });
    if value_type_out.is_empty() {
        *value_type_out = "Windows.Foundation.Double".to_string();
    }
    own
}

fn window_of_xaml_source(diag: &IXamlDiagnostics, source_handle: InstanceHandle) -> Option<u64> {
    let mut inspectable = None;
    if unsafe { diag.GetIInspectableFromHandle(source_handle, &mut inspectable) }.is_err() {
        return None;
    }
    let obj = inspectable?;
    let native: IDesktopWindowXamlSourceNative = obj.cast().ok()?;
    let mut island: *mut c_void = core::ptr::null_mut();
    if unsafe { native.get_WindowHandle(&mut island) }.is_err() || island.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(island, GA_ROOT_VAL) };
    if root.is_null() {
        None
    } else {
        Some(root as usize as u64)
    }
}

fn resolve_surface_taskbar_hwnd(
    shared: &TapShared,
    diag: &IXamlDiagnostics,
    rect_handle: InstanceHandle,
) -> Option<u64> {
    let (direct_source, frame_parent, all_sources) = shared
        .state
        .lock()
        .ok()?
        .tracker
        .resolve_frame_and_source(rect_handle);

    if let Some(src) = direct_source
        && let Some(hwnd) = window_of_xaml_source(diag, src)
    {
        return Some(hwnd);
    }

    let fp = frame_parent?;
    let mut root_insp = None;
    if unsafe { diag.GetIInspectableFromHandle(fp, &mut root_insp) }.is_err() {
        return None;
    }
    let root_unk: IUnknown = root_insp?.cast().ok()?;
    let root_ptr = root_unk.as_raw();

    for src in all_sources {
        let mut item = None;
        if unsafe { diag.GetIInspectableFromHandle(src, &mut item) }.is_err() {
            continue;
        }
        let Some(obj) = item else {
            continue;
        };
        let Ok(xaml_src) = obj.cast::<IDesktopWindowXamlSource>() else {
            continue;
        };
        let mut content = None;
        if unsafe { xaml_src.get_Content(&mut content) }.is_err() {
            continue;
        }
        let Some(c_elem) = content else {
            continue;
        };
        let Ok(c_unk) = c_elem.cast::<IUnknown>() else {
            continue;
        };
        if c_unk.as_raw() == root_ptr {
            return window_of_xaml_source(diag, src);
        }
    }
    None
}

fn create_double_instance(
    diag: &IXamlDiagnostics,
    vts: &IVisualTreeService2,
    value_type: &str,
    value_str: &str,
) -> Option<(InstanceHandle, Option<SendCom<IInspectable>>)> {
    let ty_bstr = BSTR::from(if value_type.is_empty() {
        "Windows.Foundation.Double"
    } else {
        value_type
    });
    let val_bstr = BSTR::from(value_str);
    let mut handle: InstanceHandle = 0;
    let hr = unsafe { vts.CreateInstance(ty_bstr.as_ptr(), val_bstr.as_ptr(), &mut handle) };
    if hr.is_err() || handle == 0 {
        return None;
    }
    // Pin the created WinRT Double via GetIInspectableFromHandle so XAML GC never collects it.
    let mut keep = None;
    let _ = unsafe { diag.GetIInspectableFromHandle(handle, &mut keep) };
    Some((handle, keep.map(SendCom)))
}

fn apply_single_surface(
    shared: &TapShared,
    diag: &IXamlDiagnostics,
    vts: &IVisualTreeService2,
    surface: &mut SurfaceState,
    desired_opacity: Option<f32>,
) -> bool {
    let existing_own = global_registry()
        .lock()
        .ok()
        .and_then(|g| g.hidden.get(&surface.handle).cloned());
    let is_hidden = existing_own.is_some();

    let Some(target_op) = desired_opacity else {
        // Restore native opacity!
        if !is_hidden {
            return true;
        }
        let own = existing_own.unwrap_or_default();
        let mut hr = if own.is_local && !own.value_text.is_empty() {
            if let Some((val_h, _keep)) =
                create_double_instance(diag, vts, &surface.value_type, &own.value_text)
            {
                unsafe { vts.SetProperty(surface.handle, val_h, surface.opacity_idx) }
            } else {
                E_FAIL
            }
        } else {
            unsafe { vts.ClearProperty(surface.handle, surface.opacity_idx) }
        };
        if hr.is_err() && own.is_local {
            hr = unsafe { vts.ClearProperty(surface.handle, surface.opacity_idx) };
        }
        if hr.is_err() && hr != E_NOTFOUND_HR {
            if hr != surface.last_failed_hr {
                tap_log(&format!(
                    "restore failed handle=0x{:X} hr=0x{:08X}; will retry",
                    surface.handle, hr.0 as u32
                ));
                surface.last_failed_hr = hr;
            }
            return true;
        }
        surface.last_failed_hr = S_OK;
        if let Ok(mut reg) = global_registry().lock() {
            reg.hidden.remove(&surface.handle);
        }
        tap_log(&format!("restored taskbar surface 0x{:X}", surface.handle));
        return true;
    };

    // Hide / apply opacity (strictly Opacity-only, never touching Fill brush!).
    let own = if !is_hidden {
        read_own_opacity(vts, surface.handle, &mut surface.value_type)
    } else {
        if surface.value_type.is_empty() {
            let _ = read_own_opacity(vts, surface.handle, &mut surface.value_type);
        }
        existing_own.unwrap_or_default()
    };

    let key = (target_op.clamp(0.0, 1.0) * 1000.0).round() as u32;
    let val_str = if key == 0 {
        "0".to_string()
    } else {
        format!("{:.3}", f64::from(key) / 1000.0)
    };

    if surface.cached_double_handle == 0 || surface.cached_double_key != Some(key) {
        if let Some((h, keep)) = create_double_instance(diag, vts, &surface.value_type, &val_str) {
            surface.cached_double_key = Some(key);
            surface.cached_double_handle = h;
            surface.keep_double = keep;
        } else {
            return true;
        }
    }

    let mut hr = unsafe { vts.SetProperty(surface.handle, surface.cached_double_handle, surface.opacity_idx) };
    if hr == E_NOTFOUND_HR {
        // Stale Double handle after a prior ClearProperty: recreate & retry once!
        surface.cached_double_handle = 0;
        surface.cached_double_key = None;
        surface.keep_double = None;
        if let Some((h, keep)) = create_double_instance(diag, vts, &surface.value_type, &val_str) {
            surface.cached_double_key = Some(key);
            surface.cached_double_handle = h;
            surface.keep_double = keep;
            hr = unsafe { vts.SetProperty(surface.handle, h, surface.opacity_idx) };
        }
    }

    if hr == E_NOTFOUND_HR {
        // Check if the element itself is gone (Explorer recreated its taskbar background).
        let still_alive = for_each_property_value(vts, surface.handle, |_, _| {}).is_ok();
        if !still_alive {
            tap_log(&format!(
                "surface 0x{:X} gone (recreated by Explorer); marking lost for re-walk",
                surface.handle
            ));
            if let Ok(mut reg) = global_registry().lock() {
                reg.hidden.remove(&surface.handle);
                reg.owner.remove(&surface.handle);
            }
            return false;
        }
        return true;
    }

    if hr.is_err() {
        if hr != surface.last_failed_hr {
            tap_log(&format!(
                "SetProperty(Opacity={val_str}) failed handle=0x{:X} hr=0x{:08X}",
                surface.handle, hr.0 as u32
            ));
            surface.last_failed_hr = hr;
        }
        return true;
    }

    surface.last_failed_hr = S_OK;
    if !is_hidden {
        if let Ok(mut reg) = global_registry().lock() {
            reg.hidden.insert(surface.handle, own);
        }
        tap_log(&format!(
            "hid taskbar surface 0x{:X} (hwnd={:?} kind={:?} opacity={val_str})",
            surface.handle, surface.taskbar_hwnd, surface.kind
        ));
    }
    let _ = shared;
    true
}

fn apply_on_current_thread(shared: &TapShared) {
    let tid = unsafe { GetCurrentThreadId() };
    let (diag_opt, vts_opt, wanted, mut mine) = {
        let Ok(mut guard) = shared.state.lock() else {
            return;
        };
        let diag = guard.diag.as_ref().map(|c| c.0.clone());
        let vts = guard.vts2.as_ref().map(|c| c.0.clone());
        let wanted = guard.wanted.clone();
        let handles: Vec<InstanceHandle> = guard
            .surfaces
            .values()
            .filter(|s| s.thread_id == tid)
            .map(|s| s.handle)
            .collect();
        let mut extracted = Vec::with_capacity(handles.len());
        for h in handles {
            if let Some(s) = guard.surfaces.remove(&h) {
                extracted.push(s);
            }
        }
        (diag, vts, wanted, extracted)
    };

    let (Some(diag), Some(vts)) = (diag_opt, vts_opt) else {
        // Put surfaces back untouched.
        if let Ok(mut guard) = shared.state.lock() {
            for s in mine {
                guard.surfaces.insert(s.handle, s);
            }
        }
        return;
    };

    let mut total_taskbars: Option<usize> = None;
    let mut keep_alive = Vec::with_capacity(mine.len());
    let mut any_lost = false;

    for mut s in mine.drain(..) {
        if !wanted.is_empty() && s.taskbar_hwnd.is_none() {
            s.taskbar_hwnd = resolve_surface_taskbar_hwnd(shared, &diag, s.handle);
            if let Some(hwnd) = s.taskbar_hwnd {
                let mut cls = [0u16; 64];
                let len = unsafe { GetClassNameW(hwnd as usize as *mut c_void, cls.as_mut_ptr(), 64) };
                let cls_str = if len > 0 {
                    String::from_utf16_lossy(&cls[..len as usize])
                } else {
                    String::new()
                };
                tap_log(&format!(
                    "resolved surface 0x{:X} -> taskbar hwnd=0x{hwnd:X} ({cls_str})",
                    s.handle
                ));
            } else if !s.reported_unknown_hwnd {
                s.reported_unknown_hwnd = true;
                tap_log(&format!(
                    "surface 0x{:X}: taskbar HWND not resolved yet",
                    s.handle
                ));
            }
        }

        let tb_count = *total_taskbars.get_or_insert_with(count_explorer_taskbar_windows);
        let desired_op = resolve_target_opacity(s.taskbar_hwnd, s.kind, &wanted, tb_count);
        if apply_single_surface(shared, &diag, &vts, &mut s, desired_op) {
            keep_alive.push(s);
        } else {
            any_lost = true;
        }
    }

    if let Ok(mut guard) = shared.state.lock() {
        for s in keep_alive {
            guard.surfaces.insert(s.handle, s);
        }
        if any_lost {
            guard.surface_lost = true;
        }
    }
}

// ============================================================================
// Dedicated Watcher Session Thread (Off-`SetSite`, Blind-Mode Tolerant)
// ============================================================================

fn run_tap_session(shared: Arc<TapShared>) {
    let _com = ComThreadGuard::init_mta();
    let pid = unsafe { GetCurrentProcessId() };

    let (vts2_opt, watcher_cb_opt) = match shared.state.lock() {
        Ok(guard) => (
            guard.vts2.as_ref().map(|c| c.0.clone()),
            guard.watcher_cb.as_ref().map(|c| c.0.clone()),
        ),
        Err(_) => return,
    };
    let (Some(vts2), Some(watcher_cb)) = (vts2_opt, watcher_cb_opt) else {
        return;
    };
    let Ok(vts_base) = vts2.cast::<IVisualTreeService>() else {
        return;
    };

    let advise_hr = unsafe { vts_base.AdviseVisualTreeChange(watcher_cb.as_raw()) };
    WALK_COUNT.fetch_add(1, Ordering::AcqRel);
    tap_log(&format!(
        "session: AdviseVisualTreeChange -> hr=0x{:08X}",
        advise_hr.0 as u32
    ));

    let ready_ev = create_named_event(&format!("{TAP_READY_EVENT_PREFIX}{pid}"), true);
    let build_ev = current_module_build_tag(G_MODULE.load(Ordering::Acquire) as *mut c_void)
        .and_then(|tag| create_named_event(&format!("{TAP_BUILD_EVENT_PREFIX}{tag}.{pid}"), true));

    let mut blind = advise_hr.is_err();
    if blind {
        let found = shared.state.lock().map(|g| g.surfaces.len()).unwrap_or(0);
        if found == 0 {
            return;
        }
        tap_log(&format!(
            "session: blind-mode active with {found} taskbar background surface(s)"
        ));
    }

    let watching_ev = create_named_event(&format!("{TAP_WATCHING_EVENT_PREFIX}{pid}"), true);
    let cleared_ev = create_named_event(&format!("{TAP_CLEARED_EVENT_PREFIX}{pid}"), false);

    let mut tick: u64 = 0;
    loop {
        if retire_requested() {
            retire_session(&shared, &vts_base, &watcher_cb);
            drop(cleared_ev);
            drop(watching_ev);
            drop(build_ev);
            drop(ready_ev);
            return;
        }

        let (lost, known_count) = shared
            .state
            .lock()
            .map(|mut g| {
                let l = g.surface_lost;
                g.surface_lost = false;
                (l, g.surfaces.len())
            })
            .unwrap_or((false, 0));

        if blind && (lost || (known_count == 0 && tick.is_multiple_of(20))) {
            let hr = unsafe { vts_base.AdviseVisualTreeChange(watcher_cb.as_raw()) };
            blind = hr.is_err();
            let found = shared.state.lock().map(|g| g.surfaces.len()).unwrap_or(0);
            tap_log(&format!(
                "session: blind re-walk AdviseVisualTreeChange -> hr=0x{:08X} found={found}",
                hr.0 as u32
            ));
        }

        let wanted = read_wanted_targets();
        let any_hidden = global_registry()
            .lock()
            .map(|g| !g.hidden.is_empty())
            .unwrap_or(false);

        if let Some(ev) = cleared_ev.as_ref() {
            unsafe {
                if any_hidden {
                    let _ = SetEvent(ev.0);
                } else {
                    let _ = ResetEvent(ev.0);
                }
            }
        }

        let (changed, pumps) = match shared.state.lock() {
            Ok(mut guard) => {
                let changed = guard.wanted != wanted;
                guard.wanted = wanted.clone();
                let should_dispatch =
                    changed || ((!wanted.is_empty() || any_hidden) && tick.is_multiple_of(4));
                let pumps = if should_dispatch {
                    guard.pumps.values().copied().collect::<Vec<isize>>()
                } else {
                    Vec::new()
                };
                (changed, pumps)
            }
            Err(_) => (false, Vec::new()),
        };

        for pump in pumps {
            unsafe {
                let _ = PostMessageW(pump as *mut c_void, WM_TAP_SYNC, 0, 0);
            }
        }
        if changed {
            tap_log(&format!(
                "session: wanted targets changed -> {} taskbar(s) ({known_count} surfaces tracked)",
                wanted.len()
            ));
        }

        tick = tick.wrapping_add(1);
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn retire_session(
    shared: &TapShared,
    vts_base: &IVisualTreeService,
    watcher_cb: &IVisualTreeServiceCallback,
) {
    let pumps = match shared.state.lock() {
        Ok(mut guard) => {
            guard.wanted.clear();
            guard.pumps.values().copied().collect::<Vec<isize>>()
        }
        Err(_) => Vec::new(),
    };
    for pump in &pumps {
        let mut res: usize = 0;
        unsafe {
            let _ = SendMessageTimeoutW(
                *pump as *mut c_void,
                WM_TAP_SYNC,
                0,
                0,
                SMTO_ABORTIFHUNG_VAL,
                2_000,
                &mut res,
            );
        }
    }
    if let Ok(mut reg) = global_registry().lock() {
        reg.owner.retain(|_, owner| *owner != shared.owner_id);
    }
    let hr = unsafe { vts_base.UnadviseVisualTreeChange(watcher_cb.as_raw()) };
    tap_log(&format!(
        "session: retired cleanly (UnadviseVisualTreeChange hr=0x{:08X})",
        hr.0 as u32
    ));
}

// ============================================================================
// COM Class Factory, Visual Tree Watcher & Site Entry Point
// ============================================================================

#[implement(IClassFactory)]
struct TapClassFactory;

impl TapClassFactory {
    fn new() -> Self {
        inc_dll_objects();
        Self
    }
}

impl Drop for TapClassFactory {
    fn drop(&mut self) {
        dec_dll_objects();
    }
}

impl IClassFactory_Impl for TapClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        let res = catch_unwind(AssertUnwindSafe(|| unsafe {
            if ppvobject.is_null() {
                return Err(windows_core::Error::from(E_POINTER));
            }
            *ppvobject = core::ptr::null_mut();
            if riid.is_null() {
                return Err(windows_core::Error::from(E_INVALIDARG));
            }
            if punkouter.is_some() {
                return Err(windows_core::Error::from(CLASS_E_NOAGGREGATION));
            }
            let site: IObjectWithSite = TapObjectWithSite::new().into();
            let hr = site.query(riid, ppvobject);
            if hr.is_ok() {
                Ok(())
            } else {
                *ppvobject = core::ptr::null_mut();
                Err(windows_core::Error::from(hr))
            }
        }));
        res.unwrap_or_else(|_| Err(windows_core::Error::from(E_FAIL)))
    }

    fn LockServer(&self, flock: BOOL) -> windows_core::Result<()> {
        let _ = catch_unwind(|| {
            if flock.as_bool() {
                inc_dll_objects();
            } else {
                dec_dll_objects();
            }
        });
        Ok(())
    }
}

#[implement(IVisualTreeServiceCallback, IVisualTreeServiceCallback2)]
struct TapVisualTreeWatcher {
    shared: Arc<TapShared>,
}

impl TapVisualTreeWatcher {
    fn new(shared: Arc<TapShared>) -> Self {
        inc_dll_objects();
        Self { shared }
    }
}

impl Drop for TapVisualTreeWatcher {
    fn drop(&mut self) {
        dec_dll_objects();
    }
}

impl IVisualTreeServiceCallback_Impl for TapVisualTreeWatcher_Impl {
    unsafe fn OnVisualTreeChange(
        &self,
        relation: ParentChildRelation,
        element: VisualElement,
        mutation_type: VisualMutationType,
    ) -> HRESULT {
        let _ = catch_unwind(AssertUnwindSafe(|| match mutation_type {
            VisualMutationType::Add => {
                let elem_type = unsafe { element.r#type.to_string_lossy() };
                let elem_name = unsafe { element.name.to_string_lossy() };

                let (newly_matched, vts_opt, log_entry) = {
                    let Ok(mut guard) = self.shared.state.lock() else {
                        return;
                    };
                    let mut log_entry = None;
                    if is_interesting_node(&elem_type, &elem_name)
                        && guard.logged_nodes.len() < MAX_DIAGNOSTIC_NODE_LOGS
                        && guard
                            .logged_nodes
                            .insert((elem_type.clone(), elem_name.clone()))
                    {
                        log_entry = Some((
                            guard.logged_nodes.len(),
                            element.handle,
                            relation.parent,
                            elem_type.clone(),
                            elem_name.clone(),
                        ));
                    }
                    let matched = guard.tracker.on_add(
                        relation.parent,
                        element.handle,
                        elem_type.clone(),
                        elem_name.clone(),
                    );
                    let vts = guard.vts2.as_ref().map(|c| c.0.clone());
                    (matched, vts, log_entry)
                };

                if let Some((idx, h, parent, ty, name)) = log_entry {
                    tap_log(&format!(
                        "node[{idx}/{MAX_DIAGNOSTIC_NODE_LOGS}]: handle=0x{h:X} parent=0x{parent:X} type={ty:?} name={name:?}"
                    ));
                }

                if newly_matched.is_empty() {
                    return;
                }
                let Some(vts) = vts_opt else {
                    return;
                };

                let tid = unsafe { GetCurrentThreadId() };
                ensure_pump_for_current_thread(&self.shared);
                let mut registered_any = false;

                for (h, kind) in newly_matched {
                    // Claim exclusive ownership across connections so two connections never fight.
                    let claimed = global_registry()
                        .lock()
                        .map(|mut reg| {
                            if let Some(&existing) = reg.owner.get(&h)
                                && existing != self.shared.owner_id
                            {
                                return false;
                            }
                            reg.owner.insert(h, self.shared.owner_id);
                            true
                        })
                        .unwrap_or(false);
                    if !claimed {
                        continue;
                    }

                    let Some(opacity_idx) = find_opacity_property_index(&vts, h) else {
                        tap_log(&format!("matched surface 0x{h:X} but no Opacity property"));
                        continue;
                    };

                    if let Ok(mut guard) = self.shared.state.lock() {
                        guard.surfaces.insert(
                            h,
                            SurfaceState {
                                handle: h,
                                kind,
                                thread_id: tid,
                                opacity_idx,
                                value_type: String::new(),
                                cached_double_key: None,
                                cached_double_handle: 0,
                                keep_double: None,
                                taskbar_hwnd: None,
                                reported_unknown_hwnd: false,
                                last_failed_hr: S_OK,
                            },
                        );
                    }
                    SAW_TASKBAR.store(true, Ordering::Release);
                    registered_any = true;
                    tap_log(&format!(
                        "discovered taskbar surface handle=0x{h:X} kind={kind:?} opacity_idx={opacity_idx}"
                    ));
                }

                if registered_any {
                    apply_on_current_thread(&self.shared);
                }
            }
            VisualMutationType::Remove => {
                if let Ok(mut guard) = self.shared.state.lock() {
                    guard.tracker.on_remove(element.handle);
                    guard.surfaces.remove(&element.handle);
                }
                if let Ok(mut reg) = global_registry().lock()
                    && reg.owner.get(&element.handle) == Some(&self.shared.owner_id)
                {
                    reg.owner.remove(&element.handle);
                }
            }
        }));
        S_OK
    }
}

impl IVisualTreeServiceCallback2_Impl for TapVisualTreeWatcher_Impl {
    unsafe fn OnElementStateChanged(
        &self,
        _element: InstanceHandle,
        _element_state: VisualElementState,
        _context: PCWSTR,
    ) -> HRESULT {
        S_OK
    }
}

#[implement(IObjectWithSite)]
struct TapObjectWithSite {
    site_unk: Mutex<Option<SendCom<IUnknown>>>,
    shared: Arc<TapShared>,
}

impl TapObjectWithSite {
    fn new() -> Self {
        inc_dll_objects();
        Self {
            site_unk: Mutex::new(None),
            shared: TapShared::new(),
        }
    }
}

impl Drop for TapObjectWithSite {
    fn drop(&mut self) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(mut guard) = self.site_unk.lock() {
                *guard = None;
            }
        }));
        dec_dll_objects();
    }
}

impl IObjectWithSite_Impl for TapObjectWithSite_Impl {
    fn SetSite(&self, punksite: Ref<'_, IUnknown>) -> windows_core::Result<()> {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let Some(site_unk) = punksite.as_ref() else {
                if let Ok(mut guard) = self.site_unk.lock() {
                    *guard = None;
                }
                return Ok(());
            };

            if let Ok(mut guard) = self.site_unk.lock() {
                *guard = Some(SendCom(site_unk.clone()));
            }

            let diag: IXamlDiagnostics = site_unk.cast()?;
            let vts2: IVisualTreeService2 = site_unk.cast()?;
            let watcher_cb: IVisualTreeServiceCallback =
                TapVisualTreeWatcher::new(Arc::clone(&self.shared)).into();

            {
                let Ok(mut guard) = self.shared.state.lock() else {
                    return Err(windows_core::Error::from(E_FAIL));
                };
                guard.diag = Some(SendCom(diag));
                guard.vts2 = Some(SendCom(vts2));
                guard.watcher_cb = Some(SendCom(watcher_cb));
            }

            // CRITICAL: Call `AdviseVisualTreeChange` OFF `SetSite` (on our own watcher thread)
            // so `SetSite` returns immediately and never hangs Explorer's XAML diagnostics init!
            let shared_thread = Arc::clone(&self.shared);
            inc_dll_objects();
            let spawn_res = std::thread::Builder::new()
                .name("sora-tap-session".to_string())
                .spawn(move || {
                    let _ = catch_unwind(AssertUnwindSafe(|| run_tap_session(shared_thread)));
                    dec_dll_objects();
                });
            if let Err(err) = spawn_res {
                dec_dll_objects();
                tap_log(&format!("SetSite: failed to spawn sora-tap-session: {err}"));
                return Err(windows_core::Error::from(E_FAIL));
            }
            Ok(())
        }));
        res.unwrap_or_else(|_| Err(windows_core::Error::from(E_FAIL)))
    }

    fn GetSite(&self, riid: *const GUID, ppvsite: *mut *mut c_void) -> windows_core::Result<()> {
        let res = catch_unwind(AssertUnwindSafe(|| unsafe {
            if ppvsite.is_null() {
                return Err(windows_core::Error::from(E_POINTER));
            }
            *ppvsite = core::ptr::null_mut();
            if riid.is_null() {
                return Err(windows_core::Error::from(E_INVALIDARG));
            }
            let site = self
                .site_unk
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|c| c.0.clone()));
            let Some(site) = site else {
                return Err(windows_core::Error::from(E_NOINTERFACE));
            };
            let hr = site.query(riid, ppvsite);
            if hr.is_ok() {
                Ok(())
            } else {
                *ppvsite = core::ptr::null_mut();
                Err(windows_core::Error::from(hr))
            }
        }));
        res.unwrap_or_else(|_| Err(windows_core::Error::from(E_FAIL)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::IAgileObject;

    #[test]
    fn com_objects_implement_iagileobject_without_git() {
        let site: IObjectWithSite = TapObjectWithSite::new().into();
        assert!(site.cast::<IAgileObject>().is_ok());

        let watcher: IVisualTreeServiceCallback =
            TapVisualTreeWatcher::new(TapShared::new()).into();
        assert!(watcher.cast::<IAgileObject>().is_ok());
    }

    #[test]
    fn interesting_node_filter_captures_taskbar_and_xaml_source() {
        assert!(is_interesting_node("Taskbar.TaskbarFrame", ""));
        assert!(is_interesting_node("Taskbar.TaskbarBackground", ""));
        assert!(is_interesting_node(
            "Windows.UI.Xaml.Hosting.DesktopWindowXamlSource",
            ""
        ));
        assert!(is_interesting_node(
            "Windows.UI.Xaml.Shapes.Rectangle",
            "BackgroundFill"
        ));
        assert!(!is_interesting_node(
            "Windows.UI.Xaml.Controls.TextBlock",
            "Clock"
        ));
    }

    #[test]
    fn read_wanted_targets_returns_empty_when_daemon_mapping_absent() {
        assert!(read_wanted_targets_from("Local\\SoraAura.TaskbarClear.TestAbsent.v1").is_empty());
    }
}
