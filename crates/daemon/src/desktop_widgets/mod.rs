//! Sora Aura 7 Desktop Widgets Suite — Native Direct2D/DirectWrite Host, Rainmeter-Style
//! Desktop Z-Order & Drag/Snap Engine, Per-Monitor Occlusion Sleep, and Widget Manager.

pub mod audio_visualizer;
pub mod canvas;
pub mod clock_calendar;
pub mod clock_editorial;
pub mod countdown_timer;
pub mod declarative;
pub mod hot_reload;
pub mod music;
pub mod network_battery;
pub mod system_monitor;
pub mod theme;
pub mod weather;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use rwe_core::widget_pkg::{WidgetPackageInstallResult, WidgetPackageSummary};
use rwe_core::{
    DaemonTelemetry, DesktopMediaAction, DesktopTimerAction, DesktopWidgetInstanceConfig,
    DesktopWidgetKind, DesktopWidgetsRuntimeStatus, DesktopWidgetsSettings, MonitorInfo,
    MusicTemplate, SystemMetricsSnapshot, TimerMode, TimerWidgetConfig, WeatherCityMatch,
    WeatherWidgetConfig, WidgetSurfaceEffect,
};
use rwe_win_desktop::{
    AudioSpectrumSnapshot, DesktopWindowInfo, PhysicalRect, SmtcMusicProvider, SmtcSnapshot,
    UserNotificationState, WasapiAudioVisualizer, WeatherSnapshot, WinHttpWeatherProvider,
    evaluate_monitor_window_flags,
};
use tracing::{debug, warn};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE,
    GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_ARROW, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SW_HIDE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
    WINDOWPOS, WM_CAPTURECHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_WINDOWPOSCHANGING, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_core::{PCWSTR, w};

use self::canvas::{DesktopD2dCanvas, WidgetDib};
use self::declarative::WidgetDataContext;
use self::hot_reload::{
    WidgetPackageHotReloader, WidgetPackageRegistry, discover_builtin_widgets_dirs,
};
use self::theme::{compute_audio_energy, resolve_widget_palette};

/// Win32 `WM_MOUSELEAVE` (`0x02A3`).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Win32 `MB_ICONASTERISK` (`0x0000_0040`) for `MessageBeep`.
const MB_ICONASTERISK: u32 = 0x0000_0040;
/// Registered Win32 window class name (already ignored in `rwe_win_desktop::occlusion`).
#[allow(dead_code)]
pub const DESKTOP_WIDGET_CLASS_NAME: &str = "SoraAuraDesktopWidget";

windows_core::link!("user32.dll" "system" fn MessageBeep(utype: u32) -> i32);

// ============================================================================
// Pure Unit-Testable Layout, Calendar, Sparkline & Timer State Primitives
// ============================================================================

/// Snaps a widget's top-left physical screen position `(x, y)` of size `(w, h)` to
/// `monitor_work` edges (within `edge_margin_px`, e.g. 16 px) or to a `grid_px` grid (e.g. 12 px),
/// clamping cleanly inside `monitor_work`.
pub fn snap_widget_position(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    monitor_work: PhysicalRect,
    grid_px: i32,
    edge_margin_px: i32,
) -> (i32, i32) {
    let min_x = monitor_work.x;
    let min_y = monitor_work.y;
    let max_x = monitor_work
        .x
        .saturating_add(monitor_work.width as i32)
        .saturating_sub(w.max(1))
        .max(min_x);
    let max_y = monitor_work
        .y
        .saturating_add(monitor_work.height as i32)
        .saturating_sub(h.max(1))
        .max(min_y);

    let cx = x.clamp(min_x, max_x);
    let cy = y.clamp(min_y, max_y);
    let margin = edge_margin_px.max(0);
    let grid = grid_px.max(1);

    let snapped_x = if (cx - min_x).abs() <= margin {
        min_x
    } else if (max_x - cx).abs() <= margin {
        max_x
    } else {
        let rel = cx - min_x;
        let snapped_rel = ((rel + grid / 2).div_euclid(grid)) * grid;
        (min_x + snapped_rel).clamp(min_x, max_x)
    };

    let snapped_y = if (cy - min_y).abs() <= margin {
        min_y
    } else if (max_y - cy).abs() <= margin {
        max_y
    } else {
        let rel = cy - min_y;
        let snapped_rel = ((rel + grid / 2).div_euclid(grid)) * grid;
        (min_y + snapped_rel).clamp(min_y, max_y)
    };

    (snapped_x, snapped_y)
}

/// Single cell in a 6×7 calendar month grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarDayCell {
    pub day: u32,
    pub in_current_month: bool,
}

/// Pure 6×7 calendar month grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarMonthGrid {
    pub year: i32,
    pub month: u32,
    pub cells: [CalendarDayCell; 42],
}

/// Returns `true` if `year` is a Gregorian leap year.
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Returns the number of days in `(year, month)` (`month` in `1..=12`).
pub const fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Adds `delta_months` to `(year, month)` (`month` in `1..=12`).
pub fn add_months_ym(year: i32, month: u32, delta_months: i32) -> (i32, u32) {
    let total = year * 12 + (month.clamp(1, 12) as i32 - 1) + delta_months;
    let new_year = total.div_euclid(12);
    let new_month = (total.rem_euclid(12) + 1) as u32;
    (new_year, new_month)
}

/// Sakamoto's algorithm returning day of week (`0 = Sunday, 1 = Monday, ..., 6 = Saturday`).
const fn weekday_sunday0(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m_idx = (month as usize).saturating_sub(1);
    let w = (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + T[m_idx] + day as i32)
        .rem_euclid(7);
    w as u32
}

/// Builds a 6×7 calendar month grid (leap-year safe) starting on Monday or Sunday.
pub fn build_calendar_month_grid(
    year: i32,
    month: u32,
    week_starts_monday: bool,
) -> CalendarMonthGrid {
    let month = month.clamp(1, 12);
    let first_sun0 = weekday_sunday0(year, month, 1);
    let leading = if week_starts_monday {
        (first_sun0 + 6) % 7
    } else {
        first_sun0
    } as usize;

    let (prev_y, prev_m) = add_months_ym(year, month, -1);
    let prev_days = days_in_month(prev_y, prev_m);
    let cur_days = days_in_month(year, month);

    let mut cells = [CalendarDayCell {
        day: 1,
        in_current_month: false,
    }; 42];

    for (i, cell) in cells.iter_mut().enumerate() {
        if i < leading {
            let day = prev_days - (leading - 1 - i) as u32;
            *cell = CalendarDayCell {
                day,
                in_current_month: false,
            };
        } else {
            let offset = (i - leading) as u32;
            if offset < cur_days {
                *cell = CalendarDayCell {
                    day: offset + 1,
                    in_current_month: true,
                };
            } else {
                *cell = CalendarDayCell {
                    day: offset - cur_days + 1,
                    in_current_month: false,
                };
            }
        }
    }

    CalendarMonthGrid { year, month, cells }
}

/// Fixed-capacity ring buffer for 60-sample CPU/RAM/Network sparklines.
#[derive(Debug, Clone)]
pub struct SparklineHistory<const N: usize> {
    buf: VecDeque<f32>,
}

impl<const N: usize> Default for SparklineHistory<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> SparklineHistory<N> {
    pub fn new() -> Self {
        Self {
            buf: VecDeque::with_capacity(N),
        }
    }

    pub fn push(&mut self, value: f32) {
        let v = if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        };
        if self.buf.len() >= N && N > 0 {
            self.buf.pop_front();
        }
        if N > 0 {
            self.buf.push_back(v);
        }
    }

    pub fn samples(&self) -> Vec<f32> {
        self.buf.iter().copied().collect()
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

/// Pure monotonic Countdown / Pomodoro / Stopwatch state machine.
#[derive(Debug, Clone)]
pub struct TimerRuntimeState {
    mode: TimerMode,
    running: bool,
    finished: bool,
    pomodoro_break: bool,
    countdown_total_secs: u32,
    pomodoro_work_secs: u32,
    pomodoro_break_secs: u32,
    remaining_f64: f64,
    elapsed_f64: f64,
    alert_pulse_secs: f32,
}

impl Default for TimerRuntimeState {
    fn default() -> Self {
        Self::from_config(&TimerWidgetConfig::default())
    }
}

impl TimerRuntimeState {
    pub fn from_config(cfg: &TimerWidgetConfig) -> Self {
        let work = u32::from(cfg.pomodoro_work_mins.clamp(1, 180)) * 60;
        let brk = u32::from(cfg.pomodoro_break_mins.clamp(1, 60)) * 60;
        let cd = cfg.countdown_secs.clamp(10, 86_400);
        let initial = match cfg.mode {
            TimerMode::Countdown => cd,
            TimerMode::Pomodoro => work,
            TimerMode::Stopwatch => 0,
        };
        Self {
            mode: cfg.mode,
            running: false,
            finished: false,
            pomodoro_break: false,
            countdown_total_secs: cd,
            pomodoro_work_secs: work,
            pomodoro_break_secs: brk,
            remaining_f64: f64::from(initial),
            elapsed_f64: 0.0,
            alert_pulse_secs: 0.0,
        }
    }

    pub fn sync_config(&mut self, cfg: &TimerWidgetConfig) {
        let new_work = u32::from(cfg.pomodoro_work_mins.clamp(1, 180)) * 60;
        let new_break = u32::from(cfg.pomodoro_break_mins.clamp(1, 60)) * 60;
        let new_cd = cfg.countdown_secs.clamp(10, 86_400);

        let mode_changed = self.mode != cfg.mode;
        let cd_changed = self.countdown_total_secs != new_cd;
        let pomo_changed = self.pomodoro_work_secs != new_work || self.pomodoro_break_secs != new_break;

        self.pomodoro_work_secs = new_work;
        self.pomodoro_break_secs = new_break;
        self.countdown_total_secs = new_cd;

        if mode_changed {
            self.set_mode(cfg.mode);
        } else if !self.running && (cd_changed || pomo_changed) {
            self.reset();
        }
    }

    pub fn start(&mut self) {
        if self.finished {
            self.reset();
        }
        self.running = true;
    }

    pub fn pause(&mut self) {
        self.running = false;
    }

    pub fn toggle(&mut self) {
        if self.running {
            self.pause();
        } else {
            self.start();
        }
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.finished = false;
        self.alert_pulse_secs = 0.0;
        match self.mode {
            TimerMode::Countdown => {
                self.remaining_f64 = f64::from(self.countdown_total_secs);
            }
            TimerMode::Pomodoro => {
                self.pomodoro_break = false;
                self.remaining_f64 = f64::from(self.pomodoro_work_secs);
            }
            TimerMode::Stopwatch => {
                self.elapsed_f64 = 0.0;
            }
        }
    }

    pub fn set_countdown_secs(&mut self, secs: u32) {
        self.countdown_total_secs = secs.clamp(10, 86_400);
        if self.mode == TimerMode::Countdown {
            self.remaining_f64 = f64::from(self.countdown_total_secs);
            self.finished = false;
            self.alert_pulse_secs = 0.0;
        }
    }

    pub fn add_seconds(&mut self, delta: u32) {
        match self.mode {
            TimerMode::Countdown => {
                let next = (self.remaining_f64.round() as u32)
                    .saturating_add(delta)
                    .min(86_400);
                self.remaining_f64 = f64::from(next);
                self.countdown_total_secs = self.countdown_total_secs.max(next);
                self.finished = false;
                self.alert_pulse_secs = 0.0;
            }
            TimerMode::Pomodoro => {
                let next = (self.remaining_f64.round() as u32)
                    .saturating_add(delta)
                    .min(10_800);
                self.remaining_f64 = f64::from(next);
                self.finished = false;
                self.alert_pulse_secs = 0.0;
            }
            TimerMode::Stopwatch => {
                self.elapsed_f64 += f64::from(delta);
            }
        }
    }

    pub fn set_mode(&mut self, mode: TimerMode) {
        self.mode = mode;
        self.reset();
    }

    /// Advances the timer by `dt_secs`. Returns `true` on the tick when a countdown or Pomodoro
    /// phase finishes (triggering sound alert + Ice Cyan border pulse).
    pub fn tick(&mut self, dt_secs: f64) -> bool {
        let dt = dt_secs.max(0.0);
        if self.alert_pulse_secs > 0.0 {
            self.alert_pulse_secs = (self.alert_pulse_secs - dt as f32).max(0.0);
        }
        if !self.running {
            return false;
        }

        match self.mode {
            TimerMode::Stopwatch => {
                self.elapsed_f64 += dt;
                false
            }
            TimerMode::Countdown => {
                self.remaining_f64 = (self.remaining_f64 - dt).max(0.0);
                if self.remaining_f64 <= 0.001 {
                    self.remaining_f64 = 0.0;
                    self.running = false;
                    self.finished = true;
                    self.alert_pulse_secs = 6.0;
                    true
                } else {
                    false
                }
            }
            TimerMode::Pomodoro => {
                self.remaining_f64 = (self.remaining_f64 - dt).max(0.0);
                if self.remaining_f64 <= 0.001 {
                    // Auto-switch Work <-> Break and pulse alert!
                    self.pomodoro_break = !self.pomodoro_break;
                    self.remaining_f64 = f64::from(if self.pomodoro_break {
                        self.pomodoro_break_secs
                    } else {
                        self.pomodoro_work_secs
                    });
                    self.alert_pulse_secs = 6.0;
                    true
                } else {
                    false
                }
            }
        }
    }

    pub const fn mode(&self) -> TimerMode {
        self.mode
    }

    pub const fn is_running(&self) -> bool {
        self.running
    }

    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    pub const fn is_pomodoro_break(&self) -> bool {
        self.pomodoro_break
    }

    pub fn display_secs(&self) -> u32 {
        match self.mode {
            TimerMode::Stopwatch => self.elapsed_f64.floor().max(0.0) as u32,
            TimerMode::Countdown | TimerMode::Pomodoro => self.remaining_f64.ceil().max(0.0) as u32,
        }
    }

    pub fn progress_ratio(&self) -> f32 {
        match self.mode {
            TimerMode::Countdown => {
                let total = f64::from(self.countdown_total_secs.max(1));
                (self.remaining_f64 / total).clamp(0.0, 1.0) as f32
            }
            TimerMode::Pomodoro => {
                let total = f64::from(
                    if self.pomodoro_break {
                        self.pomodoro_break_secs
                    } else {
                        self.pomodoro_work_secs
                    }
                    .max(1),
                );
                (self.remaining_f64 / total).clamp(0.0, 1.0) as f32
            }
            TimerMode::Stopwatch => ((self.elapsed_f64 % 60.0) / 60.0) as f32,
        }
    }

    pub fn has_alert_pulse(&self) -> bool {
        self.alert_pulse_secs > 0.0
    }

    #[cfg(test)]
    pub fn alert_pulse_alpha(&self) -> f32 {
        if self.alert_pulse_secs <= 0.0 {
            return 0.0;
        }
        // Smooth pulsing sine wave over the 6-second alert window
        ((self.alert_pulse_secs * 4.0).sin().abs() * (self.alert_pulse_secs / 6.0).min(1.0))
            .clamp(0.0, 1.0)
    }

    pub fn alert_pulse_alpha_at(&self, anim_t: f32) -> f32 {
        if self.alert_pulse_secs <= 0.0 {
            return 0.0;
        }
        let fade = (self.alert_pulse_secs / 6.0).min(1.0);
        let wave = 0.5 + 0.5 * (anim_t * 5.0).sin();
        (wave * fade).clamp(0.0, 1.0)
    }
}

// ============================================================================
// Interactive Hit Zones & Events
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetActionKind {
    Media(DesktopMediaAction),
    Timer(DesktopTimerAction),
    TimerAddMinutes(u32),
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarResetMonth,
    WeatherRefresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetHitZone {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub action: WidgetActionKind,
}

impl WidgetHitZone {
    #[inline]
    pub const fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// High-level events emitted by desktop widgets for `DaemonEngine` / `main.rs` to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopWidgetEvent {
    DragCommitted {
        kind: DesktopWidgetKind,
        monitor_key: Option<String>,
        x_px: i32,
        y_px: i32,
    },
    Media(DesktopMediaAction),
    Timer(DesktopTimerAction),
    TimerAddMinutes(u32),
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarResetMonth,
    WeatherRefresh,
}

// ============================================================================
// Win32 Layered Desktop Widget Window (`RweDesktopWidget`)
// ============================================================================

#[derive(Debug)]
struct WidgetWndShared {
    kind: DesktopWidgetKind,
    always_on_top: bool,
    locked: bool,
    zones: Vec<WidgetHitZone>,
    hovered_zone: Option<usize>,
    mouse_inside: bool,
    tracking_leave: bool,
    dragging: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    last_drag_pos: (i32, i32),
    hover_dirty: bool,
    pending_actions: Vec<WidgetActionKind>,
    pending_drag_end: Option<(i32, i32)>,
}

impl WidgetWndShared {
    fn new(kind: DesktopWidgetKind) -> Self {
        Self {
            kind,
            always_on_top: false,
            locked: false,
            zones: Vec::new(),
            hovered_zone: None,
            mouse_inside: false,
            tracking_leave: false,
            dragging: false,
            drag_start_cursor: POINT { x: 0, y: 0 },
            drag_start_win: POINT { x: 0, y: 0 },
            last_drag_pos: (i32::MIN, i32::MIN),
            hover_dirty: false,
            pending_actions: Vec::new(),
            pending_drag_end: None,
        }
    }
}

thread_local! {
    static WIDGET_WINDOWS: RefCell<HashMap<isize, WidgetWndShared>> = RefCell::new(HashMap::new());
}

static WIDGET_CLASS_REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();

fn ensure_widget_window_class() -> Result<(), String> {
    WIDGET_CLASS_REGISTERED
        .get_or_init(|| {
            let hinstance = unsafe {
                GetModuleHandleW(PCWSTR::null())
                    .map(|m| HINSTANCE(m.0))
                    .unwrap_or_default()
            };
            let cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(desktop_widget_wnd_proc),
                hInstance: hinstance,
                hCursor: cursor,
                lpszClassName: w!("SoraAuraDesktopWidget"),
                ..Default::default()
            };
            let atom = unsafe { RegisterClassExW(&wc) };
            if atom == 0 {
                let err = unsafe { windows::Win32::Foundation::GetLastError().0 };
                if err != 1410 {
                    return Err(format!("RegisterClassExW(SoraAuraDesktopWidget) failed: {err}"));
                }
            }
            Ok(())
        })
        .clone()
}

unsafe extern "system" fn desktop_widget_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let key = hwnd.0 as isize;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_WINDOWPOSCHANGING => {
            // Rainmeter-style Desktop Z-order: when `!always_on_top`, NEVER rise above normal app windows!
            // Skip Z-order pinning while actively dragging so DWM performs pure surface translation.
            let pin_bottom = WIDGET_WINDOWS.with(|map| {
                map.try_borrow()
                    .ok()
                    .and_then(|m| {
                        m.get(&key)
                            .map(|st| !st.always_on_top && !st.dragging)
                    })
                    .unwrap_or(false)
            });
            if pin_bottom && lparam.0 != 0 {
                let wp = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags &= !SWP_NOZORDER;
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut drag_move: Option<(i32, i32)> = None;
            let mut need_track = false;

            WIDGET_WINDOWS.with(|map| {
                let Ok(mut guard) = map.try_borrow_mut() else {
                    return;
                };
                if let Some(st) = guard.get_mut(&key) {
                    if st.dragging {
                        let mut cur = POINT::default();
                        if unsafe { GetCursorPos(&mut cur).is_ok() } {
                            let nx = st.drag_start_win.x + (cur.x - st.drag_start_cursor.x);
                            let ny = st.drag_start_win.y + (cur.y - st.drag_start_cursor.y);
                            if (nx, ny) != st.last_drag_pos {
                                st.last_drag_pos = (nx, ny);
                                drag_move = Some((nx, ny));
                            }
                        }
                        return;
                    }
                    if !st.tracking_leave {
                        st.tracking_leave = true;
                        need_track = true;
                    }
                    let prev_in = st.mouse_inside;
                    let prev_hz = st.hovered_zone;
                    st.mouse_inside = true;
                    st.hovered_zone = st.zones.iter().position(|z| z.contains(lx, ly));
                    if prev_in != st.mouse_inside || prev_hz != st.hovered_zone {
                        st.hover_dirty = true;
                    }
                }
            });

            if let Some((nx, ny)) = drag_move {
                // Pure GPU DWM surface translation: zero CPU redraw, zero Z-order sort,
                // and zero `WM_WINDOWPOSCHANGING` overhead during drag.
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE
                            | SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_NOREDRAW
                            | SWP_NOSENDCHANGING,
                    );
                }
            }
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            WIDGET_WINDOWS.with(|map| {
                let Ok(mut guard) = map.try_borrow_mut() else {
                    return;
                };
                if let Some(st) = guard.get_mut(&key) {
                    st.tracking_leave = false;
                    if st.mouse_inside || st.hovered_zone.is_some() {
                        st.mouse_inside = false;
                        st.hovered_zone = None;
                        st.hover_dirty = true;
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut start_drag = false;

            WIDGET_WINDOWS.with(|map| {
                let Ok(mut guard) = map.try_borrow_mut() else {
                    return;
                };
                if let Some(st) = guard.get_mut(&key) {
                    let hit_btn = st.zones.iter().any(|z| z.contains(lx, ly));
                    if !hit_btn && !st.locked {
                        let mut cur = POINT::default();
                        let mut rc = RECT::default();
                        if unsafe { GetCursorPos(&mut cur).is_ok() && GetWindowRect(hwnd, &mut rc).is_ok() }
                        {
                            st.dragging = true;
                            st.drag_start_cursor = cur;
                            st.drag_start_win = POINT { x: rc.left, y: rc.top };
                            st.last_drag_pos = (rc.left, rc.top);
                            start_drag = true;
                        }
                    }
                }
            });

            if start_drag {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut was_dragging = false;
            let mut always_on_top = false;

            WIDGET_WINDOWS.with(|map| {
                let Ok(mut guard) = map.try_borrow_mut() else {
                    return;
                };
                if let Some(st) = guard.get_mut(&key) {
                    if st.dragging {
                        st.dragging = false;
                        was_dragging = true;
                        always_on_top = st.always_on_top;
                        let mut rc = RECT::default();
                        if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
                            st.pending_drag_end = Some((rc.left, rc.top));
                        }
                    } else if let Some(z) = st.zones.iter().find(|z| z.contains(lx, ly)) {
                        st.pending_actions.push(z.action);
                        st.hover_dirty = true;
                    }
                }
            });

            if was_dragging {
                unsafe {
                    let _ = ReleaseCapture();
                    if !always_on_top {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_BOTTOM),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // If Alt+Tab or a popup steals mouse capture mid-drag, exit drag mode cleanly
            // and commit the current window position so the widget never sticks in drag state.
            let mut was_dragging = false;
            let mut always_on_top = false;
            if lparam.0 != key {
                WIDGET_WINDOWS.with(|map| {
                    if let Ok(mut guard) = map.try_borrow_mut()
                        && let Some(st) = guard.get_mut(&key)
                        && st.dragging
                    {
                        st.dragging = false;
                        was_dragging = true;
                        always_on_top = st.always_on_top;
                        let mut rc = RECT::default();
                        if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
                            st.pending_drag_end = Some((rc.left, rc.top));
                        }
                    }
                });
            }
            if was_dragging && !always_on_top {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct DesktopWidgetWindow {
    #[allow(dead_code)]
    kind: DesktopWidgetKind,
    hwnd: HWND,
    dib: WidgetDib,
    screen_x: i32,
    screen_y: i32,
    width_px: i32,
    height_px: i32,
    dpi: u32,
    visible: bool,
    always_on_top: bool,
    click_through: bool,
    instance_locked: bool,
    instance_click_through: bool,
}

impl DesktopWidgetWindow {
    fn create(kind: DesktopWidgetKind, x: i32, y: i32, w: i32, h: i32) -> Result<Self, String> {
        ensure_widget_window_class()?;
        let hinstance = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map(|m| HINSTANCE(m.0))
                .unwrap_or_default()
        };
        let ex_style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("SoraAuraDesktopWidget"),
                w!("Sora Aura Widget"),
                WS_POPUP,
                x,
                y,
                w.max(1),
                h.max(1),
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW(SoraAuraDesktopWidget::{kind}) failed: {e}"))?;

        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let dib = WidgetDib::new(w.max(1), h.max(1))?;

        WIDGET_WINDOWS.with(|map| {
            map.borrow_mut().insert(hwnd.0 as isize, WidgetWndShared::new(kind));
        });

        Ok(Self {
            kind,
            hwnd,
            dib,
            screen_x: x,
            screen_y: y,
            width_px: w.max(1),
            height_px: h.max(1),
            dpi,
            visible: false,
            always_on_top: false,
            click_through: false,
            instance_locked: false,
            instance_click_through: false,
        })
    }

    fn key(&self) -> isize {
        self.hwnd.0 as isize
    }

    fn is_dragging(&self) -> bool {
        WIDGET_WINDOWS.with(|map| map.borrow().get(&self.key()).is_some_and(|s| s.dragging))
    }

    fn hover_state(&self) -> (bool, Option<usize>) {
        WIDGET_WINDOWS.with(|map| {
            map.borrow()
                .get(&self.key())
                .map(|s| (s.mouse_inside, s.hovered_zone))
                .unwrap_or((false, None))
        })
    }

    fn set_zones(&self, zones: Vec<WidgetHitZone>) {
        WIDGET_WINDOWS.with(|map| {
            if let Some(st) = map.borrow_mut().get_mut(&self.key()) {
                st.zones = zones;
            }
        });
    }

    fn apply_window_flags(
        &mut self,
        always_on_top: bool,
        instance_locked: bool,
        global_layout_locked: bool,
        click_through: bool,
    ) {
        self.instance_locked = instance_locked;
        self.instance_click_through = click_through;
        let effective_locked = instance_locked || global_layout_locked;
        let effective_ct = effective_locked && click_through;
        WIDGET_WINDOWS.with(|map| {
            if let Some(st) = map.borrow_mut().get_mut(&self.key()) {
                st.always_on_top = always_on_top;
                st.locked = effective_locked;
            }
        });

        if self.click_through != effective_ct {
            self.click_through = effective_ct;
            unsafe {
                let mut ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
                if effective_ct {
                    ex |= WS_EX_TRANSPARENT.0;
                } else {
                    ex &= !WS_EX_TRANSPARENT.0;
                }
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex as isize);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }

        if self.always_on_top != always_on_top {
            self.always_on_top = always_on_top;
            let insert_after = if always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                if !always_on_top {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    fn reassert_zorder(&self) {
        if !self.visible || self.is_dragging() {
            return;
        }
        let insert_after = if self.always_on_top {
            HWND_TOPMOST
        } else {
            HWND_BOTTOM
        };
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    fn present(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.screen_x = x;
        self.screen_y = y;
        self.width_px = w.max(1);
        self.height_px = h.max(1);

        let pt_dst = POINT { x, y };
        let size = SIZE {
            cx: self.width_px,
            cy: self.height_px,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(self.dib.dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if !self.visible {
                let insert_after = if self.always_on_top {
                    HWND_TOPMOST
                } else {
                    HWND_BOTTOM
                };
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(insert_after),
                    x,
                    y,
                    self.width_px,
                    self.height_px,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                self.visible = true;
            }
        }
        self.dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
    }

    #[allow(dead_code)]
    fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }
}

impl Drop for DesktopWidgetWindow {
    fn drop(&mut self) {
        let key = self.key();
        WIDGET_WINDOWS.with(|map| {
            map.borrow_mut().remove(&key);
        });
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

// ============================================================================
// DesktopWidgetManager (All 7 Widgets + Background Providers + Occlusion Sleep)
// ============================================================================

pub struct DesktopWidgetManager {
    canvas: Option<DesktopD2dCanvas>,
    windows: HashMap<DesktopWidgetKind, DesktopWidgetWindow>,
    smtc: SmtcMusicProvider,
    audio: WasapiAudioVisualizer,
    weather_cache_dir: PathBuf,
    #[allow(dead_code)]
    weather_provider: WinHttpWeatherProvider,
    weather_rx: Option<mpsc::Receiver<Result<Option<WeatherSnapshot>, String>>>,
    weather_snapshot: Option<WeatherSnapshot>,
    last_weather_poll: Option<Instant>,
    timer: TimerRuntimeState,
    cpu_history: SparklineHistory<60>,
    ram_history: SparklineHistory<60>,
    net_down_history: SparklineHistory<60>,
    net_up_history: SparklineHistory<60>,
    audio_peak_caps: [f32; 32],
    calendar_month_offset: i32,
    last_smtc: SmtcSnapshot,
    last_audio: AudioSpectrumSnapshot,
    last_metrics: SystemMetricsSnapshot,
    last_telemetry: DaemonTelemetry,
    anim_origin: Instant,
    visible_count: usize,
    global_layout_locked: bool,
    packages: WidgetPackageRegistry,
    hot_reloader: WidgetPackageHotReloader,
    last_render_fingerprints: HashMap<DesktopWidgetKind, u64>,
}

impl DesktopWidgetManager {
    #[allow(dead_code)]
    pub fn new(cache_dir: PathBuf) -> Self {
        let widgets_dir = cache_dir
            .parent()
            .unwrap_or(cache_dir.as_path())
            .join("widgets");
        Self::with_widgets_dir(cache_dir, widgets_dir)
    }

    pub fn with_widgets_dir(cache_dir: PathBuf, widgets_dir: PathBuf) -> Self {
        let weather_provider = WinHttpWeatherProvider::new(&cache_dir);
        let weather_snapshot = weather_provider.cached_snapshot().cloned();
        let builtin_dirs = discover_builtin_widgets_dirs();
        let packages = WidgetPackageRegistry::new(widgets_dir, builtin_dirs);
        let hot_reloader = WidgetPackageHotReloader::watch_dirs(packages.watch_roots());
        Self {
            canvas: None,
            windows: HashMap::new(),
            smtc: SmtcMusicProvider::new(),
            audio: WasapiAudioVisualizer::new(),
            weather_cache_dir: cache_dir,
            weather_provider,
            weather_rx: None,
            weather_snapshot,
            last_weather_poll: None,
            timer: TimerRuntimeState::default(),
            cpu_history: SparklineHistory::new(),
            ram_history: SparklineHistory::new(),
            net_down_history: SparklineHistory::new(),
            net_up_history: SparklineHistory::new(),
            audio_peak_caps: [0.0; 32],
            calendar_month_offset: 0,
            last_smtc: SmtcSnapshot::default(),
            last_audio: AudioSpectrumSnapshot::default(),
            last_metrics: SystemMetricsSnapshot::default(),
            last_telemetry: DaemonTelemetry::default(),
            anim_origin: Instant::now(),
            visible_count: 0,
            global_layout_locked: false,
            packages,
            hot_reloader,
            last_render_fingerprints: HashMap::new(),
        }
    }

    /// Non-blocking poll for hot-reloaded `.soraw` widget package edits on disk.
    /// Returns `true` if any package was added, updated, or removed (triggering redraw).
    pub fn poll_hot_reload(&mut self) -> bool {
        let changed = self.hot_reloader.poll_changed_paths();
        if changed.is_empty() {
            return false;
        }
        let applied = self.packages.apply_changed_paths(&changed);
        if applied {
            self.last_render_fingerprints.clear();
        }
        applied
    }

    /// Re-scans built-in and user widget package directories and invalidates render caches.
    pub fn reload_packages(&mut self) {
        self.packages.reload_all();
        self.hot_reloader = WidgetPackageHotReloader::watch_dirs(self.packages.watch_roots());
        self.last_render_fingerprints.clear();
    }

    #[allow(dead_code)]
    pub fn list_packages(&self) -> Vec<WidgetPackageSummary> {
        self.packages.summaries()
    }

    #[allow(dead_code)]
    pub fn install_package(
        &mut self,
        path: &Path,
        force: bool,
    ) -> Result<WidgetPackageInstallResult, String> {
        let res = self.packages.install(path, force)?;
        self.hot_reloader = WidgetPackageHotReloader::watch_dirs(self.packages.watch_roots());
        self.last_render_fingerprints.clear();
        Ok(res)
    }

    #[allow(dead_code)]
    pub fn uninstall_package(&mut self, id: &str) -> Result<(), String> {
        self.packages.uninstall(id)?;
        self.last_render_fingerprints.clear();
        Ok(())
    }

    /// Returns `true` while any desktop widget window is actively being dragged by the user.
    pub fn is_any_dragging(&self) -> bool {
        self.windows.values().any(DesktopWidgetWindow::is_dragging)
    }

    /// Sets the global desktop widget layout lock from `cfg.layout_locked`.
    /// Immediately updates all live widget windows so `effective_locked = inst.locked || global_layout_locked`.
    pub fn set_global_layout_locked(&mut self, locked: bool) {
        if self.global_layout_locked == locked {
            return;
        }
        self.global_layout_locked = locked;
        for win in self.windows.values_mut() {
            win.apply_window_flags(
                win.always_on_top,
                win.instance_locked,
                self.global_layout_locked,
                win.instance_click_through,
            );
        }
    }

    /// Synchronizes widget windows and background providers (SMTC, WASAPI, Weather, Timer)
    /// against `cfg`. Disabled widgets destroy their HWND & DIB immediately (`0 B` RAM).
    pub fn apply_settings(
        &mut self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        has_active_shader: bool,
    ) {
        self.set_global_layout_locked(cfg.layout_locked);
        self.timer.sync_config(&cfg.timer);

        let music_enabled = cfg
            .instance(DesktopWidgetKind::Music)
            .is_some_and(|i| i.enabled);
        self.smtc.set_enabled(music_enabled);

        let audio_widget_enabled = cfg
            .instance(DesktopWidgetKind::AudioVisualizer)
            .is_some_and(|i| i.enabled);
        let music_spectrum_enabled =
            music_enabled && cfg.music.template == MusicTemplate::SpectrumDeck;
        let any_audio_reactive_effect = cfg.instances.iter().any(|i| {
            i.enabled && i.surface_effect == WidgetSurfaceEffect::AudioReactiveGlow
        });
        let want_audio = audio_widget_enabled
            || music_spectrum_enabled
            || any_audio_reactive_effect
            || (cfg.audio_visualizer.feed_wgsl_shaders && has_active_shader);
        self.audio.set_sensitivity(cfg.audio_visualizer.sensitivity);
        self.audio.set_enabled(want_audio);

        let any_enabled = cfg.instances.iter().any(|i| i.enabled);
        if any_enabled && self.canvas.is_none() {
            match DesktopD2dCanvas::create() {
                Ok(c) => self.canvas = Some(c),
                Err(err) => warn!(error = %err, "failed to initialize DesktopD2dCanvas"),
            }
        } else if !any_enabled {
            self.windows.clear();
            self.canvas = None;
            self.visible_count = 0;
            return;
        }

        for kind in DesktopWidgetKind::ALL {
            let Some(inst) = cfg.instance(kind) else {
                self.windows.remove(&kind);
                continue;
            };
            if !inst.enabled {
                self.windows.remove(&kind);
                continue;
            }

            let target_mon = resolve_target_monitor(inst, monitors);
            let dpi = target_mon
                .map(|m| (m.dpi_scale.max(1.0) * 96.0).round() as u32)
                .unwrap_or(96);
            let (base_w, base_h) = base_widget_size_dip(kind, cfg);
            let factor = (dpi as f32 / 96.0) * inst.scale.clamp(0.75, 1.50);
            let w_px = (base_w * factor).round().max(32.0) as i32;
            let h_px = (base_h * factor).round().max(32.0) as i32;
            let (sx, sy) = compute_screen_pos(inst, target_mon);

            let win = match self.windows.entry(kind) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    match DesktopWidgetWindow::create(kind, sx, sy, w_px, h_px) {
                        Ok(w) => v.insert(w),
                        Err(err) => {
                            warn!(widget = %kind, error = %err, "failed to create desktop widget window");
                            continue;
                        }
                    }
                }
            };
            win.apply_window_flags(
                inst.always_on_top,
                inst.locked,
                self.global_layout_locked,
                inst.click_through,
            );
        }
    }

    /// Returns `true` ONLY when at least one enabled, visible, non-occluded widget requires
    /// smooth animation frames (AudioVisualizer active, AudioReactiveGlow with live audio,
    /// BreathingGlow/BorderShimmer, spinning VinylSpin music widget, or timer alert pulse).
    pub fn needs_fast_anim_tick(
        &self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        windows: &[DesktopWindowInfo],
        quns: UserNotificationState,
    ) -> bool {
        let audio_live = if self.audio.is_enabled() {
            let snap = self.audio.snapshot();
            snap.active && !snap.is_silent
        } else {
            false
        };
        cfg.instances.iter().any(|inst| {
            self.widget_needs_fast_anim(inst, cfg, audio_live)
                && !is_widget_occluded(inst, monitors, windows, quns)
        })
    }

    fn widget_needs_fast_anim(
        &self,
        inst: &DesktopWidgetInstanceConfig,
        cfg: &DesktopWidgetsSettings,
        audio_live: bool,
    ) -> bool {
        if !inst.enabled {
            return false;
        }
        if inst.kind == DesktopWidgetKind::AudioVisualizer && audio_live {
            return true;
        }
        if inst.surface_effect == WidgetSurfaceEffect::AudioReactiveGlow && audio_live {
            return true;
        }
        if matches!(
            inst.surface_effect,
            WidgetSurfaceEffect::BreathingGlow | WidgetSurfaceEffect::BorderShimmer
        ) {
            return true;
        }
        if inst.kind == DesktopWidgetKind::Music
            && cfg.music.template == MusicTemplate::VinylSpin
            && self.last_smtc.is_playing
        {
            return true;
        }
        if inst.kind == DesktopWidgetKind::Music
            && cfg.music.template == MusicTemplate::SpectrumDeck
            && audio_live
        {
            return true;
        }
        if inst.kind == DesktopWidgetKind::CountdownTimer && self.timer.has_alert_pulse() {
            return true;
        }
        false
    }

    /// Returns `true` ONLY when fast 30–60 FPS audio redraw/shader updates are needed:
    /// AudioVisualizer widget (or Music `SpectrumDeck`) enabled & visible & NOT silent & NOT occluded,
    /// OR `feed_wgsl_shaders` is active with a running WGSL shader & non-silent audio.
    pub fn needs_fast_audio_tick(
        &self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        windows: &[DesktopWindowInfo],
        quns: UserNotificationState,
        has_active_shader: bool,
    ) -> bool {
        if !self.audio.is_enabled() {
            return false;
        }
        let snap = self.audio.snapshot();
        if !snap.active || snap.is_silent {
            return false;
        }
        if cfg.audio_visualizer.feed_wgsl_shaders && has_active_shader {
            return true;
        }
        if let Some(inst) = cfg.instance(DesktopWidgetKind::AudioVisualizer)
            && inst.enabled
            && !is_widget_occluded(inst, monitors, windows, quns)
        {
            return true;
        }
        if cfg.music.template == MusicTemplate::SpectrumDeck
            && let Some(inst) = cfg.instance(DesktopWidgetKind::Music)
            && inst.enabled
            && !is_widget_occluded(inst, monitors, windows, quns)
        {
            return true;
        }
        false
    }

    /// Returns live 16-band audio levels for WGSL shaders (`[0.0; 16]` when silent or disabled).
    pub fn audio_bands_16(&self) -> [f32; 16] {
        if !self.audio.is_enabled() {
            return [0.0; 16];
        }
        let snap = self.audio.snapshot();
        if !snap.active || snap.is_silent {
            [0.0; 16]
        } else {
            snap.bands_16
        }
    }

    /// Returns `true` if any widget window received a hover/click state change since last check.
    pub fn take_interaction_dirty(&mut self) -> bool {
        WIDGET_WINDOWS.with(|map| {
            let mut dirty = false;
            for st in map.borrow_mut().values_mut() {
                if st.hover_dirty {
                    st.hover_dirty = false;
                    dirty = true;
                }
            }
            dirty
        })
    }

    /// Polls all queued interactive button clicks and completed drag-and-drop repositions.
    pub fn poll_events(
        &mut self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
    ) -> Vec<DesktopWidgetEvent> {
        let mut raw_actions: Vec<WidgetActionKind> = Vec::new();
        let mut raw_drags: Vec<(DesktopWidgetKind, i32, i32)> = Vec::new();

        WIDGET_WINDOWS.with(|map| {
            for st in map.borrow_mut().values_mut() {
                raw_actions.append(&mut st.pending_actions);
                if let Some((sx, sy)) = st.pending_drag_end.take() {
                    raw_drags.push((st.kind, sx, sy));
                }
            }
        });

        let mut events = Vec::with_capacity(raw_actions.len() + raw_drags.len());

        for (kind, sx, sy) in raw_drags {
            let (w_px, h_px) = self
                .windows
                .get(&kind)
                .map(|w| (w.width_px, w.height_px))
                .unwrap_or((260, 120));
            let center_x = sx + w_px / 2;
            let center_y = sy + h_px / 2;
            let target_mon = monitors
                .iter()
                .find(|m| {
                    let r = PhysicalRect::from(*m);
                    center_x >= r.x
                        && center_x < r.x + r.width as i32
                        && center_y >= r.y
                        && center_y < r.y + r.height as i32
                })
                .or_else(|| monitors.iter().find(|m| m.is_primary))
                .or_else(|| monitors.first());

            let (mon_key, rel_x, rel_y) = if let Some(mon) = target_mon {
                let work = PhysicalRect {
                    x: mon.work_x,
                    y: mon.work_y,
                    width: mon.work_width.max(1),
                    height: mon.work_height.max(1),
                };
                let (snapped_x, snapped_y) = snap_widget_position(sx, sy, w_px, h_px, work, 12, 16);
                if let Some(win) = self.windows.get_mut(&kind) {
                    win.present(snapped_x, snapped_y, w_px, h_px);
                }
                (
                    Some(mon.monitor_key.clone()),
                    snapped_x - mon.work_x,
                    snapped_y - mon.work_y,
                )
            } else {
                (
                    cfg.instance(kind).and_then(|i| i.monitor_key.clone()),
                    sx,
                    sy,
                )
            };

            events.push(DesktopWidgetEvent::DragCommitted {
                kind,
                monitor_key: mon_key,
                x_px: rel_x,
                y_px: rel_y,
            });
        }

        for act in raw_actions {
            let ev = match act {
                WidgetActionKind::Media(a) => DesktopWidgetEvent::Media(a),
                WidgetActionKind::Timer(a) => DesktopWidgetEvent::Timer(a),
                WidgetActionKind::TimerAddMinutes(m) => DesktopWidgetEvent::TimerAddMinutes(m),
                WidgetActionKind::CalendarPrevMonth => DesktopWidgetEvent::CalendarPrevMonth,
                WidgetActionKind::CalendarNextMonth => DesktopWidgetEvent::CalendarNextMonth,
                WidgetActionKind::CalendarResetMonth => DesktopWidgetEvent::CalendarResetMonth,
                WidgetActionKind::WeatherRefresh => DesktopWidgetEvent::WeatherRefresh,
            };
            events.push(ev);
        }

        events
    }

    pub fn handle_timer_action(&mut self, action: DesktopTimerAction, cfg: &TimerWidgetConfig) {
        self.timer.sync_config(cfg);
        match action {
            DesktopTimerAction::Start => self.timer.start(),
            DesktopTimerAction::Pause => self.timer.pause(),
            DesktopTimerAction::Toggle => self.timer.toggle(),
            DesktopTimerAction::Reset => self.timer.reset(),
            DesktopTimerAction::SetCountdownSecs(s) => self.timer.set_countdown_secs(s),
            DesktopTimerAction::SetMode(m) => self.timer.set_mode(m),
        }
    }

    pub fn handle_timer_add_minutes(&mut self, mins: u32) {
        self.timer.add_seconds(mins.saturating_mul(60));
    }

    pub fn handle_media_action(&mut self, action: DesktopMediaAction) {
        let _ = self.smtc.send_command(action);
    }

    pub fn step_calendar_month(&mut self, delta: i32) {
        if delta == 0 {
            self.calendar_month_offset = 0;
        } else {
            self.calendar_month_offset = (self.calendar_month_offset + delta).clamp(-120, 120);
        }
    }

    #[allow(dead_code)]
    pub fn search_weather_cities(&self, query: &str) -> Result<Vec<WeatherCityMatch>, String> {
        self.weather_provider.search_cities(query)
    }

    pub fn refresh_weather_now(&mut self, cfg: &WeatherWidgetConfig) {
        self.spawn_weather_fetch(cfg, true);
    }

    /// 1 Hz main widget update: ticks timer (even when occluded!), records sparklines,
    /// polls SMTC/Weather, and redraws all enabled non-occluded widgets via Direct2D.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_1hz(
        &mut self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        windows: &[DesktopWindowInfo],
        quns: UserNotificationState,
        metrics: &SystemMetricsSnapshot,
        telemetry: &DaemonTelemetry,
        dt_secs: f64,
        record_history: bool,
    ) {
        // 1. Timer ALWAYS ticks accurately even when covered by fullscreen/maximized apps!
        let just_finished = self.timer.tick(dt_secs);
        if just_finished && cfg.timer.sound_alert {
            unsafe {
                let _ = MessageBeep(MB_ICONASTERISK);
            }
        }

        // 2. Cache latest metrics/telemetry and record 60-sample sparkline history on 1 Hz ticks.
        self.last_metrics = *metrics;
        self.last_telemetry = telemetry.clone();
        if record_history {
            self.cpu_history.push(metrics.cpu_percent);
            self.ram_history.push(f32::from(metrics.ram_percent));
            self.net_down_history.push(metrics.net_down_bps as f32);
            self.net_up_history.push(metrics.net_up_bps as f32);
        }

        // 3. Poll background SMTC, Audio, and non-blocking Weather results.
        if self.smtc.is_enabled() {
            self.last_smtc = self.smtc.snapshot();
        } else {
            self.last_smtc = SmtcSnapshot::default();
        }
        if self.audio.is_enabled() {
            self.last_audio = self.audio.snapshot();
        } else {
            self.last_audio = AudioSpectrumSnapshot::default();
        }

        self.poll_weather_background(cfg);

        // 4. Redraw all enabled, non-occluded widgets.
        let mut visible = 0usize;
        for kind in DesktopWidgetKind::ALL {
            let Some(inst) = cfg.instance(kind) else {
                continue;
            };
            if !inst.enabled {
                continue;
            }
            if is_widget_occluded(inst, monitors, windows, quns) {
                // Per-monitor occlusion sleep: 0% CPU/GPU redraw while covered!
                continue;
            }
            visible += 1;
            self.render_single_widget(kind, cfg, monitors, metrics, telemetry);
        }
        self.visible_count = visible;
    }

    /// Fast 24–30 FPS tick ONLY for enabled, non-occluded widgets that are actively animating
    /// (AudioVisualizer, AudioReactiveGlow with live audio, BreathingGlow, BorderShimmer,
    /// VinylSpin while playing, or Timer alert pulse).
    pub fn tick_fast_anim(
        &mut self,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        windows: &[DesktopWindowInfo],
        quns: UserNotificationState,
        dt_secs: f32,
    ) {
        if self.audio.is_enabled() {
            self.last_audio = self.audio.snapshot();
            let decay = (dt_secs * 0.85).clamp(0.01, 0.25);
            for i in 0..32 {
                let cur = self.last_audio.bands_32[i];
                if cur >= self.audio_peak_caps[i] {
                    self.audio_peak_caps[i] = cur;
                } else {
                    self.audio_peak_caps[i] = (self.audio_peak_caps[i] - decay).max(cur);
                }
            }
        }

        let audio_live = self.audio.is_enabled() && self.last_audio.active && !self.last_audio.is_silent;
        let metrics = self.last_metrics;
        let telemetry = self.last_telemetry.clone();

        for kind in DesktopWidgetKind::ALL {
            let Some(inst) = cfg.instance(kind) else {
                continue;
            };
            if self.widget_needs_fast_anim(inst, cfg, audio_live)
                && !is_widget_occluded(inst, monitors, windows, quns)
            {
                self.render_single_widget(kind, cfg, monitors, &metrics, &telemetry);
            }
        }
    }

    pub fn reassert_zorder(&self) {
        for win in self.windows.values() {
            if win.is_dragging() {
                continue;
            }
            win.reassert_zorder();
        }
    }

    pub fn runtime_status(&self, cfg: &DesktopWidgetsSettings) -> DesktopWidgetsRuntimeStatus {
        let enabled_count = cfg.instances.iter().filter(|i| i.enabled).count();
        let (music_title, music_artist, music_playing) = if self.last_smtc.has_session {
            (
                Some(self.last_smtc.title.clone()),
                Some(self.last_smtc.artist.clone()),
                self.last_smtc.is_playing,
            )
        } else {
            (None, None, false)
        };
        let (weather_summary, weather_temp_c, weather_cached) = match &self.weather_snapshot {
            Some(w) => (
                Some(format!("{} · {}", w.city_name, w.condition_label)),
                Some(w.temp_c),
                w.is_cached,
            ),
            None => (None, None, false),
        };

        DesktopWidgetsRuntimeStatus {
            enabled_count,
            visible_count: self.visible_count,
            music_title,
            music_artist,
            music_playing,
            weather_summary,
            weather_temp_c,
            weather_cached,
            audio_active: self.last_audio.active && !self.last_audio.is_silent,
            timer_running: self.timer.is_running(),
            timer_remaining_secs: self.timer.display_secs(),
            timer_finished: self.timer.is_finished(),
        }
    }

    pub fn shutdown(&mut self) {
        self.windows.clear();
        self.canvas = None;
        self.smtc.set_enabled(false);
        self.audio.set_enabled(false);
        self.weather_rx = None;
    }

    fn poll_weather_background(&mut self, cfg: &DesktopWidgetsSettings) {
        let weather_enabled = cfg
            .instance(DesktopWidgetKind::Weather)
            .is_some_and(|i| i.enabled);
        if !weather_enabled {
            return;
        }
        if let Some(rx) = &self.weather_rx
            && let Ok(res) = rx.try_recv()
        {
            self.weather_rx = None;
            match res {
                Ok(Some(snap)) => self.weather_snapshot = Some(snap),
                Ok(None) => {}
                Err(err) => debug!(error = %err, "background weather fetch returned error"),
            }
        }

        let due = self.last_weather_poll.is_none_or(|t| {
            t.elapsed() >= Duration::from_secs(u64::from(cfg.weather.refresh_minutes.max(10)) * 60)
        });
        if due
            && self.weather_rx.is_none()
            && cfg.weather.latitude.is_some()
            && cfg.weather.longitude.is_some()
        {
            self.spawn_weather_fetch(&cfg.weather, false);
        }
    }

    fn spawn_weather_fetch(&mut self, cfg: &WeatherWidgetConfig, force: bool) {
        if cfg.latitude.is_none() || cfg.longitude.is_none() {
            return;
        }
        self.last_weather_poll = Some(Instant::now());
        let cache_dir = self.weather_cache_dir.clone();
        let city = cfg.city_name.clone();
        let lat = cfg.latitude;
        let lon = cfg.longitude;
        let refresh = cfg.refresh_minutes;
        let (tx, rx) = mpsc::channel();
        self.weather_rx = Some(rx);
        let _ = std::thread::Builder::new()
            .name("rwe-weather-fetch".to_string())
            .spawn(move || {
                let mut provider = WinHttpWeatherProvider::new(&cache_dir);
                let res = provider.fetch_forecast(true, &city, lat, lon, refresh, force);
                let _ = tx.send(res);
            });
    }

    fn render_single_widget(
        &mut self,
        kind: DesktopWidgetKind,
        cfg: &DesktopWidgetsSettings,
        monitors: &[MonitorInfo],
        metrics: &SystemMetricsSnapshot,
        telemetry: &DaemonTelemetry,
    ) {
        let Some(canvas) = self.canvas.as_ref() else {
            return;
        };
        let Some(inst) = cfg.instance(kind) else {
            return;
        };
        let Some(win) = self.windows.get_mut(&kind) else {
            return;
        };
        if win.is_dragging() {
            return;
        }

        let target_mon = resolve_target_monitor(inst, monitors);
        let dpi = target_mon
            .map(|m| (m.dpi_scale.max(1.0) * 96.0).round() as u32)
            .unwrap_or(win.dpi.max(96));

        let (legacy_kind, legacy_tpl) = legacy_template_key(kind, cfg);
        let decl_pkg = self
            .packages
            .get_by_legacy(legacy_kind, legacy_tpl)
            .cloned();

        let (base_w, base_h) = match decl_pkg.as_ref() {
            Some(pkg) => (
                pkg.manifest.default_width as f32,
                pkg.manifest.default_height as f32,
            ),
            None => base_widget_size_dip(kind, cfg),
        };
        let factor = (dpi as f32 / 96.0) * inst.scale.clamp(0.75, 1.50);
        let w_px = (base_w * factor).round().max(32.0) as i32;
        let h_px = (base_h * factor).round().max(32.0) as i32;

        let (card_hovered, hovered_zone) = win.hover_state();
        let cpu_hist = self.cpu_history.samples();
        let ram_hist = self.ram_history.samples();
        let dn_hist = self.net_down_history.samples();
        let up_hist = self.net_up_history.samples();
        let palette = resolve_widget_palette(inst.accent_theme);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let audio_energy = compute_audio_energy(
            &self.last_audio.bands_32,
            self.last_audio.active,
            self.last_audio.is_silent,
        );

        // Unified declarative rendering path when a matching `.soraw` package is loaded.
        if let Some(pkg) = decl_pkg.as_ref() {
            let ctx = WidgetDataContext::build(
                pkg,
                Some(cfg),
                metrics,
                telemetry,
                &self.last_smtc,
                &self.last_audio,
                self.weather_snapshot.as_ref(),
                &self.timer,
                &cpu_hist,
                &ram_hist,
                &dn_hist,
                &up_hist,
                &self.last_audio.bands_32,
                &self.audio_peak_caps,
                anim_t,
                card_hovered,
                false,
            );
            let fp = declarative::compute_render_fingerprint(
                pkg,
                inst,
                &ctx,
                dpi,
                card_hovered,
                hovered_zone,
            );
            if win.visible
                && win.dib.width == w_px
                && win.dib.height == h_px
                && self.last_render_fingerprints.get(&kind) == Some(&fp)
            {
                return;
            }
            if let Err(err) = win.dib.ensure_size(w_px, h_px) {
                warn!(widget = %kind, error = %err, "WidgetDib resize failed");
                return;
            }
            if let Err(err) = canvas.begin_frame(&win.dib, dpi, inst.scale) {
                warn!(widget = %kind, error = %err, "Direct2D begin_frame failed");
                return;
            }
            let zones = declarative::render_package(
                canvas,
                pkg,
                inst,
                &palette,
                &ctx,
                dpi,
                card_hovered,
                hovered_zone,
            );
            if let Err(err) = canvas.end_frame() {
                warn!(widget = %kind, error = %err, "Direct2D end_frame failed");
                return;
            }
            win.set_zones(zones);
            let (sx, sy) = compute_screen_pos(inst, target_mon);
            win.present(sx, sy, w_px, h_px);
            self.last_render_fingerprints.insert(kind, fp);
            return;
        }

        if let Err(err) = win.dib.ensure_size(w_px, h_px) {
            warn!(widget = %kind, error = %err, "WidgetDib resize failed");
            return;
        }

        if let Err(err) = canvas.begin_frame(&win.dib, dpi, inst.scale) {
            warn!(widget = %kind, error = %err, "Direct2D begin_frame failed");
            return;
        }

        let zones = match kind {
            DesktopWidgetKind::Music => music::render(
                canvas,
                inst,
                &cfg.music,
                &palette,
                anim_t,
                audio_energy,
                &self.last_audio.bands_32,
                !self.last_audio.active || self.last_audio.is_silent,
                &self.last_smtc,
                dpi,
                card_hovered,
                hovered_zone,
            ),
            DesktopWidgetKind::ClockCalendar => clock_calendar::render(
                canvas,
                inst,
                &cfg.clock,
                &palette,
                anim_t,
                audio_energy,
                self.calendar_month_offset,
                dpi,
                card_hovered,
                hovered_zone,
            ),
            DesktopWidgetKind::Weather => weather::render(
                canvas,
                inst,
                &cfg.weather,
                &palette,
                anim_t,
                audio_energy,
                self.weather_snapshot.as_ref(),
                dpi,
                card_hovered,
                hovered_zone,
            ),
            DesktopWidgetKind::SystemMonitor => system_monitor::render(
                canvas,
                inst,
                &cfg.system_monitor,
                &palette,
                anim_t,
                audio_energy,
                metrics,
                telemetry,
                &cpu_hist,
                &ram_hist,
                card_hovered,
            ),
            DesktopWidgetKind::AudioVisualizer => audio_visualizer::render(
                canvas,
                inst,
                &cfg.audio_visualizer,
                &palette,
                anim_t,
                audio_energy,
                &self.last_audio,
                &self.audio_peak_caps,
                card_hovered,
            ),
            DesktopWidgetKind::NetworkBattery => network_battery::render(
                canvas,
                inst,
                &cfg.network_battery,
                &palette,
                anim_t,
                audio_energy,
                metrics,
                &dn_hist,
                &up_hist,
                card_hovered,
            ),
            DesktopWidgetKind::CountdownTimer => countdown_timer::render(
                canvas,
                inst,
                &cfg.timer,
                &palette,
                anim_t,
                audio_energy,
                &self.timer,
                dpi,
                card_hovered,
                hovered_zone,
            ),
        };

        if let Err(err) = canvas.end_frame() {
            warn!(widget = %kind, error = %err, "Direct2D end_frame failed");
            return;
        }

        win.set_zones(zones);

        let (sx, sy) = compute_screen_pos(inst, target_mon);
        win.present(sx, sy, w_px, h_px);
    }
}

impl Drop for DesktopWidgetManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn legacy_template_key(
    kind: DesktopWidgetKind,
    cfg: &DesktopWidgetsSettings,
) -> (&'static str, &'static str) {
    let tpl = match kind {
        DesktopWidgetKind::Music => cfg.music.template.as_str(),
        DesktopWidgetKind::ClockCalendar => cfg.clock.template.as_str(),
        DesktopWidgetKind::Weather => cfg.weather.template.as_str(),
        DesktopWidgetKind::SystemMonitor => cfg.system_monitor.template.as_str(),
        DesktopWidgetKind::AudioVisualizer => cfg.audio_visualizer.mode.as_str(),
        DesktopWidgetKind::NetworkBattery => cfg.network_battery.template.as_str(),
        DesktopWidgetKind::CountdownTimer => cfg.timer.template.as_str(),
    };
    (kind.as_str(), tpl)
}

fn base_widget_size_dip(kind: DesktopWidgetKind, cfg: &DesktopWidgetsSettings) -> (f32, f32) {
    match kind {
        DesktopWidgetKind::Music => music::base_size_dip(&cfg.music),
        DesktopWidgetKind::ClockCalendar => clock_calendar::base_size_dip(&cfg.clock),
        DesktopWidgetKind::Weather => weather::base_size_dip(&cfg.weather),
        DesktopWidgetKind::SystemMonitor => system_monitor::base_size_dip(&cfg.system_monitor),
        DesktopWidgetKind::AudioVisualizer => {
            audio_visualizer::base_size_dip(&cfg.audio_visualizer)
        }
        DesktopWidgetKind::NetworkBattery => network_battery::base_size_dip(&cfg.network_battery),
        DesktopWidgetKind::CountdownTimer => countdown_timer::base_size_dip(&cfg.timer),
    }
}

fn resolve_target_monitor<'a>(
    inst: &DesktopWidgetInstanceConfig,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    if let Some(key) = inst.monitor_key.as_deref()
        && let Some(m) = monitors.iter().find(|m| m.monitor_key == key)
    {
        return Some(m);
    }
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
}

fn compute_screen_pos(inst: &DesktopWidgetInstanceConfig, mon: Option<&MonitorInfo>) -> (i32, i32) {
    if let Some(m) = mon {
        (
            m.work_x.saturating_add(inst.x_px),
            m.work_y.saturating_add(inst.y_px),
        )
    } else {
        (inst.x_px, inst.y_px)
    }
}

fn is_widget_occluded(
    inst: &DesktopWidgetInstanceConfig,
    monitors: &[MonitorInfo],
    windows: &[DesktopWindowInfo],
    quns: UserNotificationState,
) -> bool {
    if inst.always_on_top {
        return false;
    }
    let Some(mon) = resolve_target_monitor(inst, monitors) else {
        return false;
    };
    let (has_fullscreen, has_maximized) = evaluate_monitor_window_flags(mon, windows, quns);
    has_fullscreen || has_maximized
}

// ============================================================================
// Unit Tests & Real Direct2D Offscreen Smoke Render Tests (All 7 Widgets × 2 Styles)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use rwe_core::DesktopWidgetStyle;
    use rwe_win_desktop::{HourlyForecastPoint, WeatherIconKind};

    #[test]
    fn snap_widget_position_snaps_edges_grid_and_clamps_multi_monitor() {
        let mon1 = PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        // Within 16px of top-left edge -> snaps to (0, 0)
        assert_eq!(snap_widget_position(10, 12, 300, 100, mon1, 12, 16), (0, 0));
        // Within 16px of bottom-right edge -> snaps to (1620, 940)
        assert_eq!(
            snap_widget_position(1610, 932, 300, 100, mon1, 12, 16),
            (1620, 940)
        );
        // Interior -> snaps to 12px grid
        assert_eq!(
            snap_widget_position(101, 205, 300, 100, mon1, 12, 16),
            (96, 204)
        );

        // Secondary monitor at negative X (-1920..0)
        let mon2 = PhysicalRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        // Clamped out-of-bounds left -> snaps cleanly to mon2.x (-1920)
        assert_eq!(
            snap_widget_position(-2100, -50, 260, 140, mon2, 12, 16),
            (-1920, 0)
        );
        // Clamped out-of-bounds right -> snaps cleanly to mon2 right edge (-260)
        assert_eq!(
            snap_widget_position(100, 2000, 260, 140, mon2, 12, 16),
            (-260, 940)
        );
    }

    #[test]
    fn calendar_month_grid_handles_leap_year_and_week_start() {
        // Feb 2024 is a leap year (29 days); Feb 1, 2024 was a Thursday.
        let feb_2024_mon = build_calendar_month_grid(2024, 2, true);
        let in_month_2024: Vec<u32> = feb_2024_mon
            .cells
            .iter()
            .filter(|c| c.in_current_month)
            .map(|c| c.day)
            .collect();
        assert_eq!(in_month_2024.len(), 29);
        assert_eq!(in_month_2024[0], 1);
        assert_eq!(*in_month_2024.last().unwrap(), 29);
        // Monday-start: Thu is index 3 -> leading 3 days from Jan (29, 30, 31)
        assert_eq!(feb_2024_mon.cells[3].day, 1);
        assert!(feb_2024_mon.cells[3].in_current_month);
        assert_eq!(feb_2024_mon.cells[2].day, 31);
        assert!(!feb_2024_mon.cells[2].in_current_month);

        // Sunday-start: Thu is index 4
        let feb_2024_sun = build_calendar_month_grid(2024, 2, false);
        assert_eq!(feb_2024_sun.cells[4].day, 1);
        assert!(feb_2024_sun.cells[4].in_current_month);

        // Feb 2026 is NOT a leap year (28 days).
        let feb_2026 = build_calendar_month_grid(2026, 2, true);
        let count_2026 = feb_2026.cells.iter().filter(|c| c.in_current_month).count();
        assert_eq!(count_2026, 28);
    }

    #[test]
    fn timer_runtime_state_countdown_pomodoro_and_stopwatch() {
        // 1. Countdown finish
        let mut t = TimerRuntimeState::from_config(&TimerWidgetConfig {
            mode: TimerMode::Countdown,
            countdown_secs: 10,
            ..Default::default()
        });
        assert!(!t.is_running());
        assert_eq!(t.display_secs(), 10);
        t.start();
        assert!(!t.tick(4.0));
        assert_eq!(t.display_secs(), 6);
        assert!(t.tick(6.5));
        assert!(t.is_finished());
        assert!(!t.is_running());
        assert_eq!(t.display_secs(), 0);
        assert!(t.alert_pulse_alpha() >= 0.0);

        // 2. Pomodoro work -> break auto-switch
        t.set_mode(TimerMode::Pomodoro);
        t.sync_config(&TimerWidgetConfig {
            mode: TimerMode::Pomodoro,
            pomodoro_work_mins: 1,
            pomodoro_break_mins: 1,
            ..Default::default()
        });
        assert!(!t.is_pomodoro_break());
        t.start();
        assert!(t.tick(60.0));
        assert!(t.is_pomodoro_break());
        assert!(t.is_running());
        assert_eq!(t.display_secs(), 60);

        // 3. Stopwatch counts upward
        t.set_mode(TimerMode::Stopwatch);
        t.start();
        assert!(!t.tick(12.2));
        assert_eq!(t.display_secs(), 12);
    }

    #[test]
    fn sparkline_history_wraps_at_capacity() {
        let mut h: SparklineHistory<4> = SparklineHistory::new();
        for i in 1..=6 {
            h.push(i as f32);
        }
        assert_eq!(h.len(), 4);
        assert_eq!(h.samples(), vec![3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn direct2d_offscreen_smoke_renders_all_styles_palettes_effects_and_31_templates_at_125_dpi() {
        use rwe_core::{
            AudioVisualizerMode, ClockTemplate, MusicTemplate, NetworkBatteryTemplate,
            SystemMonitorTemplate, TimerTemplate, WeatherTemplate, WidgetAccentTheme,
            WidgetSurfaceEffect,
        };

        let canvas = DesktopD2dCanvas::create().expect("DesktopD2dCanvas::create");
        let dpi: u32 = 120; // 125% DPI
        let anim_t: f32 = 2.35;
        let audio_energy: f32 = 0.62;

        let smtc = SmtcSnapshot {
            has_session: true,
            title: "Midnight City (Synthwave Remix)".to_string(),
            artist: "Sora Aura Studio".to_string(),
            album: "Neon Nights".to_string(),
            is_playing: true,
            position_secs: 92.0,
            duration_secs: 245.0,
            thumbnail_bgra: None,
            thumbnail_key: 0,
            sampled_at: None,
        };
        let weather = WeatherSnapshot {
            city_name: "Ho Chi Minh".to_string(),
            temp_c: 31.0,
            apparent_c: 35.0,
            humidity_pct: 68,
            wind_kmh: 14.0,
            weather_code: 2,
            is_day: true,
            condition_label: "Partly Cloudy".to_string(),
            icon: WeatherIconKind::PartlyCloudy,
            hourly: vec![
                HourlyForecastPoint {
                    hour_label: "14:00".into(),
                    temp_c: 32.0,
                    weather_code: 2,
                    icon: WeatherIconKind::PartlyCloudy,
                },
                HourlyForecastPoint {
                    hour_label: "15:00".into(),
                    temp_c: 31.0,
                    weather_code: 61,
                    icon: WeatherIconKind::Rain,
                },
                HourlyForecastPoint {
                    hour_label: "16:00".into(),
                    temp_c: 29.0,
                    weather_code: 95,
                    icon: WeatherIconKind::Thunderstorm,
                },
                HourlyForecastPoint {
                    hour_label: "17:00".into(),
                    temp_c: 28.0,
                    weather_code: 0,
                    icon: WeatherIconKind::ClearNight,
                },
            ],
            fetched_unix_secs: 1_700_000_000,
            is_cached: false,
        };
        let metrics = SystemMetricsSnapshot {
            cpu_percent: 42.0,
            ram_percent: 64,
            ram_used_bytes: 20 * 1024 * 1024 * 1024,
            ram_total_bytes: 32 * 1024 * 1024 * 1024,
            net_down_bps: 1_500_000,
            net_up_bps: 320_000,
            net_session_rx_bytes: 450 * 1024 * 1024,
            net_session_tx_bytes: 82 * 1024 * 1024,
            battery_percent: Some(84),
            battery_life_secs: Some(9_600),
            battery_charging: true,
            on_ac_power: true,
        };
        let telemetry = DaemonTelemetry {
            vram_bytes: 210 * 1024 * 1024,
            ..Default::default()
        };
        let audio = AudioSpectrumSnapshot {
            bands_32: [0.55; 32],
            bands_16: [0.55; 16],
            peak_rms: 0.25,
            is_silent: false,
            active: true,
        };
        let peaks = [0.75f32; 32];
        let base_cfg = DesktopWidgetsSettings::default();
        let timer = TimerRuntimeState::from_config(&base_cfg.timer);
        let hist: Vec<f32> = (0..60).map(|i| (i as f32 * 1.5) % 100.0).collect();

        let render_and_assert = |kind: DesktopWidgetKind,
                                 cfg: &DesktopWidgetsSettings,
                                 inst: &DesktopWidgetInstanceConfig,
                                 tag: &str| {
            let (base_w, base_h) = base_widget_size_dip(kind, cfg);
            let factor = (dpi as f32 / 96.0) * inst.scale;
            let w_px = (base_w * factor).round() as i32;
            let h_px = (base_h * factor).round() as i32;

            let dib = WidgetDib::new(w_px, h_px).expect("WidgetDib::new");
            canvas
                .begin_frame(&dib, dpi, inst.scale)
                .expect("Direct2D begin_frame");

            let palette = resolve_widget_palette(inst.accent_theme);
            let _zones = match kind {
                DesktopWidgetKind::Music => music::render(
                    &canvas,
                    inst,
                    &cfg.music,
                    &palette,
                    anim_t,
                    audio_energy,
                    &audio.bands_32,
                    audio.is_silent,
                    &smtc,
                    dpi,
                    true,
                    Some(1),
                ),
                DesktopWidgetKind::ClockCalendar => clock_calendar::render(
                    &canvas,
                    inst,
                    &cfg.clock,
                    &palette,
                    anim_t,
                    audio_energy,
                    0,
                    dpi,
                    false,
                    None,
                ),
                DesktopWidgetKind::Weather => weather::render(
                    &canvas,
                    inst,
                    &cfg.weather,
                    &palette,
                    anim_t,
                    audio_energy,
                    Some(&weather),
                    dpi,
                    true,
                    None,
                ),
                DesktopWidgetKind::SystemMonitor => system_monitor::render(
                    &canvas,
                    inst,
                    &cfg.system_monitor,
                    &palette,
                    anim_t,
                    audio_energy,
                    &metrics,
                    &telemetry,
                    &hist,
                    &hist,
                    false,
                ),
                DesktopWidgetKind::AudioVisualizer => audio_visualizer::render(
                    &canvas,
                    inst,
                    &cfg.audio_visualizer,
                    &palette,
                    anim_t,
                    audio_energy,
                    &audio,
                    &peaks,
                    false,
                ),
                DesktopWidgetKind::NetworkBattery => network_battery::render(
                    &canvas,
                    inst,
                    &cfg.network_battery,
                    &palette,
                    anim_t,
                    audio_energy,
                    &metrics,
                    &hist,
                    &hist,
                    false,
                ),
                DesktopWidgetKind::CountdownTimer => countdown_timer::render(
                    &canvas,
                    inst,
                    &cfg.timer,
                    &palette,
                    anim_t,
                    audio_energy,
                    &timer,
                    dpi,
                    true,
                    Some(0),
                ),
            };

            canvas.end_frame().expect("Direct2D end_frame");

            let non_zero_alpha = dib
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(
                non_zero_alpha > 100,
                "widget {kind} ({tag}) at 125% DPI rendered empty ({non_zero_alpha} non-transparent px)"
            );
        };

        // 1. All 5 DesktopWidgetStyle variants across all 7 widgets
        for (idx, style) in DesktopWidgetStyle::ALL.into_iter().enumerate() {
            for kind in DesktopWidgetKind::ALL {
                let mut inst = DesktopWidgetInstanceConfig::default_for(kind);
                inst.enabled = true;
                inst.style = style;
                inst.accent_theme = WidgetAccentTheme::ALL[idx % WidgetAccentTheme::ALL.len()];
                inst.surface_effect =
                    WidgetSurfaceEffect::ALL[idx % WidgetSurfaceEffect::ALL.len()];
                render_and_assert(kind, &base_cfg, &inst, &format!("style={style}"));
            }
        }

        // 2. All 6 WidgetAccentTheme palettes × all 4 WidgetSurfaceEffect effects
        for accent in WidgetAccentTheme::ALL {
            for effect in WidgetSurfaceEffect::ALL {
                let mut inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::ClockCalendar);
                inst.enabled = true;
                inst.style = DesktopWidgetStyle::LiquidAurora;
                inst.accent_theme = accent;
                inst.surface_effect = effect;
                render_and_assert(
                    DesktopWidgetKind::ClockCalendar,
                    &base_cfg,
                    &inst,
                    &format!("accent={accent},effect={effect}"),
                );
            }
        }

        // 3. All 31 bespoke widget templates/modes across all 7 widgets (including all 10 Editorial v3 templates)
        let mut templates_tested = 0usize;

        for tpl in ClockTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.clock.template = tpl;
            if tpl == ClockTemplate::WideDayQuote {
                cfg.clock.custom_quote = "Stay calm, build something timeless.".to_string();
            }
            let mut inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::ClockCalendar);
            inst.enabled = true;
            inst.style = if matches!(
                tpl,
                ClockTemplate::EditorialPoster
                    | ClockTemplate::ScriptOverlap
                    | ClockTemplate::WideDayQuote
                    | ClockTemplate::VerticalEditorial
            ) {
                DesktopWidgetStyle::MinimalFloating
            } else {
                DesktopWidgetStyle::CyberHud
            };
            render_and_assert(
                DesktopWidgetKind::ClockCalendar,
                &cfg,
                &inst,
                &format!("clock={tpl}"),
            );
            templates_tested += 1;
        }
        for tpl in MusicTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.music.template = tpl;
            let mut inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::Music);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::LiquidAurora;
            render_and_assert(
                DesktopWidgetKind::Music,
                &cfg,
                &inst,
                &format!("music={tpl}"),
            );
            templates_tested += 1;
        }
        for tpl in SystemMonitorTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.system_monitor.template = tpl;
            let mut inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::SystemMonitor);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::NeonOutline;
            render_and_assert(
                DesktopWidgetKind::SystemMonitor,
                &cfg,
                &inst,
                &format!("sysmon={tpl}"),
            );
            templates_tested += 1;
        }
        for mode in AudioVisualizerMode::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.audio_visualizer.mode = mode;
            let mut inst =
                DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::AudioVisualizer);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::ObsidianGlass;
            render_and_assert(
                DesktopWidgetKind::AudioVisualizer,
                &cfg,
                &inst,
                &format!("audio={mode}"),
            );
            templates_tested += 1;
        }
        for tpl in WeatherTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.weather.template = tpl;
            let mut inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::Weather);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::MinimalFloating;
            render_and_assert(
                DesktopWidgetKind::Weather,
                &cfg,
                &inst,
                &format!("weather={tpl}"),
            );
            templates_tested += 1;
        }
        for tpl in NetworkBatteryTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.network_battery.template = tpl;
            let mut inst =
                DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::NetworkBattery);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::CyberHud;
            render_and_assert(
                DesktopWidgetKind::NetworkBattery,
                &cfg,
                &inst,
                &format!("netbat={tpl}"),
            );
            templates_tested += 1;
        }
        for tpl in TimerTemplate::ALL {
            let mut cfg = DesktopWidgetsSettings::default();
            cfg.timer.template = tpl;
            let mut inst =
                DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::CountdownTimer);
            inst.enabled = true;
            inst.style = DesktopWidgetStyle::NeonOutline;
            render_and_assert(
                DesktopWidgetKind::CountdownTimer,
                &cfg,
                &inst,
                &format!("timer={tpl}"),
            );
            templates_tested += 1;
        }

        assert_eq!(templates_tested, 31, "must smoke-render all 31 bespoke templates/modes");

        // 4. Also smoke-render SpectrumDeck in silent state & MinimalFloating across editorial presets
        let mut silent_cfg = DesktopWidgetsSettings::default();
        assert!(silent_cfg.apply_preset("anime_editorial"));
        let music_inst = silent_cfg.instance(DesktopWidgetKind::Music).unwrap().clone();
        let (bw, bh) = base_widget_size_dip(DesktopWidgetKind::Music, &silent_cfg);
        let factor = (dpi as f32 / 96.0) * music_inst.scale;
        let silent_dib = WidgetDib::new((bw * factor).round() as i32, (bh * factor).round() as i32)
            .expect("WidgetDib::new");
        canvas
            .begin_frame(&silent_dib, dpi, music_inst.scale)
            .expect("Direct2D begin_frame");
        let palette = resolve_widget_palette(music_inst.accent_theme);
        let zones = music::render(
            &canvas,
            &music_inst,
            &silent_cfg.music,
            &palette,
            anim_t,
            0.0,
            &[0.0; 32],
            true,
            &smtc,
            dpi,
            false,
            None,
        );
        canvas.end_frame().expect("Direct2D end_frame");
        assert_eq!(zones.len(), 3, "SpectrumDeck must expose 3 interactive transport hit zones");
        let non_zero_alpha = silent_dib
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(non_zero_alpha > 100, "silent SpectrumDeck must render non-empty pixels");
    }

    #[test]
    fn fast_anim_pacing_sleeps_when_static_or_occluded_and_wakes_for_effects() {
        let mut mgr = DesktopWidgetManager::new(std::env::temp_dir());
        let mut cfg = DesktopWidgetsSettings::default();
        let monitors = vec![MonitorInfo {
            monitor_key: "mon-1".into(),
            layout_key: "layout-1".into(),
            friendly_name: "Primary".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1040,
            dpi_scale: 1.0,
            refresh_hz: 60,
            is_primary: true,
            adapter_luid: None,
        }];
        let quns = UserNotificationState::AcceptsNotifications;

        // 1. Static ObsidianGlass with Effect::None -> 0 extra FPS
        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).enabled = true;
        assert!(!mgr.needs_fast_anim_tick(&cfg, &monitors, &[], quns));

        // 2. Enabling BreathingGlow or BorderShimmer wakes fast anim tick
        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).surface_effect =
            WidgetSurfaceEffect::BreathingGlow;
        assert!(mgr.needs_fast_anim_tick(&cfg, &monitors, &[], quns));

        // 3. Fullscreen/maximized occlusion immediately drops back to sleep (0 FPS)
        let maximized_app = vec![DesktopWindowInfo {
            hwnd: 1,
            pid: 100,
            process_name: Some("chrome.exe".into()),
            window_title: "Browser".into(),
            class_name: "Chrome_WidgetWin_1".into(),
            rect: PhysicalRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            monitor_key: Some("mon-1".into()),
            is_focused: true,
            is_maximized: true,
            is_playing_audio: false,
            z_order: 0,
        }];
        assert!(!mgr.needs_fast_anim_tick(&cfg, &monitors, &maximized_app, quns));

        // 4. VinylSpin only animates while actually playing
        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).surface_effect =
            WidgetSurfaceEffect::None;
        cfg.instance_mut(DesktopWidgetKind::Music).enabled = true;
        cfg.music.template = MusicTemplate::VinylSpin;
        mgr.last_smtc.is_playing = false;
        assert!(!mgr.needs_fast_anim_tick(&cfg, &monitors, &[], quns));
        mgr.last_smtc.is_playing = true;
        assert!(mgr.needs_fast_anim_tick(&cfg, &monitors, &[], quns));

        // 5. SpectrumDeck animates ONLY when audio is live (0 FPS when silent!)
        cfg.music.template = MusicTemplate::SpectrumDeck;
        let music_inst = cfg.instance(DesktopWidgetKind::Music).unwrap();
        assert!(!mgr.widget_needs_fast_anim(music_inst, &cfg, false));
        assert!(mgr.widget_needs_fast_anim(music_inst, &cfg, true));
    }

    #[test]
    fn drag_state_zorder_capture_loss_and_global_layout_locked_behavior() {
        let mut mgr = DesktopWidgetManager::new(std::env::temp_dir());
        let mut cfg = DesktopWidgetsSettings::default();
        let monitors = vec![MonitorInfo {
            monitor_key: "mon-1".into(),
            layout_key: "layout-1".into(),
            friendly_name: "Primary".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            work_x: 0,
            work_y: 0,
            work_width: 1920,
            work_height: 1040,
            dpi_scale: 1.0,
            refresh_hz: 60,
            is_primary: true,
            adapter_luid: None,
        }];

        assert!(!mgr.is_any_dragging());
        assert!(!mgr.global_layout_locked);

        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).enabled = true;
        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).locked = false;
        mgr.apply_settings(&cfg, &monitors, false);

        let hwnd = mgr
            .windows
            .get(&DesktopWidgetKind::ClockCalendar)
            .expect("ClockCalendar widget window created")
            .hwnd;
        let key = hwnd.0 as isize;

        let is_wnd_locked = || {
            WIDGET_WINDOWS.with(|m| m.borrow().get(&key).map(|s| s.locked).unwrap_or(false))
        };

        // 1. Global layout lock (`cfg.layout_locked`) overrides individual `inst.locked = false`
        //    both live via `set_global_layout_locked` and across `apply_settings`.
        assert!(!is_wnd_locked());
        cfg.layout_locked = true;
        mgr.apply_settings(&cfg, &monitors, false);
        assert!(mgr.global_layout_locked);
        assert!(is_wnd_locked());

        // Clearing `cfg.layout_locked` via `apply_settings` restores individual `inst.locked` state.
        cfg.layout_locked = false;
        mgr.apply_settings(&cfg, &monitors, false);
        assert!(!mgr.global_layout_locked);
        assert!(!is_wnd_locked());

        // Direct live toggle also updates all windows immediately.
        mgr.set_global_layout_locked(true);
        assert!(is_wnd_locked());
        mgr.set_global_layout_locked(false);
        assert!(!is_wnd_locked());

        // Individual `inst.locked = true` remains locked even when `global_layout_locked = false`.
        cfg.instance_mut(DesktopWidgetKind::ClockCalendar).locked = true;
        mgr.apply_settings(&cfg, &monitors, false);
        assert!(is_wnd_locked());
        mgr.set_global_layout_locked(false);
        assert!(is_wnd_locked());

        // 2. Active drag state reported by `is_any_dragging()`, skips Z-order pinning in `WM_WINDOWPOSCHANGING`.
        assert!(!mgr.is_any_dragging());
        WIDGET_WINDOWS.with(|m| {
            let mut map = m.borrow_mut();
            let st = map.get_mut(&key).unwrap();
            st.dragging = true;
            st.last_drag_pos = (100, 120);
        });
        assert!(mgr.is_any_dragging());

        let mut wp_dragging = WINDOWPOS {
            hwnd,
            hwndInsertAfter: HWND(std::ptr::null_mut()),
            x: 140,
            y: 160,
            cx: 200,
            cy: 100,
            flags: SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        };
        unsafe {
            let _ = desktop_widget_wnd_proc(
                hwnd,
                WM_WINDOWPOSCHANGING,
                WPARAM(0),
                LPARAM(&mut wp_dragging as *mut WINDOWPOS as isize),
            );
        }
        assert_ne!(
            wp_dragging.hwndInsertAfter, HWND_BOTTOM,
            "WM_WINDOWPOSCHANGING must NOT force HWND_BOTTOM while dragging"
        );
        assert_ne!(
            wp_dragging.flags.0 & SWP_NOZORDER.0,
            0,
            "SWP_NOZORDER must stay preserved while dragging"
        );

        // 3. `WM_CAPTURECHANGED` cleanly exits drag mode and queues final position commit.
        unsafe {
            let _ = desktop_widget_wnd_proc(hwnd, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
        }
        assert!(!mgr.is_any_dragging());
        let has_pending_commit = WIDGET_WINDOWS.with(|m| {
            m.borrow()
                .get(&key)
                .is_some_and(|s| s.pending_drag_end.is_some())
        });
        assert!(
            has_pending_commit,
            "WM_CAPTURECHANGED must queue pending_drag_end so position commits cleanly"
        );

        // 4. Once drag ends, `WM_WINDOWPOSCHANGING` resumes pinning `!always_on_top` widgets to `HWND_BOTTOM`.
        let mut wp_idle = WINDOWPOS {
            hwnd,
            hwndInsertAfter: HWND(std::ptr::null_mut()),
            x: 140,
            y: 160,
            cx: 200,
            cy: 100,
            flags: SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        };
        unsafe {
            let _ = desktop_widget_wnd_proc(
                hwnd,
                WM_WINDOWPOSCHANGING,
                WPARAM(0),
                LPARAM(&mut wp_idle as *mut WINDOWPOS as isize),
            );
        }
        assert_eq!(wp_idle.hwndInsertAfter, HWND_BOTTOM);
        assert_eq!(wp_idle.flags.0 & SWP_NOZORDER.0, 0);

        mgr.shutdown();
        assert!(!mgr.is_any_dragging());
    }

    #[test]
    fn direct2d_offscreen_declarative_package_renders_at_125_dpi() {
        use std::collections::BTreeMap;
        use rwe_core::widget_pkg::{
            AnimationEasing, AnimationTrigger, ChartStyle, LayerKind, LayerNode, ProgressStyle,
            ShapeKind, WidgetAnimation, WidgetBinding, WidgetCategory, WidgetManifest,
            WidgetPackage, WidgetPermission, WidgetPropertyDef, WidgetPropertyKind,
            WidgetStyleTokens, scan_installed_packages,
        };

        let canvas = DesktopD2dCanvas::create().expect("DesktopD2dCanvas::create");
        let dpi: u32 = 120; // 125% DPI

        let pkg = WidgetPackage {
            manifest: WidgetManifest {
                id: "sora-declarative-smoke".into(),
                name_vi: "Gói Smoke Declarative".into(),
                name_en: "Declarative Smoke Package".into(),
                description_vi: "Kiểm thử tất cả layer".into(),
                description_en: "Tests all declarative layers".into(),
                category: WidgetCategory::System,
                author: "Sora Aura".into(),
                version: "1.0.0".into(),
                license: "MIT".into(),
                default_width: 340,
                default_height: 200,
                min_width: 200,
                min_height: 120,
                legacy_kind: None,
                legacy_template: None,
                permissions: vec![
                    WidgetPermission::SystemStats,
                    WidgetPermission::Audio,
                    WidgetPermission::Media,
                    WidgetPermission::Network,
                ],
            },
            style: WidgetStyleTokens::default(),
            layout: LayerNode {
                id: "root".into(),
                kind: LayerKind::Group,
                width: 340.0,
                height: 200.0,
                children: vec![
                    LayerNode {
                        id: "bg".into(),
                        kind: LayerKind::Gradient,
                        width: 340.0,
                        height: 200.0,
                        radius: Some(16.0),
                        gradient_start: Some("$bg_top".into()),
                        gradient_end: Some("$bg_bottom".into()),
                        stroke: Some("$accent".into()),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "title".into(),
                        kind: LayerKind::Text,
                        x: 16.0,
                        y: 12.0,
                        width: 220.0,
                        height: 28.0,
                        text: Some("Sora Aura".into()),
                        font_size: Some(18.0),
                        font_weight: Some(700),
                        fill: Some("$text_primary".into()),
                        tabular: true,
                        ..Default::default()
                    },
                    LayerNode {
                        id: "lunar".into(),
                        kind: LayerKind::Text,
                        x: 16.0,
                        y: 42.0,
                        width: 220.0,
                        height: 18.0,
                        text: Some("Lunar".into()),
                        font_size: Some(11.0),
                        fill: Some("$text_muted".into()),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "dial_ticks".into(),
                        kind: LayerKind::Shape,
                        shape: Some(ShapeKind::TickRing),
                        x: 256.0,
                        y: 14.0,
                        width: 68.0,
                        height: 68.0,
                        stroke: Some("$accent_secondary".into()),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "dial_needle".into(),
                        kind: LayerKind::Shape,
                        shape: Some(ShapeKind::Needle),
                        x: 256.0,
                        y: 14.0,
                        width: 68.0,
                        height: 68.0,
                        stroke: Some("$accent".into()),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "cpu_bar".into(),
                        kind: LayerKind::Progress,
                        progress_style: Some(ProgressStyle::Bar),
                        x: 16.0,
                        y: 72.0,
                        width: 220.0,
                        height: 8.0,
                        progress_value: Some(0.5),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "ram_ring".into(),
                        kind: LayerKind::Progress,
                        progress_style: Some(ProgressStyle::Ring),
                        x: 16.0,
                        y: 90.0,
                        width: 44.0,
                        height: 44.0,
                        progress_value: Some(0.64),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "seg_bar".into(),
                        kind: LayerKind::Progress,
                        progress_style: Some(ProgressStyle::Segmented),
                        x: 72.0,
                        y: 94.0,
                        width: 164.0,
                        height: 10.0,
                        progress_value: Some(0.75),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "spark".into(),
                        kind: LayerKind::Chart,
                        chart_style: Some(ChartStyle::Sparkline),
                        chart_source: Some("system.cpu".into()),
                        x: 72.0,
                        y: 112.0,
                        width: 164.0,
                        height: 32.0,
                        ..Default::default()
                    },
                    LayerNode {
                        id: "bars".into(),
                        kind: LayerKind::Chart,
                        chart_style: Some(ChartStyle::Bars),
                        chart_source: Some("audio.bands".into()),
                        x: 16.0,
                        y: 150.0,
                        width: 220.0,
                        height: 36.0,
                        ..Default::default()
                    },
                    LayerNode {
                        id: "cover".into(),
                        kind: LayerKind::Image,
                        image_source: Some("media.thumbnail".into()),
                        x: 256.0,
                        y: 96.0,
                        width: 68.0,
                        height: 52.0,
                        radius: Some(8.0),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "play_btn".into(),
                        kind: LayerKind::HitZone,
                        x: 256.0,
                        y: 156.0,
                        width: 68.0,
                        height: 28.0,
                        action: Some("media.play_pause".into()),
                        text: Some("PLAY".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            properties: vec![WidgetPropertyDef {
                key: "accent_boost".into(),
                label_vi: "Tăng sáng".into(),
                label_en: "Accent Boost".into(),
                kind: WidgetPropertyKind::Slider,
                default: serde_json::json!(1.0),
                min: Some(0.5),
                max: Some(1.5),
                step: Some(0.1),
                options: Vec::new(),
            }],
            bindings: vec![
                WidgetBinding {
                    target_layer: "title".into(),
                    property: "text".into(),
                    expr: "time.hhmm + ' · CPU ' + fmt0(system.cpu_pct) + '%'".into(),
                },
                WidgetBinding {
                    target_layer: "lunar".into(),
                    property: "text".into(),
                    expr: "date.lunar_label".into(),
                },
                WidgetBinding {
                    target_layer: "dial_needle".into(),
                    property: "rotation_deg".into(),
                    expr: "time.minute_angle".into(),
                },
                WidgetBinding {
                    target_layer: "cpu_bar".into(),
                    property: "progress_value".into(),
                    expr: "clamp(system.cpu_pct / 100, 0, 1)".into(),
                },
            ],
            animations: vec![WidgetAnimation {
                target_layer: "title".into(),
                property: "opacity".into(),
                trigger: AnimationTrigger::Time,
                duration_ms: 2000,
                easing: AnimationEasing::Pulse,
                from: serde_json::json!(0.85),
                to: serde_json::json!(1.0),
                repeat: true,
            }],
            source_dir: None,
            assets: BTreeMap::new(),
            preview_png: None,
            blake3_hex: "a".repeat(64),
            signed: false,
            warnings: Vec::new(),
            is_builtin: false,
        };

        let metrics = SystemMetricsSnapshot {
            cpu_percent: 48.0,
            ram_percent: 62,
            ram_used_bytes: 16 * 1024 * 1024 * 1024,
            ram_total_bytes: 32 * 1024 * 1024 * 1024,
            net_down_bps: 2_400_000,
            net_up_bps: 512_000,
            battery_percent: Some(90),
            on_ac_power: true,
            ..Default::default()
        };
        let telemetry = DaemonTelemetry::default();
        let smtc = SmtcSnapshot {
            has_session: true,
            title: "Aurora".into(),
            artist: "Sora".into(),
            is_playing: true,
            position_secs: 30.0,
            duration_secs: 180.0,
            ..Default::default()
        };
        let audio = AudioSpectrumSnapshot {
            bands_32: [0.45; 32],
            bands_16: [0.45; 16],
            peak_rms: 0.22,
            is_silent: false,
            active: true,
        };
        let peaks = [0.65f32; 32];
        let timer = TimerRuntimeState::default();
        let hist: Vec<f32> = (0..32).map(|i| (i as f32 * 3.0) % 100.0).collect();
        let inst = DesktopWidgetInstanceConfig::default_for(DesktopWidgetKind::SystemMonitor);
        let palette = resolve_widget_palette(inst.accent_theme);

        let ctx = WidgetDataContext::build(
            &pkg,
            None,
            &metrics,
            &telemetry,
            &smtc,
            &audio,
            None,
            &timer,
            &hist,
            &hist,
            &hist,
            &hist,
            &audio.bands_32,
            &peaks,
            1.25,
            true,
            false,
        );

        let factor = (dpi as f32 / 96.0) * inst.scale;
        let w_px = (pkg.manifest.default_width as f32 * factor).round() as i32;
        let h_px = (pkg.manifest.default_height as f32 * factor).round() as i32;
        let dib = WidgetDib::new(w_px, h_px).expect("WidgetDib::new");
        canvas.begin_frame(&dib, dpi, inst.scale).expect("begin_frame");
        let zones = declarative::render_package(&canvas, &pkg, &inst, &palette, &ctx, dpi, true, Some(0));
        canvas.end_frame().expect("end_frame");

        assert_eq!(zones.len(), 1);
        assert_eq!(zones[0].action, WidgetActionKind::Media(DesktopMediaAction::PlayPause));
        let non_zero_alpha = dib
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count();
        assert!(
            non_zero_alpha > 500,
            "declarative package at 125% DPI rendered too few pixels ({non_zero_alpha})"
        );

        // Fingerprint determinism check
        let fp1 = declarative::compute_render_fingerprint(&pkg, &inst, &ctx, dpi, true, Some(0));
        let fp2 = declarative::compute_render_fingerprint(&pkg, &inst, &ctx, dpi, true, Some(0));
        assert_eq!(fp1, fp2);

        // If `assets/widgets/` exists in repo root, render ALL packages found there at 125% DPI!
        let repo_widgets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("widgets");
        if repo_widgets_dir.is_dir() {
            let pkgs = scan_installed_packages(&repo_widgets_dir);
            for repo_pkg in &pkgs {
                let r_ctx = WidgetDataContext::build(
                    repo_pkg,
                    None,
                    &metrics,
                    &telemetry,
                    &smtc,
                    &audio,
                    None,
                    &timer,
                    &hist,
                    &hist,
                    &hist,
                    &hist,
                    &audio.bands_32,
                    &peaks,
                    1.25,
                    false,
                    false,
                );
                let rw = (repo_pkg.manifest.default_width as f32 * factor).round().max(32.0) as i32;
                let rh = (repo_pkg.manifest.default_height as f32 * factor).round().max(32.0) as i32;
                let r_dib = WidgetDib::new(rw, rh).expect("WidgetDib::new");
                canvas.begin_frame(&r_dib, dpi, inst.scale).expect("begin_frame");
                let _ = declarative::render_package(&canvas, repo_pkg, &inst, &palette, &r_ctx, dpi, false, None);
                canvas.end_frame().expect("end_frame");
                let px_count = r_dib
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] > 0)
                    .count();
                assert!(
                    px_count > 100,
                    "repo widget package `{}` rendered empty at 125% DPI ({px_count} px)",
                    repo_pkg.manifest.id
                );
            }
        }
    }
}
