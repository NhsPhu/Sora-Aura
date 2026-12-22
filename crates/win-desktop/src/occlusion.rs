use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use rwe_core::{
    AppRule, AppRuleCondition, MonitorIdMode, MonitorInfo, PauseAction, PauseReason,
    PerformanceRules, ProcessSummary,
};
use serde::{Deserialize, Serialize};
use tracing::trace;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
    QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GA_ROOT, GWL_EXSTYLE, GetAncestor,
    GetClassNameW, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed,
    LWA_ALPHA, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
};
use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
use windows_core::{BOOL, PWSTR};

use crate::host::PhysicalRect;
use crate::monitors::enumerate_monitors;
use crate::power::PowerSnapshot;

/// Minimum fraction of `rcMonitor` covered to classify a window as fullscreen (`architecture.md` §4.4).
pub const FULLSCREEN_COVERAGE_THRESHOLD: f64 = 0.98;
/// Minimum fraction of `rcWork` covered to classify a window as maximized/occluding (`architecture.md` §4.4).
pub const MAXIMIZED_COVERAGE_THRESHOLD: f64 = 0.95;

/// Rust projection of Win32 `QUERY_USER_NOTIFICATION_STATE` (`SHQueryUserNotificationState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserNotificationState {
    #[default]
    AcceptsNotifications,
    NotPresent,
    Busy,
    RunningD3dFullScreen,
    PresentationMode,
    QuietTime,
    App,
    Unknown,
}

impl UserNotificationState {
    /// Returns `true` when Windows reports exclusive D3D fullscreen, presentation mode, or busy state.
    pub const fn is_fullscreen_or_busy(self) -> bool {
        matches!(
            self,
            Self::RunningD3dFullScreen | Self::Busy | Self::PresentationMode
        )
    }
}

/// Visible top-level desktop window sampled top-to-bottom in Z-order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopWindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    /// Normalized lowercase executable basename (e.g. `"cs2.exe"`), or `None` when `OpenProcess`
    /// returns `ERROR_ACCESS_DENIED` on elevated/anti-cheat games.
    pub process_name: Option<String>,
    pub window_title: String,
    pub class_name: String,
    /// Visible bounds from `DWMWA_EXTENDED_FRAME_BOUNDS` (fallback `GetWindowRect`).
    pub rect: PhysicalRect,
    /// Target monitor key if already resolved; `None` falls back to geometric monitor overlap.
    pub monitor_key: Option<String>,
    pub is_focused: bool,
    pub is_maximized: bool,
    pub is_playing_audio: bool,
    /// Top-to-bottom Z-order rank (`0` = topmost).
    pub z_order: usize,
}

/// Deterministic pause/playback decision computed for a single monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorPauseDecision {
    pub monitor_key: String,
    pub action: PauseAction,
    pub reason: PauseReason,
    pub triggering_process: Option<String>,
    /// Populated when a matching [`AppRule`] specifies [`PauseAction::LoadProfile`].
    pub load_profile_id: Option<String>,
    /// True when an enabled per-app [`AppRule`] explicitly dictated this decision.
    pub overridden_by_app_rule: bool,
}

impl MonitorPauseDecision {
    fn running(monitor_key: &str) -> Self {
        Self {
            monitor_key: monitor_key.to_string(),
            action: PauseAction::KeepRunning,
            reason: PauseReason::None,
            triggering_process: None,
            load_profile_id: None,
            overridden_by_app_rule: false,
        }
    }
}

/// Computes the exact pixel intersection area of two rectangles using `i64` arithmetic so
/// negative virtual-desktop coordinates never overflow.
pub fn rect_intersection_area(a: PhysicalRect, b: PhysicalRect) -> u64 {
    let ax0 = a.x as i64;
    let ay0 = a.y as i64;
    let ax1 = ax0 + a.width as i64;
    let ay1 = ay0 + a.height as i64;

    let bx0 = b.x as i64;
    let by0 = b.y as i64;
    let bx1 = bx0 + b.width as i64;
    let by1 = by0 + b.height as i64;

    let x0 = ax0.max(bx0);
    let y0 = ay0.max(by0);
    let x1 = ax1.min(bx1);
    let y1 = ay1.min(by1);

    if x1 > x0 && y1 > y0 {
        ((x1 - x0) * (y1 - y0)) as u64
    } else {
        0
    }
}

/// Computes the fraction `[0.0, 1.0]` of `target` covered by `window`.
pub fn coverage_ratio(window: PhysicalRect, target: PhysicalRect) -> f64 {
    let target_area = (target.width as u64).saturating_mul(target.height as u64);
    if target_area == 0 {
        return 0.0;
    }
    rect_intersection_area(window, target) as f64 / target_area as f64
}

fn monitor_full_rect(mon: &MonitorInfo) -> PhysicalRect {
    PhysicalRect {
        x: mon.x,
        y: mon.y,
        width: mon.width,
        height: mon.height,
    }
}

fn monitor_work_rect(mon: &MonitorInfo) -> PhysicalRect {
    PhysicalRect {
        x: mon.work_x,
        y: mon.work_y,
        width: mon.work_width,
        height: mon.work_height,
    }
}

/// Resolves which monitor owns a window primarily (largest overlap area > 0).
pub fn resolve_primary_monitor_key(
    rect: PhysicalRect,
    monitors: &[MonitorInfo],
) -> Option<String> {
    monitors
        .iter()
        .map(|m| (m, rect_intersection_area(rect, monitor_full_rect(m))))
        .filter(|(_, area)| *area > 0)
        .max_by_key(|(_, area)| *area)
        .map(|(m, _)| m.monitor_key.clone())
}

fn window_applies_to_monitor(
    win: &DesktopWindowInfo,
    mon: &MonitorInfo,
    primary_key: Option<&str>,
) -> bool {
    if let Some(explicit) = win.monitor_key.as_deref() {
        if explicit == mon.monitor_key {
            return true;
        }
        // Also catch windows intentionally spanning across multiple monitors.
        return coverage_ratio(win.rect, monitor_work_rect(mon)) >= MAXIMIZED_COVERAGE_THRESHOLD;
    }
    if primary_key == Some(mon.monitor_key.as_str()) {
        return true;
    }
    coverage_ratio(win.rect, monitor_work_rect(mon)) >= MAXIMIZED_COVERAGE_THRESHOLD
}

/// Evaluates deterministic per-monitor pause/playback state following exact `architecture.md` §4.4
/// precedence:
///
/// 1. Manual Pause (`Pause`, `PauseReason::Manual`)
/// 2. Sleep / Lock / Display Off (`rules.on_sleep_or_lock`, `PauseReason::SleepOrLock`)
/// 3. RDP Session (`rules.pause_on_rdp` -> `Pause`, `PauseReason::RdpSession`)
/// 4. Per-App `.exe` rules (enabled rules ALWAYS override global rules, including `KeepRunning`)
/// 5. Global rules (strongest action wins: `StopFreeMemory > Pause > Mute > KeepRunning`):
///    Battery Saver / Battery > Fullscreen (`>= 98% rcMonitor`) > Maximized (`IsZoomed` or
///    `>= 95% rcWork`) > Focused > Audio
/// 6. Respects `rules.per_monitor_pause` (independent per monitor when `true`; strongest global
///    state propagated across monitors when `false`).
pub fn evaluate_pause_state(
    monitors: &[MonitorInfo],
    windows: &[DesktopWindowInfo],
    power: &PowerSnapshot,
    rules: &PerformanceRules,
    app_rules: &[AppRule],
    manual_paused: bool,
) -> HashMap<String, MonitorPauseDecision> {
    evaluate_pause_state_with_quns(
        monitors,
        windows,
        power,
        rules,
        app_rules,
        manual_paused,
        UserNotificationState::AcceptsNotifications,
    )
}

/// Extended variant of [`evaluate_pause_state`] that also incorporates Windows
/// `SHQueryUserNotificationState()` (`QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_BUSY | QUNS_PRESENTATION_MODE`).
pub fn evaluate_pause_state_with_quns(
    monitors: &[MonitorInfo],
    windows: &[DesktopWindowInfo],
    power: &PowerSnapshot,
    rules: &PerformanceRules,
    app_rules: &[AppRule],
    manual_paused: bool,
    quns: UserNotificationState,
) -> HashMap<String, MonitorPauseDecision> {
    let mut decisions: HashMap<String, MonitorPauseDecision> = HashMap::with_capacity(monitors.len());
    if monitors.is_empty() {
        return decisions;
    }

    // Precedence 1: Manual Pause
    if manual_paused {
        for mon in monitors {
            decisions.insert(
                mon.monitor_key.clone(),
                MonitorPauseDecision {
                    monitor_key: mon.monitor_key.clone(),
                    action: PauseAction::Pause,
                    reason: PauseReason::Manual,
                    triggering_process: None,
                    load_profile_id: None,
                    overridden_by_app_rule: false,
                },
            );
        }
        return decisions;
    }

    // Precedence 2: Sleep / Lock / Display Off
    if power.is_sleep_or_locked() {
        let action = rules.on_sleep_or_lock;
        let reason = if action == PauseAction::KeepRunning {
            PauseReason::None
        } else {
            PauseReason::SleepOrLock
        };
        for mon in monitors {
            decisions.insert(
                mon.monitor_key.clone(),
                MonitorPauseDecision {
                    monitor_key: mon.monitor_key.clone(),
                    action,
                    reason,
                    triggering_process: None,
                    load_profile_id: None,
                    overridden_by_app_rule: false,
                },
            );
        }
        return decisions;
    }

    // Precedence 3: RDP Session
    if power.is_rdp && rules.pause_on_rdp {
        for mon in monitors {
            decisions.insert(
                mon.monitor_key.clone(),
                MonitorPauseDecision {
                    monitor_key: mon.monitor_key.clone(),
                    action: PauseAction::Pause,
                    reason: PauseReason::RdpSession,
                    triggering_process: None,
                    load_profile_id: None,
                    overridden_by_app_rule: false,
                },
            );
        }
        return decisions;
    }

    // Order windows strictly top-to-bottom by Z-order so topmost triggering process wins deterministically.
    // Ignore Sora Aura's own executables even if synthetic windows are passed into `evaluate_pause_state`.
    let mut ordered_windows: Vec<&DesktopWindowInfo> = windows
        .iter()
        .filter(|w| !w.process_name.as_deref().is_some_and(is_ignored_process_name))
        .collect();
    ordered_windows.sort_by_key(|w| w.z_order);

    let primary_keys: Vec<Option<String>> = ordered_windows
        .iter()
        .map(|w| {
            w.monitor_key
                .clone()
                .or_else(|| resolve_primary_monitor_key(w.rect, monitors))
        })
        .collect();

    let enabled_app_rules: Vec<&AppRule> = app_rules.iter().filter(|r| r.enabled).collect();

    // Track per-monitor app-rule overrides and windows explicitly governed by an AppRule.
    let mut app_overrides: HashMap<String, MonitorPauseDecision> = HashMap::new();
    let mut exempt_window_indices: HashSet<usize> = HashSet::new();
    let mut any_keep_running_app_rule = false;

    // Precedence 4: Per-App Rules (enabled rules always override global rules)
    for (w_idx, win) in ordered_windows.iter().enumerate() {
        let Some(proc_name) = win.process_name.as_deref() else {
            continue;
        };

        for mon in monitors {
            if !window_applies_to_monitor(win, mon, primary_keys[w_idx].as_deref()) {
                continue;
            }
            let mon_rect = monitor_full_rect(mon);
            let work_rect = monitor_work_rect(mon);
            let is_fullscreen = coverage_ratio(win.rect, mon_rect) >= FULLSCREEN_COVERAGE_THRESHOLD;
            let is_maximized =
                win.is_maximized || coverage_ratio(win.rect, work_rect) >= MAXIMIZED_COVERAGE_THRESHOLD;

            for rule in &enabled_app_rules {
                if !proc_name.eq_ignore_ascii_case(&rule.process_name) {
                    continue;
                }
                let matched = match rule.condition {
                    AppRuleCondition::Running => true,
                    AppRuleCondition::Focused => win.is_focused,
                    AppRuleCondition::Maximized => is_maximized,
                    AppRuleCondition::Fullscreen => is_fullscreen,
                    AppRuleCondition::PlayingAudio => win.is_playing_audio,
                };
                if !matched {
                    continue;
                }

                exempt_window_indices.insert(w_idx);
                if rule.action == PauseAction::KeepRunning {
                    any_keep_running_app_rule = true;
                }

                let candidate = MonitorPauseDecision {
                    monitor_key: mon.monitor_key.clone(),
                    action: rule.action,
                    reason: if rule.action == PauseAction::KeepRunning {
                        PauseReason::None
                    } else {
                        PauseReason::AppRule
                    },
                    triggering_process: Some(proc_name.to_ascii_lowercase()),
                    load_profile_id: if rule.action == PauseAction::LoadProfile {
                        rule.target_profile_id.clone()
                    } else {
                        None
                    },
                    overridden_by_app_rule: true,
                };

                // For `Running` / `PlayingAudio` rules with a restrictive action (Pause/Stop/Mute/LoadProfile),
                // apply across all monitors; otherwise apply to the monitor hosting the window.
                let apply_globally = matches!(
                    rule.condition,
                    AppRuleCondition::Running | AppRuleCondition::PlayingAudio
                ) && rule.action != PauseAction::KeepRunning;

                if apply_globally {
                    for target_mon in monitors {
                        let mut c = candidate.clone();
                        c.monitor_key = target_mon.monitor_key.clone();
                        insert_stronger_app_override(&mut app_overrides, c);
                    }
                } else {
                    insert_stronger_app_override(&mut app_overrides, candidate);
                }
            }
        }

        // Also match global `Running` / `PlayingAudio` rules even if a process window sits off-screen
        // or had no overlapping monitor rectangle.
        for rule in &enabled_app_rules {
            if !proc_name.eq_ignore_ascii_case(&rule.process_name) {
                continue;
            }
            let global_match = match rule.condition {
                AppRuleCondition::Running => true,
                AppRuleCondition::PlayingAudio => win.is_playing_audio,
                _ => false,
            };
            if global_match && rule.action != PauseAction::KeepRunning {
                exempt_window_indices.insert(w_idx);
                for target_mon in monitors {
                    let candidate = MonitorPauseDecision {
                        monitor_key: target_mon.monitor_key.clone(),
                        action: rule.action,
                        reason: PauseReason::AppRule,
                        triggering_process: Some(proc_name.to_ascii_lowercase()),
                        load_profile_id: if rule.action == PauseAction::LoadProfile {
                            rule.target_profile_id.clone()
                        } else {
                            None
                        },
                        overridden_by_app_rule: true,
                    };
                    insert_stronger_app_override(&mut app_overrides, candidate);
                }
            }
        }
    }

    // Precedence 5: Global Rules per monitor (skipping monitors overridden by a Per-App Rule)
    for mon in monitors {
        if let Some(app_decision) = app_overrides.get(&mon.monitor_key) {
            decisions.insert(mon.monitor_key.clone(), app_decision.clone());
            continue;
        }

        let mon_rect = monitor_full_rect(mon);
        let work_rect = monitor_work_rect(mon);

        let mut best = MonitorPauseDecision::running(&mon.monitor_key);

        // 5a. Battery Saver / Battery
        if power.battery_saver {
            consider_global_candidate(
                &mut best,
                rules.on_battery,
                PauseReason::BatterySaver,
                None,
            );
        } else if power.on_battery {
            consider_global_candidate(&mut best, rules.on_battery, PauseReason::Battery, None);
        }

        // 5b. Full-Z-order per-monitor window occlusion
        let mut saw_fullscreen = false;
        let mut fullscreen_proc: Option<String> = None;
        let mut saw_maximized = false;
        let mut maximized_proc: Option<String> = None;
        let mut saw_focused = false;
        let mut focused_proc: Option<String> = None;
        let mut saw_audio = false;
        let mut audio_proc: Option<String> = None;

        for (w_idx, win) in ordered_windows.iter().enumerate() {
            if exempt_window_indices.contains(&w_idx) {
                continue;
            }
            if !window_applies_to_monitor(win, mon, primary_keys[w_idx].as_deref()) {
                continue;
            }

            if !saw_fullscreen
                && coverage_ratio(win.rect, mon_rect) >= FULLSCREEN_COVERAGE_THRESHOLD
            {
                saw_fullscreen = true;
                fullscreen_proc = win.process_name.clone();
            }

            if !saw_maximized
                && (win.is_maximized
                    || coverage_ratio(win.rect, work_rect) >= MAXIMIZED_COVERAGE_THRESHOLD)
            {
                saw_maximized = true;
                maximized_proc = win.process_name.clone();
            }

            if !saw_focused && win.is_focused {
                saw_focused = true;
                focused_proc = win.process_name.clone();
            }

            if !saw_audio && win.is_playing_audio {
                saw_audio = true;
                audio_proc = win.process_name.clone();
            }
        }

        if saw_fullscreen {
            consider_global_candidate(
                &mut best,
                rules.on_other_app_fullscreen,
                PauseReason::OtherAppFullscreen,
                fullscreen_proc,
            );
        } else if quns.is_fullscreen_or_busy() && !any_keep_running_app_rule {
            consider_global_candidate(
                &mut best,
                rules.on_other_app_fullscreen,
                PauseReason::OtherAppFullscreen,
                None,
            );
        }

        if saw_maximized {
            consider_global_candidate(
                &mut best,
                rules.on_other_app_maximized,
                PauseReason::OtherAppMaximized,
                maximized_proc,
            );
        }

        if saw_focused {
            consider_global_candidate(
                &mut best,
                rules.on_other_app_focused,
                PauseReason::OtherAppFocused,
                focused_proc,
            );
        }

        if saw_audio {
            consider_global_candidate(
                &mut best,
                rules.on_other_app_audio,
                PauseReason::OtherAppAudio,
                audio_proc,
            );
        }

        decisions.insert(mon.monitor_key.clone(), best);
    }

    // Precedence 6: If per_monitor_pause == false, strongest pause/stop/mute across any monitor
    // applies to all monitors that aren't explicitly kept running by an AppRule.
    if !rules.per_monitor_pause {
        let strongest = monitors
            .iter()
            .filter_map(|m| decisions.get(&m.monitor_key))
            .max_by_key(|d| d.action.strength())
            .cloned();

        if let Some(strongest) = strongest
            && strongest.action.strength() > PauseAction::KeepRunning.strength()
        {
            for mon in monitors {
                if let Some(entry) = decisions.get_mut(&mon.monitor_key) {
                    if entry.overridden_by_app_rule && entry.action == PauseAction::KeepRunning {
                        continue;
                    }
                    if strongest.action.strength() > entry.action.strength() {
                        entry.action = strongest.action;
                        entry.reason = strongest.reason;
                        entry.triggering_process = strongest.triggering_process.clone();
                        entry.load_profile_id = strongest.load_profile_id.clone();
                    }
                }
            }
        }
    }

    decisions
}

fn insert_stronger_app_override(
    map: &mut HashMap<String, MonitorPauseDecision>,
    candidate: MonitorPauseDecision,
) {
    match map.get(&candidate.monitor_key) {
        Some(existing) if existing.action.strength() >= candidate.action.strength() => {}
        _ => {
            map.insert(candidate.monitor_key.clone(), candidate);
        }
    }
}

fn consider_global_candidate(
    best: &mut MonitorPauseDecision,
    action: PauseAction,
    reason: PauseReason,
    triggering_process: Option<String>,
) {
    if action.strength() > best.action.strength() {
        best.action = action;
        best.reason = if action == PauseAction::KeepRunning {
            PauseReason::None
        } else {
            reason
        };
        best.triggering_process = if action == PauseAction::KeepRunning {
            None
        } else {
            triggering_process
        };
    }
}

// ============================================================================
// Live Win32 Samplers & Event-Driven WinEvent Hook
// ============================================================================

/// Queries Windows shell user notification state via `SHQueryUserNotificationState()`.
pub fn query_user_notification_state() -> UserNotificationState {
    match unsafe { SHQueryUserNotificationState() } {
        Ok(state) if state == QUNS_ACCEPTS_NOTIFICATIONS => {
            UserNotificationState::AcceptsNotifications
        }
        Ok(state) if state == QUNS_NOT_PRESENT => UserNotificationState::NotPresent,
        Ok(state) if state == QUNS_BUSY => UserNotificationState::Busy,
        Ok(state) if state == QUNS_RUNNING_D3D_FULL_SCREEN => {
            UserNotificationState::RunningD3dFullScreen
        }
        Ok(state) if state == QUNS_PRESENTATION_MODE => UserNotificationState::PresentationMode,
        Ok(state) if state == QUNS_QUIET_TIME => UserNotificationState::QuietTime,
        Ok(state) if state == QUNS_APP => UserNotificationState::App,
        _ => UserNotificationState::Unknown,
    }
}

struct EnumWindowsState<'a> {
    monitors: &'a [MonitorInfo],
    foreground_hwnd: HWND,
    self_pid: u32,
    windows: Vec<DesktopWindowInfo>,
}

/// Enumerates all qualifying visible, non-cloaked top-level desktop windows in top-to-bottom
/// Z-order. Uses `DWMWA_CLOAKED` + `DWMWA_EXTENDED_FRAME_BOUNDS` and gracefully preserves windows
/// whose `OpenProcess` fails with `ERROR_ACCESS_DENIED` (elevated / kernel anti-cheat games).
pub fn sample_desktop_windows(monitors: &[MonitorInfo]) -> Vec<DesktopWindowInfo> {
    let mut state = EnumWindowsState {
        monitors,
        foreground_hwnd: unsafe { GetForegroundWindow() },
        self_pid: unsafe { GetCurrentProcessId() },
        windows: Vec::with_capacity(32),
    };

    unsafe {
        let _ = EnumWindows(
            Some(sample_window_proc),
            LPARAM(&mut state as *mut EnumWindowsState<'_> as isize),
        );
    }

    state.windows
}

unsafe extern "system" fn sample_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state_ptr = lparam.0 as *mut EnumWindowsState<'_>;
    if state_ptr.is_null() {
        return BOOL(0);
    }
    let state = unsafe { &mut *state_ptr };

    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == state.self_pid {
            return BOOL(1);
        }

        // Skip cloaked UWP background / other-virtual-desktop windows.
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        // Skip tool windows and completely transparent layered overlays.
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        if (ex_style & WS_EX_LAYERED.0) != 0 {
            let mut alpha: u8 = 255;
            let mut flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha == 0
            {
                return BOOL(1);
            }
        }

        let class_name = read_window_class(hwnd);
        if is_ignored_shell_class(&class_name) {
            return BOOL(1);
        }

        // Prefer DWMWA_EXTENDED_FRAME_BOUNDS (no invisible Win10/11 drop-shadow border).
        let mut raw_rect = RECT::default();
        let got_dwm_rect = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut raw_rect as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !got_dwm_rect && GetWindowRect(hwnd, &mut raw_rect).is_err() {
            return BOOL(1);
        }

        let width = (raw_rect.right - raw_rect.left).max(0) as u32;
        let height = (raw_rect.bottom - raw_rect.top).max(0) as u32;
        // Skip zero-area and tiny hidden parking/tooltip helper windows (e.g. 14x14 Winit target, 22x22 tray tooltips).
        if width < 64 || height < 64 {
            return BOOL(1);
        }

        let rect = PhysicalRect {
            x: raw_rect.left,
            y: raw_rect.top,
            width,
            height,
        };

        // Gracefully continue with `process_name = None` when anti-cheat / elevated processes
        // deny `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`.
        let process_name = query_process_basename(pid);
        if process_name
            .as_deref()
            .is_some_and(|p| is_ignored_process_name(p) || is_ignored_shell_host_process(p))
        {
            return BOOL(1);
        }
        let window_title = read_window_title(hwnd);
        let monitor_key = resolve_primary_monitor_key(rect, state.monitors);
        let is_focused = hwnd == state.foreground_hwnd;
        let is_maximized = IsZoomed(hwnd).as_bool();
        let z_order = state.windows.len();

        state.windows.push(DesktopWindowInfo {
            hwnd: hwnd.0 as isize,
            pid,
            process_name,
            window_title,
            class_name,
            rect,
            monitor_key,
            is_focused,
            is_maximized,
            is_playing_audio: false,
            z_order,
        });
    }

    BOOL(1)
}

/// Returns `true` for Windows shell windows and Sora Aura's own overlay/widget classes
/// so they never trigger fullscreen/maximized/focused wallpaper pause rules.
pub fn is_ignored_shell_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "TaskListThumbnailWnd"
            | "Shell_InputSwitchTopLevelWindow"
            | "ControlCenterWindow"
            | "Windows.UI.Composition.DesktopWindowContentBridge"
            | "SoraAuraRenderSurface"
            | "SoraAuraTaskbarWidget"
            | "SoraAuraDesktopWidget"
            | "SoraAuraTrayMenu"
            | "RweDesktopRenderSurface"
            | "RweMonitorIdentifyOverlay"
            | "RweTaskbarWidgetOverlay"
            | "RweDesktopWidget"
    )
}

/// Returns `true` for Windows 11 shell flyout / IME experience hosts whose full-screen
/// transparent `CoreWindow` containers should never trigger user-app occlusion or taskbar rules.
pub fn is_ignored_shell_host_process(process_name: &str) -> bool {
    process_name.eq_ignore_ascii_case("startmenuexperiencehost.exe")
        || process_name.eq_ignore_ascii_case("searchhost.exe")
        || process_name.eq_ignore_ascii_case("searchapp.exe")
        || process_name.eq_ignore_ascii_case("shellexperiencehost.exe")
        || process_name.eq_ignore_ascii_case("textinputhost.exe")
        || process_name.eq_ignore_ascii_case("lockapp.exe")
}

/// Returns `true` for Sora Aura's own executables (`SoraAura.exe` / `SoraAuraDaemon.exe`
/// and legacy `wallpaper-ui.exe` / `wallpaper-daemon.exe`) so opening, focusing, or maximizing
/// the UI never pauses or stops the desktop wallpaper.
pub fn is_ignored_process_name(process_name: &str) -> bool {
    process_name.eq_ignore_ascii_case("soraaura.exe")
        || process_name.eq_ignore_ascii_case("soraauradaemon.exe")
        || process_name.eq_ignore_ascii_case("wallpaper-ui.exe")
        || process_name.eq_ignore_ascii_case("wallpaper-daemon.exe")
}

fn read_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn read_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn query_process_basename(pid: u32) -> Option<String> {
    unsafe {
        let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(err) => {
                trace!(
                    pid,
                    code = err.code().0,
                    "OpenProcess denied (elevated/anti-cheat); continuing occlusion check without exe name"
                );
                return None;
            }
        };

        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);

        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let name = Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&full);
        if name.is_empty() {
            None
        } else {
            Some(name.to_ascii_lowercase())
        }
    }
}

/// Enumerates visible user desktop processes (`.exe` basename + window title + occlusion flags)
/// for the `S05` Per-App Rules process picker (`architecture.md` §5.4).
pub fn list_running_processes() -> Vec<ProcessSummary> {
    let monitors = enumerate_monitors(MonitorIdMode::DevicePath).unwrap_or_default();
    let windows = sample_desktop_windows(&monitors);
    summarize_running_processes(&monitors, &windows)
}

/// Pure deduplicating helper turning sampled windows into sorted [`ProcessSummary`] entries.
pub fn summarize_running_processes(
    monitors: &[MonitorInfo],
    windows: &[DesktopWindowInfo],
) -> Vec<ProcessSummary> {
    let mon_map: HashMap<&str, &MonitorInfo> = monitors
        .iter()
        .map(|m| (m.monitor_key.as_str(), m))
        .collect();

    let mut by_key: BTreeMap<(String, u32), ProcessSummary> = BTreeMap::new();
    for win in windows {
        let Some(proc_name) = win.process_name.as_deref() else {
            continue;
        };
        let norm_name = proc_name.to_ascii_lowercase();
        let (is_fullscreen, is_maximized) = win
            .monitor_key
            .as_deref()
            .and_then(|k| mon_map.get(k).copied())
            .map(|mon| {
                let fs = coverage_ratio(win.rect, monitor_full_rect(mon))
                    >= FULLSCREEN_COVERAGE_THRESHOLD;
                let max = win.is_maximized
                    || coverage_ratio(win.rect, monitor_work_rect(mon))
                        >= MAXIMIZED_COVERAGE_THRESHOLD;
                (fs, max)
            })
            .unwrap_or((false, win.is_maximized));

        by_key
            .entry((norm_name.clone(), win.pid))
            .and_modify(|existing| {
                if existing.window_title.is_empty() && !win.window_title.is_empty() {
                    existing.window_title = win.window_title.clone();
                }
                existing.is_fullscreen |= is_fullscreen;
                existing.is_maximized |= is_maximized;
            })
            .or_insert_with(|| ProcessSummary {
                pid: win.pid,
                process_name: norm_name,
                window_title: win.window_title.clone(),
                is_fullscreen,
                is_maximized,
            });
    }

    by_key.into_values().collect()
}

// ============================================================================
// Event-Driven WinEvent Hook & Stateful OcclusionEngine Wrapper
// ============================================================================

static WINEVENT_DIRTY: AtomicBool = AtomicBool::new(true);
static WINEVENT_LOCATION_DIRTY: AtomicBool = AtomicBool::new(false);
static SELF_PID: OnceLock<u32> = OnceLock::new();

/// Returns `true` when `EVENT_OBJECT_LOCATIONCHANGE` for `class_name` is desktop shell or
/// daemon-surface churn that must not re-arm `WINEVENT_DIRTY` (note: `EVENT_SYSTEM_FOREGROUND`
/// on `Progman`/`WorkerW` is intentionally NOT ignored so `Win+D` still triggers Z-order healing).
pub(crate) fn should_ignore_win_event_location_change(class_name: &str) -> bool {
    class_name.eq_ignore_ascii_case("WorkerW")
        || class_name.eq_ignore_ascii_case("Progman")
        || class_name.eq_ignore_ascii_case("SoraAuraRenderSurface")
        || class_name.eq_ignore_ascii_case("SoraAuraTaskbarWidget")
        || class_name.eq_ignore_ascii_case("SoraAuraDesktopWidget")
        || class_name.eq_ignore_ascii_case("SoraAuraTrayMenu")
        || class_name.eq_ignore_ascii_case("RweDesktopRenderSurface")
        || class_name.eq_ignore_ascii_case("RweMonitorIdentifyOverlay")
        || class_name.eq_ignore_ascii_case("RweTaskbarWidgetOverlay")
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if hwnd.0.is_null() {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if id_object != OBJID_WINDOW.0 {
            return;
        }
        // Ignore child subwindows (Chromium/Electron compositor sub-surfaces, scrollbars, controls)
        // because occlusion & taskbar rules only inspect root top-level windows.
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        if !root.0.is_null() && root != hwnd {
            return;
        }
    }

    // Ignore events originating from our own daemon PID (e.g. `SetWindowPos` on
    // `RweDesktopRenderSurface`) so self-placement can NEVER trigger a self-feedback loop.
    let self_pid = *SELF_PID.get_or_init(|| unsafe { GetCurrentProcessId() });
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != 0 && pid == self_pid {
        return;
    }

    // Ignore `WorkerW` / `Progman` / shell helper location-change spam, while preserving
    // `EVENT_SYSTEM_FOREGROUND` on `Progman`/`WorkerW` so `Win+D` still heals immediately.
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        let class_name = read_window_class(hwnd);
        if should_ignore_win_event_location_change(&class_name) || is_ignored_shell_class(&class_name) {
            return;
        }
        WINEVENT_LOCATION_DIRTY.store(true, Ordering::Release);
        return;
    }

    WINEVENT_DIRTY.store(true, Ordering::Release);
}

/// RAII guard for out-of-context Win32 `SetWinEventHook` subscriptions driving zero-poll occlusion
/// evaluation (`architecture.md` §4.4).
#[derive(Debug, Default)]
pub struct WinEventHookGuard {
    hooks: Vec<isize>,
}

impl WinEventHookGuard {
    /// Installs `WINEVENT_OUTOFCONTEXT` hooks for foreground, move/size end, top-level window
    /// location changes, and minimize/restore transitions on the calling Win32 message-loop thread.
    pub fn install() -> Self {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        ];

        let mut hooks = Vec::with_capacity(ranges.len());
        for (min_ev, max_ev) in ranges {
            let h = unsafe {
                SetWinEventHook(
                    min_ev,
                    max_ev,
                    None,
                    Some(win_event_callback),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if !h.0.is_null() {
                hooks.push(h.0 as isize);
            }
        }
        WINEVENT_DIRTY.store(true, Ordering::Release);
        Self { hooks }
    }

    /// Returns `true` (and clears both flags) if any subscribed desktop window event occurred.
    pub fn take_dirty(&self) -> bool {
        let urgent = WINEVENT_DIRTY.swap(false, Ordering::AcqRel);
        let loc = WINEVENT_LOCATION_DIRTY.swap(false, Ordering::AcqRel);
        urgent || loc
    }

    /// Returns `(urgent_dirty, location_only_dirty)` without clearing `location_only_dirty`
    /// unless `consume_location` is `true` (allows throttling continuous move/animation bursts).
    pub fn take_dirty_split(&self, consume_location: bool) -> (bool, bool) {
        let urgent = WINEVENT_DIRTY.swap(false, Ordering::AcqRel);
        let loc = if urgent || consume_location {
            WINEVENT_LOCATION_DIRTY.swap(false, Ordering::AcqRel)
        } else {
            false
        };
        (urgent, loc)
    }

    /// Manually marks occlusion state dirty (e.g. after settings or power change).
    pub fn mark_dirty(&self) {
        WINEVENT_DIRTY.store(true, Ordering::Release);
    }

    /// Number of successfully registered Win32 hooks.
    pub fn active_hook_count(&self) -> usize {
        self.hooks.len()
    }
}

impl Drop for WinEventHookGuard {
    fn drop(&mut self) {
        for raw in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(raw as *mut c_void));
            }
        }
    }
}

/// High-level stateful occlusion engine combining live Win32 window sampling,
/// `SHQueryUserNotificationState`, optional `SetWinEventHook` dirty notifications, and
/// [`evaluate_pause_state_with_quns`].
#[derive(Debug, Default)]
pub struct OcclusionEngine {
    hooks: Option<WinEventHookGuard>,
}

impl OcclusionEngine {
    /// Creates an engine without installing WinEvent hooks (safe in headless tests).
    pub fn new() -> Self {
        Self { hooks: None }
    }

    /// Creates an engine and installs `SetWinEventHook(WINEVENT_OUTOFCONTEXT)` on the calling
    /// message-pump thread.
    pub fn with_win_event_hooks() -> Self {
        Self {
            hooks: Some(WinEventHookGuard::install()),
        }
    }

    /// Returns `true` if a WinEvent hook fired since the last check (always `true` when hooks
    /// are not installed).
    pub fn take_dirty(&self) -> bool {
        self.hooks.as_ref().map(|h| h.take_dirty()).unwrap_or(true)
    }

    /// Returns `(urgent_dirty, location_dirty)` allowing the daemon loop to evaluate foreground,
    /// maximize, and minimize transitions immediately (`0 ms`) while throttling continuous
    /// `EVENT_OBJECT_LOCATIONCHANGE` bursts.
    pub fn take_dirty_split(&self, consume_location: bool) -> (bool, bool) {
        self.hooks
            .as_ref()
            .map(|h| h.take_dirty_split(consume_location))
            .unwrap_or((true, false))
    }

    /// Samples live desktop windows & user notification state and evaluates per-monitor decisions.
    pub fn sample_and_evaluate(
        &self,
        monitors: &[MonitorInfo],
        power: &PowerSnapshot,
        rules: &PerformanceRules,
        app_rules: &[AppRule],
        manual_paused: bool,
    ) -> HashMap<String, MonitorPauseDecision> {
        let (_, _, decisions) = self.sample_windows_and_evaluate(
            monitors,
            power,
            rules,
            app_rules,
            manual_paused,
        );
        decisions
    }

    /// Samples live desktop windows & user notification state, evaluates per-monitor decisions,
    /// and returns the sampled windows + QUNS so callers (such as `TaskbarStyler` and
    /// `TaskbarWidgetOverlay`) can reuse them without duplicate `EnumWindows` passes.
    pub fn sample_windows_and_evaluate(
        &self,
        monitors: &[MonitorInfo],
        power: &PowerSnapshot,
        rules: &PerformanceRules,
        app_rules: &[AppRule],
        manual_paused: bool,
    ) -> (
        Vec<DesktopWindowInfo>,
        UserNotificationState,
        HashMap<String, MonitorPauseDecision>,
    ) {
        let windows = sample_desktop_windows(monitors);
        let quns = query_user_notification_state();
        let decisions = evaluate_pause_state_with_quns(
            monitors,
            &windows,
            power,
            rules,
            app_rules,
            manual_paused,
            quns,
        );
        (windows, quns, decisions)
    }
}
