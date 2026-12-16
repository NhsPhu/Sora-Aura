//! Ultra-lightweight Win32 Live System Metrics Collector (< 32 KB state, 0% GPU).
//!
//! Samples:
//! - CPU % via `GetSystemTimes` (correctly accounting for `kernel` including `idle`)
//! - RAM % / used / total via `GlobalMemoryStatusEx`
//! - Network Down / Up B/s via 64-bit `GetIfTable2` + `FreeMibTable` (no 4 GB 32-bit wrap!)
//! - Battery % & AC power via `GetSystemPowerStatus`

use std::ffi::c_void;
use std::mem::size_of;
use std::time::Instant;

use rwe_core::SystemMetricsSnapshot;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// `IF_TYPE_SOFTWARE_LOOPBACK` (24) and `IF_TYPE_TUNNEL` (131) per IANA / Windows `ipifcons.h`.
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

/// Raw cumulative CPU tick counters (100-nanosecond intervals) from `GetSystemTimes`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimesSample {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// Raw cumulative network octet totals across active NICs from `GetIfTable2`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetOctetsSample {
    pub in_octets: u64,
    pub out_octets: u64,
}

#[inline]
fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Pure CPU utilization calculator (`0.0..=100.0`) from two [`CpuTimesSample`] snapshots.
/// Note: Windows `GetSystemTimes` `kernel` time INCLUDES `idle` time!
pub fn compute_cpu_percent(prev: CpuTimesSample, cur: CpuTimesSample) -> f32 {
    let idle_d = cur.idle.saturating_sub(prev.idle);
    let kernel_d = cur.kernel.saturating_sub(prev.kernel);
    let user_d = cur.user.saturating_sub(prev.user);
    let total = kernel_d.saturating_add(user_d);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(idle_d);
    ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

/// Pure byte-rate calculator (`bytes / second`) with saturating counter wrap protection.
pub fn compute_rate_bps(prev_bytes: u64, cur_bytes: u64, dt_secs: f64) -> u64 {
    if dt_secs <= 0.001 || cur_bytes < prev_bytes {
        return 0;
    }
    let delta = cur_bytes - prev_bytes;
    ((delta as f64) / dt_secs).round().max(0.0) as u64
}

/// Formats a byte-per-second throughput into a compact tabular string (e.g. `"1.4M"`, `"320K"`, `"0K"`).
pub fn format_bytes_rate(bps: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;

    let v = bps as f64;
    if v >= GB {
        format!("{:.1}G", v / GB)
    } else if v >= MB {
        let mb = v / MB;
        if mb >= 100.0 {
            format!("{mb:.0}M")
        } else {
            format!("{mb:.1}M")
        }
    } else if v >= KB {
        let kb = v / KB;
        if kb >= 10.0 {
            format!("{kb:.0}K")
        } else {
            format!("{kb:.1}K")
        }
    } else if bps == 0 {
        "0K".to_string()
    } else {
        format!("{bps}B")
    }
}

/// Formats a duration in seconds as a compact human-readable string (e.g. `"2h 15m"`, `"45m"`, `"<1m"`).
pub fn format_duration_hm(secs: u32) -> String {
    if secs < 60 {
        return "<1m".to_string();
    }
    let total_mins = secs / 60;
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    if hours > 0 {
        format!("{hours}h {mins:02}m")
    } else {
        format!("{mins}m")
    }
}

/// Formats cumulative byte totals (e.g. `"1.24 GB"`, `"48.5 MB"`, `"512 KB"`, `"0 B"`).
pub fn format_bytes_total(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;

    let v = bytes as f64;
    if v >= TB {
        format!("{:.2} TB", v / TB)
    } else if v >= GB {
        format!("{:.2} GB", v / GB)
    } else if v >= MB {
        format!("{:.1} MB", v / MB)
    } else if v >= KB {
        format!("{:.0} KB", v / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Stateful Win32 system telemetry sampler designed for 1 Hz daemon polling.
#[derive(Debug)]
pub struct SystemMetricsCollector {
    prev_cpu: Option<CpuTimesSample>,
    prev_net: Option<(Instant, NetOctetsSample)>,
    session_rx_bytes: u64,
    session_tx_bytes: u64,
    last_snapshot: SystemMetricsSnapshot,
}

impl Default for SystemMetricsCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemMetricsCollector {
    pub fn new() -> Self {
        let now = Instant::now();
        let prev_cpu = sample_cpu_times();
        let prev_net = sample_net_octets().map(|s| (now, s));
        let (ram_percent, ram_used_bytes, ram_total_bytes) = sample_memory_status();
        let (battery_percent, battery_life_secs, battery_charging, on_ac_power) =
            sample_battery_status();

        Self {
            prev_cpu,
            prev_net,
            session_rx_bytes: 0,
            session_tx_bytes: 0,
            last_snapshot: SystemMetricsSnapshot {
                cpu_percent: 0.0,
                ram_percent,
                ram_used_bytes,
                ram_total_bytes,
                net_down_bps: 0,
                net_up_bps: 0,
                net_session_rx_bytes: 0,
                net_session_tx_bytes: 0,
                battery_percent,
                battery_life_secs,
                battery_charging,
                on_ac_power,
            },
        }
    }

    pub fn last_snapshot(&self) -> SystemMetricsSnapshot {
        self.last_snapshot
    }

    /// Samples all system metrics and returns the refreshed [`SystemMetricsSnapshot`].
    pub fn sample(&mut self) -> SystemMetricsSnapshot {
        let now = Instant::now();

        let cpu_percent = if let Some(cur_cpu) = sample_cpu_times() {
            let pct = self
                .prev_cpu
                .map(|prev| compute_cpu_percent(prev, cur_cpu))
                .unwrap_or(0.0);
            self.prev_cpu = Some(cur_cpu);
            pct
        } else {
            self.last_snapshot.cpu_percent
        };

        let (ram_percent, ram_used_bytes, ram_total_bytes) = sample_memory_status();

        let (net_down_bps, net_up_bps) = if let Some(cur_net) = sample_net_octets() {
            let rates = match self.prev_net {
                Some((prev_at, prev_sample)) => {
                    let dt = now.saturating_duration_since(prev_at).as_secs_f64();
                    if cur_net.in_octets >= prev_sample.in_octets {
                        self.session_rx_bytes = self
                            .session_rx_bytes
                            .saturating_add(cur_net.in_octets - prev_sample.in_octets);
                    }
                    if cur_net.out_octets >= prev_sample.out_octets {
                        self.session_tx_bytes = self
                            .session_tx_bytes
                            .saturating_add(cur_net.out_octets - prev_sample.out_octets);
                    }
                    (
                        compute_rate_bps(prev_sample.in_octets, cur_net.in_octets, dt),
                        compute_rate_bps(prev_sample.out_octets, cur_net.out_octets, dt),
                    )
                }
                None => (0, 0),
            };
            self.prev_net = Some((now, cur_net));
            rates
        } else {
            (0, 0)
        };

        let (battery_percent, battery_life_secs, battery_charging, on_ac_power) =
            sample_battery_status();

        self.last_snapshot = SystemMetricsSnapshot {
            cpu_percent,
            ram_percent,
            ram_used_bytes,
            ram_total_bytes,
            net_down_bps,
            net_up_bps,
            net_session_rx_bytes: self.session_rx_bytes,
            net_session_tx_bytes: self.session_tx_bytes,
            battery_percent,
            battery_life_secs,
            battery_charging,
            on_ac_power,
        };
        self.last_snapshot
    }
}

fn sample_cpu_times() -> Option<CpuTimesSample> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: Stack locals are valid writable `FILETIME` pointers.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some(CpuTimesSample {
        idle: filetime_to_u64(idle),
        kernel: filetime_to_u64(kernel),
        user: filetime_to_u64(user),
    })
}

fn sample_memory_status() -> (u8, u64, u64) {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        let total = mem.ullTotalPhys;
        let used = total.saturating_sub(mem.ullAvailPhys);
        let pct = mem.dwMemoryLoad.min(100) as u8;
        (pct, used, total)
    } else {
        (0, 0, 0)
    }
}

fn sample_battery_status() -> (Option<u8>, Option<u32>, bool, bool) {
    let mut sps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_ok() {
        let battery_percent = if sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };
        let battery_life_secs = if sps.BatteryLifeTime != u32::MAX {
            Some(sps.BatteryLifeTime)
        } else {
            None
        };
        let battery_charging = (sps.BatteryFlag & 8) != 0;
        let on_ac_power = sps.ACLineStatus != 0;
        (battery_percent, battery_life_secs, battery_charging, on_ac_power)
    } else {
        (None, None, false, true)
    }
}

fn sample_net_octets() -> Option<NetOctetsSample> {
    let mut table_ptr: *mut MIB_IF_TABLE2 = core::ptr::null_mut();
    // SAFETY: `GetIfTable2` allocates an OS-owned `MIB_IF_TABLE2` freed immediately via `FreeMibTable`.
    let status = unsafe { GetIfTable2(&mut table_ptr) };
    if status.is_err() || table_ptr.is_null() {
        return None;
    }

    let mut hw_in: u64 = 0;
    let mut hw_out: u64 = 0;
    let mut hw_found = false;

    let mut fallback_in: u64 = 0;
    let mut fallback_out: u64 = 0;

    unsafe {
        let num_entries = (*table_ptr).NumEntries as usize;
        let rows = core::slice::from_raw_parts((*table_ptr).Table.as_ptr(), num_entries);

        for row in rows {
            if row.OperStatus != IfOperStatusUp {
                continue;
            }
            if row.Type == IF_TYPE_LOOPBACK || row.Type == IF_TYPE_TUNNEL {
                continue;
            }

            fallback_in = fallback_in.saturating_add(row.InOctets);
            fallback_out = fallback_out.saturating_add(row.OutOctets);

            // Bit 0 of `InterfaceAndOperStatusFlags` is `HardwareInterface` per Windows `netioapi.h`.
            let is_hw = (row.InterfaceAndOperStatusFlags._bitfield & 0x01) != 0;
            if is_hw {
                hw_found = true;
                hw_in = hw_in.saturating_add(row.InOctets);
                hw_out = hw_out.saturating_add(row.OutOctets);
            }
        }

        FreeMibTable(table_ptr.cast::<c_void>());
    }

    if hw_found {
        Some(NetOctetsSample {
            in_octets: hw_in,
            out_octets: hw_out,
        })
    } else {
        Some(NetOctetsSample {
            in_octets: fallback_in,
            out_octets: fallback_out,
        })
    }
}
