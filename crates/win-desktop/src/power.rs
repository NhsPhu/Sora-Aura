use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    SYSTEM_POWER_STATUS, UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, GetSystemMetrics, PBT_APMPOWERSTATUSCHANGE,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    SM_REMOTESESSION, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT,
    WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows_core::GUID;

/// Standard Windows `GUID_CONSOLE_DISPLAY_STATE` (`{6FE69556-704A-47A0-8F24-C28D936FDA47}`).
/// Data payload `DWORD`: `0` = Display Off, `1` = Display On, `2` = Display Dimmed.
pub const GUID_CONSOLE_DISPLAY_STATE: GUID =
    GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

/// Snapshot of system power, Battery Saver, RDP, session lock, display, and sleep state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PowerSnapshot {
    /// True when AC power is offline (`ACLineStatus == 0`).
    pub on_battery: bool,
    /// True when Windows Energy / Battery Saver is active (`(SystemStatusFlag & 1) != 0`).
    pub battery_saver: bool,
    /// True when running inside a Remote Desktop session (`GetSystemMetrics(SM_REMOTESESSION) != 0`).
    pub is_rdp: bool,
    /// True while the user workstation session is locked (`WTS_SESSION_LOCK`).
    pub is_locked: bool,
    /// True when the console monitor is powered off (`GUID_CONSOLE_DISPLAY_STATE == 0`).
    pub display_off: bool,
    /// True between `PBT_APMSUSPEND` and `PBT_APMRESUMEAUTOMATIC`.
    pub is_suspended: bool,
}

impl PowerSnapshot {
    /// Returns `true` when the system is sleeping, locked, or display is off.
    pub const fn is_sleep_or_locked(&self) -> bool {
        self.is_suspended || self.is_locked || self.display_off
    }

    /// Returns `true` when either running on battery OR Windows Battery Saver is enabled.
    pub const fn is_battery_or_saver(&self) -> bool {
        self.on_battery || self.battery_saver
    }
}

/// Platform-independent power/session transition events for deterministic state machine testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    PowerStatusChanged { on_battery: bool, battery_saver: bool },
    Suspended,
    Resumed,
    SessionLocked,
    SessionUnlocked,
    DisplayStateChanged { display_off: bool },
    RdpStateChanged { is_rdp: bool },
}

/// Pure transition reducer updating a [`PowerSnapshot`]. Returns `true` if any field changed.
pub fn apply_power_event(snapshot: &mut PowerSnapshot, event: PowerEvent) -> bool {
    let prev = *snapshot;
    match event {
        PowerEvent::PowerStatusChanged {
            on_battery,
            battery_saver,
        } => {
            snapshot.on_battery = on_battery;
            snapshot.battery_saver = battery_saver;
        }
        PowerEvent::Suspended => {
            snapshot.is_suspended = true;
        }
        PowerEvent::Resumed => {
            snapshot.is_suspended = false;
        }
        PowerEvent::SessionLocked => {
            snapshot.is_locked = true;
        }
        PowerEvent::SessionUnlocked => {
            snapshot.is_locked = false;
        }
        PowerEvent::DisplayStateChanged { display_off } => {
            snapshot.display_off = display_off;
        }
        PowerEvent::RdpStateChanged { is_rdp } => {
            snapshot.is_rdp = is_rdp;
        }
    }
    *snapshot != prev
}

/// Parses raw Win32 `ACLineStatus` and `SystemStatusFlag` bytes from `SYSTEM_POWER_STATUS`.
pub const fn parse_system_power_flags(ac_line_status: u8, system_status_flag: u8) -> (bool, bool) {
    let on_battery = ac_line_status == 0;
    let battery_saver = (system_status_flag & 1) != 0;
    (on_battery, battery_saver)
}

/// Queries live Windows AC/battery state (`ACLineStatus`), Windows Battery Saver
/// (`SystemStatusFlag`), and Remote Desktop session status (`SM_REMOTESESSION`).
pub fn query_power_status() -> PowerSnapshot {
    let mut status = SYSTEM_POWER_STATUS::default();
    let (on_battery, battery_saver) = if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
        parse_system_power_flags(status.ACLineStatus, status.SystemStatusFlag)
    } else {
        (false, false)
    };

    let is_rdp = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;

    PowerSnapshot {
        on_battery,
        battery_saver,
        is_rdp,
        is_locked: false,
        display_off: false,
        is_suspended: false,
    }
}

/// Stateful Win32 power & session notification watcher for `SoraAuraDaemon`'s message window.
///
/// Subscribes to `WTSRegisterSessionNotification` (session lock/unlock/RDP) and
/// `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)` (display power off/on), and
/// cleanly unregisters both on `Drop`.
#[derive(Debug)]
pub struct PowerWatcher {
    snapshot: PowerSnapshot,
    wts_hwnd: Option<isize>,
    display_notify: Option<isize>,
}

impl Default for PowerWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl PowerWatcher {
    /// Creates a watcher initialized with the current live [`query_power_status`] snapshot.
    pub fn new() -> Self {
        Self {
            snapshot: query_power_status(),
            wts_hwnd: None,
            display_notify: None,
        }
    }

    /// Creates a headless watcher with an explicit initial snapshot (for unit tests).
    pub fn with_snapshot(snapshot: PowerSnapshot) -> Self {
        Self {
            snapshot,
            wts_hwnd: None,
            display_notify: None,
        }
    }

    /// Returns the latest tracked [`PowerSnapshot`].
    pub fn snapshot(&self) -> PowerSnapshot {
        self.snapshot
    }

    /// Refreshes battery, Battery Saver, and RDP flags directly from Windows while preserving
    /// event-driven lock/display/suspend state.
    pub fn refresh_polled_flags(&mut self) -> bool {
        let live = query_power_status();
        let changed_power = apply_power_event(
            &mut self.snapshot,
            PowerEvent::PowerStatusChanged {
                on_battery: live.on_battery,
                battery_saver: live.battery_saver,
            },
        );
        let changed_rdp = apply_power_event(
            &mut self.snapshot,
            PowerEvent::RdpStateChanged {
                is_rdp: live.is_rdp,
            },
        );
        changed_power || changed_rdp
    }

    /// Registers a daemon message-only/hidden HWND to receive `WM_WTSSESSION_CHANGE` and
    /// `PBT_POWERSETTINGCHANGE` (`GUID_CONSOLE_DISPLAY_STATE`) notifications.
    pub fn register_window(&mut self, hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        self.unregister();

        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            if let Err(err) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
                warn!(code = err.code().0, "WTSRegisterSessionNotification failed");
            } else {
                self.wts_hwnd = Some(hwnd_raw);
            }

            match RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ) {
                Ok(handle) if handle.0 != 0 => {
                    self.display_notify = Some(handle.0);
                }
                Ok(_) => {}
                Err(err) => {
                    warn!(
                        code = err.code().0,
                        "RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE) failed"
                    );
                }
            }
        }
    }

    /// Unregisters any active WTS and power setting notifications.
    pub fn unregister(&mut self) {
        if let Some(notify) = self.display_notify.take() {
            unsafe {
                let _ = UnregisterPowerSettingNotification(HPOWERNOTIFY(notify));
            }
        }
        if let Some(hwnd_raw) = self.wts_hwnd.take() {
            unsafe {
                let _ = WTSUnRegisterSessionNotification(HWND(hwnd_raw as *mut c_void));
            }
        }
    }

    /// Processes a Win32 window message (`WM_POWERBROADCAST` / `WM_WTSSESSION_CHANGE`).
    /// Returns `true` if [`PowerSnapshot`] changed.
    pub fn handle_window_message(&mut self, msg: u32, wparam: usize, lparam: isize) -> bool {
        match msg {
            WM_POWERBROADCAST => match wparam as u32 {
                PBT_APMSUSPEND => {
                    debug!("Received PBT_APMSUSPEND");
                    apply_power_event(&mut self.snapshot, PowerEvent::Suspended)
                }
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                    debug!("Received PBT_APMRESUME");
                    let a = apply_power_event(&mut self.snapshot, PowerEvent::Resumed);
                    let b = self.refresh_polled_flags();
                    a || b
                }
                PBT_APMPOWERSTATUSCHANGE => {
                    debug!("Received PBT_APMPOWERSTATUSCHANGE");
                    self.refresh_polled_flags()
                }
                PBT_POWERSETTINGCHANGE => {
                    if lparam == 0 {
                        return false;
                    }
                    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                    if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && setting.DataLength >= 4
                    {
                        let state = unsafe {
                            core::ptr::read_unaligned(setting.Data.as_ptr() as *const u32)
                        };
                        let display_off = state == 0;
                        debug!(state, display_off, "Received GUID_CONSOLE_DISPLAY_STATE");
                        apply_power_event(
                            &mut self.snapshot,
                            PowerEvent::DisplayStateChanged { display_off },
                        )
                    } else {
                        false
                    }
                }
                _ => false,
            },
            WM_WTSSESSION_CHANGE => match wparam as u32 {
                WTS_SESSION_LOCK => {
                    debug!("Received WTS_SESSION_LOCK");
                    apply_power_event(&mut self.snapshot, PowerEvent::SessionLocked)
                }
                WTS_SESSION_UNLOCK => {
                    debug!("Received WTS_SESSION_UNLOCK");
                    apply_power_event(&mut self.snapshot, PowerEvent::SessionUnlocked)
                }
                WTS_REMOTE_CONNECT => {
                    debug!("Received WTS_REMOTE_CONNECT");
                    apply_power_event(&mut self.snapshot, PowerEvent::RdpStateChanged { is_rdp: true })
                }
                WTS_REMOTE_DISCONNECT => {
                    debug!("Received WTS_REMOTE_DISCONNECT");
                    apply_power_event(
                        &mut self.snapshot,
                        PowerEvent::RdpStateChanged { is_rdp: false },
                    )
                }
                WTS_CONSOLE_CONNECT => self.refresh_polled_flags(),
                _ => false,
            },
            _ => false,
        }
    }
}

impl Drop for PowerWatcher {
    fn drop(&mut self) {
        self.unregister();
    }
}
