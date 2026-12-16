use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{COLORREF, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
    FindWindowExW, FindWindowW, GW_HWNDNEXT, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetParent,
    GetWindow, GetWindowLongPtrW, HTTRANSPARENT, HWND_BOTTOM, HWND_DESKTOP, HWND_TOP, IsWindow,
    IsWindowVisible,
    LWA_ALPHA, MA_NOACTIVATE, RegisterClassExW, SMTO_NORMAL, SW_HIDE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageTimeoutW,
    SetLayeredWindowAttributes, SetParent,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST,
    WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};
use windows_core::{BOOL, PCWSTR, s, w};

/// Minimum Windows 11 24H2 OS build number introducing raised-desktop `Progman` composition.
pub const WIN11_24H2_BUILD: u32 = 26100;

/// Undocumented Explorer desktop split / raised-desktop trigger message (`0x052C`).
const WM_SPAWN_WORKERW: u32 = 0x052C;

/// Registered Win32 window class name for desktop render surface child HWNDs.
pub const RENDER_SURFACE_CLASS_NAME: &str = "SoraAuraRenderSurface";

/// Frozen desktop attachment strategy (`architecture.md` §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachStrategy {
    /// Windows 11 24H2+ (Build >= 26100 or `Progman` with `WS_EX_NOREDIRECTIONBITMAP`).
    Win11RaisedDesktopProgmanChild,
    /// Legacy Windows 10 & Windows 11 <= 23H2 top-level `WorkerW`.
    LegacyTopLevelWorkerW,
    /// Headless mock host for unit tests and non-interactive CI.
    MockHeadless,
}

impl AttachStrategy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Win11RaisedDesktopProgmanChild => "win11_raised_desktop_progman_child",
            Self::LegacyTopLevelWorkerW => "legacy_top_level_workerw",
            Self::MockHeadless => "mock_headless",
        }
    }
}

/// Physical pixel rectangle in virtual desktop coordinates (`architecture.md` §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl From<&rwe_core::MonitorInfo> for PhysicalRect {
    fn from(info: &rwe_core::MonitorInfo) -> Self {
        Self {
            x: info.x,
            y: info.y,
            width: info.width,
            height: info.height,
        }
    }
}

/// Opaque surface handle returned by [`DesktopHost::create_monitor_surface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SurfaceHandle {
    /// Monotonic unique surface identifier within the host.
    pub id: u64,
    /// Native Win32 `HWND` cast to `isize` (`0` for [`MockDesktopHost`]).
    pub hwnd: isize,
}

/// Errors produced by desktop host attachment and surface management.
#[derive(Debug, Error)]
pub enum DesktopError {
    #[error("Windows Explorer shell (Progman/WorkerW) is not ready")]
    ShellNotReady,

    #[error("Win32 API call `{context}` failed (code {code})")]
    Win32Error { context: &'static str, code: i32 },

    #[error("Surface handle {0} does not exist")]
    SurfaceNotFound(u64),

    #[error("Invalid physical rectangle: {0:?}")]
    InvalidRect(PhysicalRect),

    #[error("Unsupported environment: {0}")]
    UnsupportedEnvironment(String),
}

/// Frozen cross-crate trait for attaching wallpaper render surfaces behind Windows desktop icons
/// (`architecture.md` §8.1).
pub trait DesktopHost: Send {
    fn attach_strategy(&self) -> AttachStrategy;
    fn create_monitor_surface(
        &mut self,
        monitor_key: &str,
        rect: PhysicalRect,
    ) -> Result<SurfaceHandle, DesktopError>;
    fn update_surface_rect(
        &mut self,
        handle: SurfaceHandle,
        rect: PhysicalRect,
    ) -> Result<(), DesktopError>;
    /// Verifies surface Z-order relative to `SHELLDLL_DefView`; returns `true` if re-attached/healed.
    fn verify_and_heal_zorder(&mut self) -> Result<bool, DesktopError>;
    fn destroy_surface(&mut self, handle: SurfaceHandle) -> Result<(), DesktopError>;
    fn detach_all(&mut self) -> Result<(), DesktopError>;
}

/// Detected desktop shell capabilities used to select the attachment branch cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopCapabilities {
    pub os_build: u32,
    pub progman_has_noredirectionbitmap: bool,
    pub has_progman_child_defview: bool,
    pub has_legacy_workerw: bool,
}

/// Pure, deterministic strategy selector implementing `architecture.md` §4.1.
///
/// Selects Branch A (`Win11RaisedDesktopProgmanChild`) when `Progman` carries
/// `WS_EX_NOREDIRECTIONBITMAP` OR `os_build >= 26100` and `SHELLDLL_DefView` is a child
/// of `Progman`. Otherwise selects Branch B (`LegacyTopLevelWorkerW`) if a top-level
/// `WorkerW` behind `SHELLDLL_DefView` exists.
pub fn select_attach_strategy(caps: DesktopCapabilities) -> Result<AttachStrategy, DesktopError> {
    let is_raised_desktop =
        caps.progman_has_noredirectionbitmap || caps.os_build >= WIN11_24H2_BUILD;
    if is_raised_desktop && caps.has_progman_child_defview {
        Ok(AttachStrategy::Win11RaisedDesktopProgmanChild)
    } else if caps.has_legacy_workerw {
        Ok(AttachStrategy::LegacyTopLevelWorkerW)
    } else {
        Err(DesktopError::ShellNotReady)
    }
}

/// Translates a virtual-desktop [`PhysicalRect`] (potentially with negative `x`/`y` coordinates
/// when a secondary monitor sits left/above primary `(0, 0)`) into parent client coordinates.
pub fn virtual_to_parent_client_rect(
    rect: PhysicalRect,
    parent_origin: (i32, i32),
) -> PhysicalRect {
    PhysicalRect {
        x: rect.x.saturating_sub(parent_origin.0),
        y: rect.y.saturating_sub(parent_origin.1),
        width: rect.width,
        height: rect.height,
    }
}

/// Pure representation of a child window inside Windows 11 raised-desktop `Progman`, ordered
/// top-to-bottom in Z-order, used to verify and regression-test multi-monitor Z-order invariants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgmanChildNode {
    pub hwnd: isize,
    pub class_name: String,
}

/// Pure Windows 11 raised-desktop Z-order invariant check: returns `true` iff `target_hwnd`
/// sits strictly below `defview_hwnd` (`SHELLDLL_DefView`) and strictly above every sibling
/// `"WorkerW"` child of `Progman`.
pub fn is_progman_surface_zorder_healthy(
    children_top_to_bottom: &[ProgmanChildNode],
    defview_hwnd: isize,
    target_hwnd: isize,
) -> bool {
    if defview_hwnd == 0 || target_hwnd == 0 {
        return false;
    }
    let Some(defview_idx) = children_top_to_bottom
        .iter()
        .position(|node| node.hwnd == defview_hwnd)
    else {
        return false;
    };
    for node in &children_top_to_bottom[defview_idx + 1..] {
        if node.hwnd == target_hwnd {
            return true;
        }
        if node.class_name.eq_ignore_ascii_case("WorkerW") {
            return false;
        }
    }
    false
}

/// Pure model of `Win32Host`'s multi-monitor placement rule for `Win11RaisedDesktopProgmanChild`:
/// places `surface_hwnd` immediately below `defview_hwnd`, and (when `push_workerw_bottom` is
/// `true`) moves every sibling `"WorkerW"` to `HWND_BOTTOM` so no sibling monitor surface is
/// ever buried underneath `"WorkerW"`.
pub fn apply_progman_surface_placement(
    children_top_to_bottom: &mut Vec<ProgmanChildNode>,
    defview_hwnd: isize,
    surface_hwnd: isize,
    push_workerw_bottom: bool,
) {
    if let Some(surface_idx) = children_top_to_bottom
        .iter()
        .position(|node| node.hwnd == surface_hwnd)
    {
        let surface_node = children_top_to_bottom.remove(surface_idx);
        let insert_idx = children_top_to_bottom
            .iter()
            .position(|node| node.hwnd == defview_hwnd)
            .map(|idx| idx + 1)
            .unwrap_or(0);
        children_top_to_bottom.insert(insert_idx, surface_node);
    }

    if push_workerw_bottom {
        push_progman_workerws_to_bottom_model(children_top_to_bottom);
    }
}

/// Pure model of `SetWindowPos(workerw, Some(HWND_BOTTOM), ...)`: moves every sibling `"WorkerW"`
/// to the end (bottom) of `Progman`'s child Z-order list while preserving relative order among
/// all other children (`SHELLDLL_DefView` and all monitor render surfaces).
pub fn push_progman_workerws_to_bottom_model(children_top_to_bottom: &mut Vec<ProgmanChildNode>) {
    let mut workerws = Vec::new();
    children_top_to_bottom.retain(|node| {
        if node.class_name.eq_ignore_ascii_case("WorkerW") {
            workerws.push(node.clone());
            false
        } else {
            true
        }
    });
    children_top_to_bottom.extend(workerws);
}

#[repr(C)]
#[allow(non_snake_case)]
struct RtlOsVersionInfoW {
    dwOSVersionInfoSize: u32,
    dwMajorVersion: u32,
    dwMinorVersion: u32,
    dwBuildNumber: u32,
    dwPlatformId: u32,
    szCSDVersion: [u16; 128],
}

/// Queries the true Windows OS build number via `ntdll!RtlGetVersion` (unaffected by manifest lies).
/// Returns `0` if `RtlGetVersion` cannot be queried.
pub fn query_os_build_number() -> u32 {
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else {
            return 0;
        };
        let Some(proc) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
            return 0;
        };
        let rtl_get_version: unsafe extern "system" fn(*mut RtlOsVersionInfoW) -> i32 =
            core::mem::transmute(proc);
        let mut info = RtlOsVersionInfoW {
            dwOSVersionInfoSize: size_of::<RtlOsVersionInfoW>() as u32,
            dwMajorVersion: 0,
            dwMinorVersion: 0,
            dwBuildNumber: 0,
            dwPlatformId: 0,
            szCSDVersion: [0; 128],
        };
        if rtl_get_version(&mut info) == 0 {
            info.dwBuildNumber
        } else {
            0
        }
    }
}

/// Tracked surface metadata inside [`MockDesktopHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockSurface {
    pub handle: SurfaceHandle,
    pub monitor_key: String,
    pub rect: PhysicalRect,
}

/// Headless in-memory implementation of [`DesktopHost`] for unit tests and CI.
#[derive(Debug, Default)]
pub struct MockDesktopHost {
    next_id: u64,
    surfaces: BTreeMap<u64, MockSurface>,
    zorder_needs_heal: bool,
    heal_count: u64,
}

impl MockDesktopHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Simulates a `Win+D` or Explorer shell refresh burying render surfaces.
    pub fn simulate_zorder_buried(&mut self) {
        self.zorder_needs_heal = true;
    }

    pub fn heal_count(&self) -> u64 {
        self.heal_count
    }

    pub fn surfaces(&self) -> &BTreeMap<u64, MockSurface> {
        &self.surfaces
    }
}

impl DesktopHost for MockDesktopHost {
    fn attach_strategy(&self) -> AttachStrategy {
        AttachStrategy::MockHeadless
    }

    fn create_monitor_surface(
        &mut self,
        monitor_key: &str,
        rect: PhysicalRect,
    ) -> Result<SurfaceHandle, DesktopError> {
        if rect.width == 0 || rect.height == 0 {
            return Err(DesktopError::InvalidRect(rect));
        }
        self.next_id += 1;
        let handle = SurfaceHandle {
            id: self.next_id,
            hwnd: 0,
        };
        self.surfaces.insert(
            handle.id,
            MockSurface {
                handle,
                monitor_key: monitor_key.to_string(),
                rect,
            },
        );
        Ok(handle)
    }

    fn update_surface_rect(
        &mut self,
        handle: SurfaceHandle,
        rect: PhysicalRect,
    ) -> Result<(), DesktopError> {
        if rect.width == 0 || rect.height == 0 {
            return Err(DesktopError::InvalidRect(rect));
        }
        let surface = self
            .surfaces
            .get_mut(&handle.id)
            .ok_or(DesktopError::SurfaceNotFound(handle.id))?;
        surface.rect = rect;
        Ok(())
    }

    fn verify_and_heal_zorder(&mut self) -> Result<bool, DesktopError> {
        if self.zorder_needs_heal {
            self.zorder_needs_heal = false;
            self.heal_count += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn destroy_surface(&mut self, handle: SurfaceHandle) -> Result<(), DesktopError> {
        self.surfaces
            .remove(&handle.id)
            .ok_or(DesktopError::SurfaceNotFound(handle.id))?;
        Ok(())
    }

    fn detach_all(&mut self) -> Result<(), DesktopError> {
        self.surfaces.clear();
        self.zorder_needs_heal = false;
        Ok(())
    }
}

// ============================================================================
// Native Win32Host (Windows 10 & Windows 11 21H2–26H2)
// ============================================================================

#[derive(Debug, Clone)]
struct Win32Surface {
    handle: SurfaceHandle,
    monitor_key: String,
    rect: PhysicalRect,
}

#[derive(Debug, Clone, Copy)]
struct ShellTopology {
    strategy: AttachStrategy,
    os_build: u32,
    progman_hwnd: isize,
    parent_hwnd: isize,
    defview_hwnd: isize,
}

/// Live Windows desktop wallpaper host supporting both Windows 11 24H2/25H2/26H2 raised-desktop
/// `Progman` child layering and Legacy Windows 10/11 `<= 23H2` top-level `WorkerW` attachment.
#[derive(Debug)]
pub struct Win32Host {
    strategy: AttachStrategy,
    os_build: u32,
    progman_hwnd: isize,
    parent_hwnd: isize,
    defview_hwnd: isize,
    next_id: u64,
    surfaces: BTreeMap<u64, Win32Surface>,
}

impl Win32Host {
    /// Probes the active Windows Explorer desktop shell (`Progman` / `SHELLDLL_DefView` / `WorkerW`)
    /// and prepares the capability-branched host without restarting Explorer.
    pub fn attach() -> Result<Self, DesktopError> {
        let topology = probe_desktop_shell()?;
        info!(
            strategy = topology.strategy.as_str(),
            os_build = topology.os_build,
            progman_hwnd = topology.progman_hwnd,
            parent_hwnd = topology.parent_hwnd,
            defview_hwnd = topology.defview_hwnd,
            "Attached Win32Host to desktop shell"
        );
        Ok(Self {
            strategy: topology.strategy,
            os_build: topology.os_build,
            progman_hwnd: topology.progman_hwnd,
            parent_hwnd: topology.parent_hwnd,
            defview_hwnd: topology.defview_hwnd,
            next_id: 0,
            surfaces: BTreeMap::new(),
        })
    }

    /// Detected OS build from `RtlGetVersion`.
    pub fn os_build(&self) -> u32 {
        self.os_build
    }

    /// Native `Progman` HWND cast to `isize`.
    pub fn progman_hwnd(&self) -> isize {
        self.progman_hwnd
    }

    /// Parent HWND (`Progman` for Win11 24H2+, `WorkerW` for Legacy Win10/11 <= 23H2).
    pub fn parent_hwnd(&self) -> isize {
        self.parent_hwnd
    }

    /// `SHELLDLL_DefView` HWND (non-zero when present under `Progman`).
    pub fn defview_hwnd(&self) -> isize {
        self.defview_hwnd
    }

    /// Returns whether a previously created surface HWND is still alive in the OS.
    pub fn is_surface_alive(&self, handle: SurfaceHandle) -> bool {
        if !self.surfaces.contains_key(&handle.id) || handle.hwnd == 0 {
            return false;
        }
        unsafe { IsWindow(Some(hwnd_from_isize(handle.hwnd))).as_bool() }
    }

    /// Returns the number of currently tracked render surfaces.
    pub fn surface_count(&self) -> usize {
        self.surfaces.len()
    }

    fn place_surface_only(
        &self,
        hwnd: HWND,
        rect: PhysicalRect,
    ) -> Result<(i32, i32, i32, i32), DesktopError> {
        let parent = hwnd_from_isize(self.parent_hwnd);
        let (client_x, client_y) = map_virtual_origin_to_parent(rect, parent);
        let width = i32::try_from(rect.width).map_err(|_| DesktopError::InvalidRect(rect))?;
        let height = i32::try_from(rect.height).map_err(|_| DesktopError::InvalidRect(rect))?;

        let insert_after = match self.strategy {
            AttachStrategy::Win11RaisedDesktopProgmanChild => {
                if self.defview_hwnd != 0 {
                    Some(hwnd_from_isize(self.defview_hwnd))
                } else {
                    Some(HWND_TOP)
                }
            }
            AttachStrategy::LegacyTopLevelWorkerW | AttachStrategy::MockHeadless => Some(HWND_TOP),
        };

        unsafe {
            SetWindowPos(
                hwnd,
                insert_after,
                client_x,
                client_y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            )
            .map_err(|e| DesktopError::Win32Error {
                context: "SetWindowPos",
                code: e.code().0,
            })?;
        }

        Ok((client_x, client_y, width, height))
    }

    /// Pushes every sibling child `WorkerW` of `Progman` to `HWND_BOTTOM` so it sits strictly
    /// BELOW all tracked render surfaces simultaneously (1, 2, 3, or N monitors), preventing
    /// multi-monitor Z-order ping-pong.
    fn push_child_workerws_to_bottom(&self) -> isize {
        if self.strategy != AttachStrategy::Win11RaisedDesktopProgmanChild {
            return 0;
        }
        let parent = hwnd_from_isize(self.parent_hwnd);
        let mut child_workerw_raw: isize = 0;

        unsafe {
            // Collect child `WorkerW` siblings inside `Progman` first so mutating Z-order
            // cannot disturb `FindWindowExW` iteration, then push each one to `HWND_BOTTOM`.
            let mut child_workerws = Vec::new();
            let mut search_after: Option<HWND> = None;
            while child_workerws.len() < 16 {
                match FindWindowExW(Some(parent), search_after, w!("WorkerW"), PCWSTR::null()) {
                    Ok(h_child) if !h_child.0.is_null() => {
                        search_after = Some(h_child);
                        child_workerws.push(h_child);
                    }
                    _ => break,
                }
            }
            for h_child_workerw in child_workerws {
                child_workerw_raw = h_child_workerw.0 as isize;
                if let Err(err) = SetWindowPos(
                    h_child_workerw,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                ) {
                    warn!(
                        child_workerw = child_workerw_raw,
                        parent = self.parent_hwnd,
                        error = %err,
                        "Failed to push sibling child WorkerW to HWND_BOTTOM"
                    );
                }
            }
        }

        child_workerw_raw
    }

    fn place_surface_in_parent(&self, hwnd: HWND, rect: PhysicalRect) -> Result<(), DesktopError> {
        let (client_x, client_y, width, height) = self.place_surface_only(hwnd, rect)?;
        let child_workerw_raw = self.push_child_workerws_to_bottom();

        info!(
            hwnd = hwnd.0 as isize,
            parent = self.parent_hwnd,
            defview = self.defview_hwnd,
            child_workerw = child_workerw_raw,
            client_x,
            client_y,
            width,
            height,
            strategy = self.strategy.as_str(),
            "Placed desktop render surface in parent"
        );
        Ok(())
    }

    fn apply_parent_and_styles(&self, hwnd: HWND, rect: PhysicalRect) -> Result<(), DesktopError> {
        self.apply_parent_and_styles_inner(hwnd, rect, true)
    }

    fn apply_parent_and_styles_inner(
        &self,
        hwnd: HWND,
        rect: PhysicalRect,
        push_workerw_bottom: bool,
    ) -> Result<(), DesktopError> {
        let parent = hwnd_from_isize(self.parent_hwnd);
        unsafe {
            if self.strategy == AttachStrategy::Win11RaisedDesktopProgmanChild {
                let pre_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                if (pre_ex & WS_EX_LAYERED.0) == 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (pre_ex | WS_EX_LAYERED.0) as isize);
                }
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).map_err(|e| {
                    DesktopError::Win32Error {
                        context: "SetLayeredWindowAttributes(pre)",
                        code: e.code().0,
                    }
                })?;
            }

            SetParent(hwnd, Some(parent)).map_err(|e| DesktopError::Win32Error {
                context: "SetParent",
                code: e.code().0,
            })?;

            let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let new_style = (cur_style & !WS_POPUP.0) | WS_CHILD.0 | WS_CLIPSIBLINGS.0 | WS_VISIBLE.0;
            SetWindowLongPtrW(hwnd, GWL_STYLE, new_style as isize);

            let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let mut new_ex =
                cur_ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0;
            if self.strategy == AttachStrategy::Win11RaisedDesktopProgmanChild {
                new_ex |= WS_EX_LAYERED.0;
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize);

            if self.strategy == AttachStrategy::Win11RaisedDesktopProgmanChild {
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).map_err(|e| {
                    DesktopError::Win32Error {
                        context: "SetLayeredWindowAttributes(post)",
                        code: e.code().0,
                    }
                })?;
            }
        }

        if push_workerw_bottom {
            self.place_surface_in_parent(hwnd, rect)
        } else {
            let _ = self.place_surface_only(hwnd, rect)?;
            Ok(())
        }
    }

    fn is_zorder_healthy(&self, hwnd: HWND) -> bool {
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                return false;
            }
            let parent_ok = GetParent(hwnd)
                .map(|p| p.0 as isize == self.parent_hwnd)
                .unwrap_or(false);
            if !parent_ok {
                return false;
            }
            match self.strategy {
                AttachStrategy::Win11RaisedDesktopProgmanChild => {
                    if self.defview_hwnd == 0 {
                        return false;
                    }
                    // Walk downward from SHELLDLL_DefView via GW_HWNDNEXT.
                    // Our render HWND must appear below SHELLDLL_DefView and above any child WorkerW.
                    let mut cur = hwnd_from_isize(self.defview_hwnd);
                    while let Ok(next) = GetWindow(cur, GW_HWNDNEXT) {
                        if next.0.is_null() {
                            break;
                        }
                        if next == hwnd {
                            return true;
                        }
                        if window_class_name(next).eq_ignore_ascii_case("WorkerW") {
                            // Encountered bottom WorkerW before our surface -> buried or misplaced.
                            return false;
                        }
                        cur = next;
                    }
                    false
                }
                AttachStrategy::LegacyTopLevelWorkerW | AttachStrategy::MockHeadless => true,
            }
        }
    }
}

impl DesktopHost for Win32Host {
    fn attach_strategy(&self) -> AttachStrategy {
        self.strategy
    }

    fn create_monitor_surface(
        &mut self,
        monitor_key: &str,
        rect: PhysicalRect,
    ) -> Result<SurfaceHandle, DesktopError> {
        if rect.width == 0 || rect.height == 0 {
            return Err(DesktopError::InvalidRect(rect));
        }
        ensure_render_window_class()?;

        let width = i32::try_from(rect.width).map_err(|_| DesktopError::InvalidRect(rect))?;
        let height = i32::try_from(rect.height).map_err(|_| DesktopError::InvalidRect(rect))?;

        let mut ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;
        if self.strategy == AttachStrategy::Win11RaisedDesktopProgmanChild {
            ex_style |= WS_EX_LAYERED;
        }

        let hinstance = current_hinstance();
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("SoraAuraRenderSurface"),
                w!("SoraAuraDesktopSurface"),
                WS_POPUP | WS_CLIPSIBLINGS,
                rect.x,
                rect.y,
                width,
                height,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map_err(|e| DesktopError::Win32Error {
                context: "CreateWindowExW",
                code: e.code().0,
            })?
        };

        if let Err(err) = self.apply_parent_and_styles(hwnd, rect) {
            unsafe {
                let _ = SetParent(hwnd, None);
                let _ = DestroyWindow(hwnd);
            }
            return Err(err);
        }

        self.next_id += 1;
        let handle = SurfaceHandle {
            id: self.next_id,
            hwnd: hwnd.0 as isize,
        };
        info!(
            id = handle.id,
            hwnd = handle.hwnd,
            parent = self.parent_hwnd,
            defview = self.defview_hwnd,
            monitor_key,
            ?rect,
            strategy = self.strategy.as_str(),
            "Created desktop render surface"
        );
        self.surfaces.insert(
            handle.id,
            Win32Surface {
                handle,
                monitor_key: monitor_key.to_string(),
                rect,
            },
        );
        Ok(handle)
    }

    fn update_surface_rect(
        &mut self,
        handle: SurfaceHandle,
        rect: PhysicalRect,
    ) -> Result<(), DesktopError> {
        if rect.width == 0 || rect.height == 0 {
            return Err(DesktopError::InvalidRect(rect));
        }
        let surface_hwnd = self
            .surfaces
            .get(&handle.id)
            .ok_or(DesktopError::SurfaceNotFound(handle.id))?
            .handle
            .hwnd;

        let hwnd = hwnd_from_isize(surface_hwnd);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Err(DesktopError::SurfaceNotFound(handle.id));
        }

        self.place_surface_in_parent(hwnd, rect)?;
        if let Some(surface) = self.surfaces.get_mut(&handle.id) {
            surface.rect = rect;
        }
        Ok(())
    }

    fn verify_and_heal_zorder(&mut self) -> Result<bool, DesktopError> {
        let shell_valid = unsafe {
            let parent_ok =
                self.parent_hwnd != 0 && IsWindow(Some(hwnd_from_isize(self.parent_hwnd))).as_bool();
            let progman_ok = self.progman_hwnd != 0
                && IsWindow(Some(hwnd_from_isize(self.progman_hwnd))).as_bool();
            let defview_ok = match self.strategy {
                AttachStrategy::Win11RaisedDesktopProgmanChild => {
                    self.defview_hwnd != 0
                        && IsWindow(Some(hwnd_from_isize(self.defview_hwnd))).as_bool()
                }
                _ => true,
            };
            parent_ok && progman_ok && defview_ok
        };

        // Fast path: if the shell is intact and EVERY tracked render surface is already alive
        // and healthy in Z-order, return immediately with zero Win32 mutations and zero log spam.
        if shell_valid
            && self.surfaces.values().all(|s| {
                let hwnd = hwnd_from_isize(s.handle.hwnd);
                let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
                alive && self.is_zorder_healthy(hwnd)
            })
        {
            return Ok(false);
        }

        let mut healed = false;

        if !shell_valid {
            warn!("Desktop shell parent/DefView vanished; re-probing Progman/WorkerW");
            let topology = probe_desktop_shell()?;
            self.strategy = topology.strategy;
            self.os_build = topology.os_build;
            self.progman_hwnd = topology.progman_hwnd;
            self.parent_hwnd = topology.parent_hwnd;
            self.defview_hwnd = topology.defview_hwnd;
            healed = true;
        }

        let entries: Vec<(u64, SurfaceHandle, String, PhysicalRect)> = self
            .surfaces
            .values()
            .map(|s| (s.handle.id, s.handle, s.monitor_key.clone(), s.rect))
            .collect();

        let mut dead_ids = Vec::new();
        let mut repositioned_any = false;
        for (id, handle, monitor_key, rect) in entries {
            let hwnd = hwnd_from_isize(handle.hwnd);
            if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                warn!(
                    id,
                    hwnd = handle.hwnd,
                    monitor_key,
                    "Tracked desktop surface HWND vanished after shell reset"
                );
                dead_ids.push(id);
                healed = true;
                continue;
            }
            if !shell_valid || !self.is_zorder_healthy(hwnd) {
                let parent_still_attached = shell_valid
                    && unsafe {
                        GetParent(hwnd)
                            .map(|p| p.0 as isize == self.parent_hwnd)
                            .unwrap_or(false)
                    };
                debug!(
                    id,
                    hwnd = handle.hwnd,
                    monitor_key,
                    parent_still_attached,
                    "Healing desktop render surface Z-order"
                );
                if parent_still_attached {
                    // Parent is already attached; reposition Z-order only without redundant
                    // `SetParent` / `SetWindowLongPtrW` / `SetLayeredWindowAttributes` churn.
                    let _ = self.place_surface_only(hwnd, rect)?;
                } else {
                    self.apply_parent_and_styles_inner(hwnd, rect, false)?;
                }
                repositioned_any = true;
                healed = true;
            }
        }

        // Push every sibling child `WorkerW` of `Progman` to `HWND_BOTTOM` ONCE after healing all
        // unhealthy surfaces so every monitor surface sits strictly above `WorkerW`.
        if repositioned_any || !shell_valid {
            let _ = self.push_child_workerws_to_bottom();
        }

        for id in dead_ids {
            self.surfaces.remove(&id);
        }

        Ok(healed)
    }

    fn destroy_surface(&mut self, handle: SurfaceHandle) -> Result<(), DesktopError> {
        let surface = self
            .surfaces
            .remove(&handle.id)
            .ok_or(DesktopError::SurfaceNotFound(handle.id))?;
        destroy_surface_hwnd(hwnd_from_isize(surface.handle.hwnd));
        Ok(())
    }

    fn detach_all(&mut self) -> Result<(), DesktopError> {
        let surfaces = std::mem::take(&mut self.surfaces);
        for surface in surfaces.into_values() {
            destroy_surface_hwnd(hwnd_from_isize(surface.handle.hwnd));
        }
        Ok(())
    }
}

impl Drop for Win32Host {
    fn drop(&mut self) {
        let _ = self.detach_all();
    }
}

// ============================================================================
// Internal Win32 Shell Probing & Window Helpers
// ============================================================================

fn hwnd_from_isize(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

fn current_hinstance() -> HINSTANCE {
    unsafe {
        GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    }
}

fn destroy_surface_hwnd(hwnd: HWND) {
    unsafe {
        if !hwnd.0.is_null() && IsWindow(Some(hwnd)).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = SetParent(hwnd, None);
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn map_virtual_origin_to_parent(rect: PhysicalRect, parent: HWND) -> (i32, i32) {
    let mut pts = [POINT {
        x: rect.x,
        y: rect.y,
    }];
    unsafe {
        let _ = MapWindowPoints(Some(HWND_DESKTOP), Some(parent), &mut pts);
    }
    (pts[0].x, pts[0].y)
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn probe_desktop_shell() -> Result<ShellTopology, DesktopError> {
    let h_progman = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }
        .map_err(|_| DesktopError::ShellNotReady)?;
    if h_progman.0.is_null() {
        return Err(DesktopError::ShellNotReady);
    }

    // Step 2: Trigger Desktop Split / Raised Desktop (`0x052C`, WPARAM=0x0D, LPARAM=0x01)
    let mut msg_result: usize = 0;
    unsafe {
        let _ = SendMessageTimeoutW(
            h_progman,
            WM_SPAWN_WORKERW,
            WPARAM(0x0D),
            LPARAM(0x01),
            SMTO_NORMAL,
            1000,
            Some(&mut msg_result),
        );
    }

    let mut h_defview = find_progman_defview(h_progman);
    let mut h_legacy_workerw = find_legacy_workerw();

    // Fallback trigger with (0, 0) if neither DefView child nor legacy WorkerW appeared.
    if h_defview.is_none() && h_legacy_workerw.is_none() {
        unsafe {
            let _ = SendMessageTimeoutW(
                h_progman,
                WM_SPAWN_WORKERW,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                1000,
                Some(&mut msg_result),
            );
        }
        h_defview = find_progman_defview(h_progman);
        h_legacy_workerw = find_legacy_workerw();
    }

    let os_build = query_os_build_number();
    let progman_ex = unsafe { GetWindowLongPtrW(h_progman, GWL_EXSTYLE) as u32 };
    let progman_has_noredirectionbitmap = (progman_ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0;

    let strategy = select_attach_strategy(DesktopCapabilities {
        os_build,
        progman_has_noredirectionbitmap,
        has_progman_child_defview: h_defview.is_some(),
        has_legacy_workerw: h_legacy_workerw.is_some(),
    })?;

    let (parent_hwnd, defview_hwnd) = match strategy {
        AttachStrategy::Win11RaisedDesktopProgmanChild => (
            h_progman.0 as isize,
            h_defview.map(|h| h.0 as isize).unwrap_or(0),
        ),
        AttachStrategy::LegacyTopLevelWorkerW => (
            h_legacy_workerw.map(|h| h.0 as isize).unwrap_or(0),
            h_defview.map(|h| h.0 as isize).unwrap_or(0),
        ),
        AttachStrategy::MockHeadless => (0, 0),
    };

    if parent_hwnd == 0 {
        return Err(DesktopError::ShellNotReady);
    }

    Ok(ShellTopology {
        strategy,
        os_build,
        progman_hwnd: h_progman.0 as isize,
        parent_hwnd,
        defview_hwnd,
    })
}

fn find_progman_defview(h_progman: HWND) -> Option<HWND> {
    unsafe {
        FindWindowExW(
            Some(h_progman),
            None,
            w!("SHELLDLL_DefView"),
            PCWSTR::null(),
        )
        .ok()
        .filter(|h| !h.0.is_null())
    }
}

/// Finds the legacy top-level `WorkerW` sibling immediately behind whichever top-level window
/// owns `SHELLDLL_DefView` (Windows 10 & Windows 11 `<= 23H2`).
fn find_legacy_workerw() -> Option<HWND> {
    let mut found: HWND = HWND::default();
    unsafe {
        let _ = EnumWindows(
            Some(enum_workerw_proc),
            LPARAM(&mut found as *mut HWND as isize),
        );
    }
    if found.0.is_null() { None } else { Some(found) }
}

unsafe extern "system" fn enum_workerw_proc(top_hwnd: HWND, lparam: LPARAM) -> BOOL {
    let defview = unsafe {
        FindWindowExW(
            Some(top_hwnd),
            None,
            w!("SHELLDLL_DefView"),
            PCWSTR::null(),
        )
    };
    if let Ok(dv) = defview
        && !dv.0.is_null()
        && let Ok(workerw) =
            unsafe { FindWindowExW(None, Some(top_hwnd), w!("WorkerW"), PCWSTR::null()) }
        && !workerw.0.is_null()
    {
        let out = lparam.0 as *mut HWND;
        if !out.is_null() {
            unsafe {
                *out = workerw;
            }
        }
        return BOOL(0); // Stop enumeration
    }
    BOOL(1)
}

/// Finds the live `SHELLDLL_DefView` handle across both Win11 24H2+ (`Progman` child)
/// and Legacy Win10/11 (`WorkerW` child). Shared with `system::toggle_desktop_icons`.
pub(crate) fn find_shell_defview_hwnd() -> Option<HWND> {
    if let Ok(h_progman) = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }
        && !h_progman.0.is_null()
        && let Some(dv) = find_progman_defview(h_progman)
    {
        return Some(dv);
    }

    let mut found: HWND = HWND::default();
    unsafe {
        let _ = EnumWindows(
            Some(enum_defview_proc),
            LPARAM(&mut found as *mut HWND as isize),
        );
    }
    if found.0.is_null() { None } else { Some(found) }
}

unsafe extern "system" fn enum_defview_proc(top_hwnd: HWND, lparam: LPARAM) -> BOOL {
    if let Ok(dv) = unsafe {
        FindWindowExW(
            Some(top_hwnd),
            None,
            w!("SHELLDLL_DefView"),
            PCWSTR::null(),
        )
    } && !dv.0.is_null()
    {
        let out = lparam.0 as *mut HWND;
        if !out.is_null() {
            unsafe {
                *out = dv;
            }
        }
        return BOOL(0);
    }
    BOOL(1)
}

static RENDER_CLASS_REG: OnceLock<Result<(), i32>> = OnceLock::new();

fn ensure_render_window_class() -> Result<(), DesktopError> {
    let res = *RENDER_CLASS_REG.get_or_init(|| unsafe {
        let hinstance = current_hinstance();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(render_surface_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("SoraAuraRenderSurface"),
            ..Default::default()
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = GetLastError().0 as i32;
            // ERROR_CLASS_ALREADY_EXISTS (1410) is benign if registered earlier.
            if err == 1410 { Ok(()) } else { Err(err) }
        } else {
            Ok(())
        }
    });

    res.map_err(|code| DesktopError::Win32Error {
        context: "RegisterClassExW",
        code,
    })
}

unsafe extern "system" fn render_surface_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
