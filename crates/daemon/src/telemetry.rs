//! Live daemon self-telemetry: Win32 process RAM (`K32GetProcessMemoryInfo`),
//! process CPU utilization (`GetProcessTimes`), rolling per-monitor FPS, and VRAM aggregation.

use std::collections::VecDeque;
use std::mem::size_of;
use std::time::{Duration, Instant};

use rwe_core::model::{DaemonTelemetry, MonitorTelemetry};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Snapshot of self-process memory usage returned by `K32GetProcessMemoryInfo`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessMemorySample {
    /// Private committed bytes (`PROCESS_MEMORY_COUNTERS_EX::PrivateUsage`).
    pub private_usage_bytes: u64,
    /// Resident working set bytes (`PROCESS_MEMORY_COUNTERS_EX::WorkingSetSize`).
    pub working_set_bytes: u64,
}

impl ProcessMemorySample {
    /// Primary RAM metric reported to UI/CLI (`PrivateUsage`, falling back to `WorkingSetSize`).
    pub fn reported_ram_bytes(self) -> u64 {
        if self.private_usage_bytes > 0 {
            self.private_usage_bytes
        } else {
            self.working_set_bytes
        }
    }

    #[cfg(test)]
    pub fn reported_ram_mb(self) -> f64 {
        bytes_to_mb(self.reported_ram_bytes())
    }
}

/// Converts a byte count into mebibytes (`MiB`).
pub fn bytes_to_mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Samples current daemon process private & working-set memory using Win32 `K32GetProcessMemoryInfo`.
pub fn sample_process_memory() -> ProcessMemorySample {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };

    // SAFETY: `PROCESS_MEMORY_COUNTERS_EX` is layout-compatible with `PROCESS_MEMORY_COUNTERS`
    // and `cb` explicitly specifies the extended struct size per Microsoft Win32 documentation.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .as_bool()
    };

    if ok {
        ProcessMemorySample {
            private_usage_bytes: counters.PrivateUsage as u64,
            working_set_bytes: counters.WorkingSetSize as u64,
        }
    } else {
        ProcessMemorySample::default()
    }
}

/// Rolling 1-second frame rate tracker per monitor (returns `0.0` when idle or paused).
#[derive(Debug, Clone)]
pub struct FpsTracker {
    samples: VecDeque<Instant>,
    window: Duration,
}

impl Default for FpsTracker {
    fn default() -> Self {
        Self::new(Duration::from_secs(1))
    }
}

impl FpsTracker {
    pub fn new(window: Duration) -> Self {
        Self {
            samples: VecDeque::with_capacity(64),
            window: window.max(Duration::from_millis(100)),
        }
    }

    /// Records a presented frame timestamp.
    pub fn record_frame(&mut self, now: Instant) {
        self.prune(now);
        self.samples.push_back(now);
    }

    /// Clears all frame samples immediately (e.g., on pause/stop/idle).
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// Computes rolling FPS over the active window. Returns `0.0` if idle.
    pub fn current_fps(&mut self, now: Instant) -> f32 {
        self.prune(now);
        let count = self.samples.len();
        if count == 0 {
            return 0.0;
        }
        if count == 1 {
            // A single frame within the window without a second frame yet: report 1.0 / window_secs.
            return (1.0 / self.window.as_secs_f32()).min(1.0);
        }
        let span = now
            .saturating_duration_since(*self.samples.front().unwrap())
            .as_secs_f32()
            .max(0.25);
        ((count - 1) as f32 / span).clamp(0.0, 240.0)
    }

    fn prune(&mut self, now: Instant) {
        while let Some(&front) = self.samples.front() {
            if now.saturating_duration_since(front) > self.window {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }
}

/// Delta-based self-process CPU utilization tracker (`GetProcessTimes`).
#[derive(Debug)]
pub struct ProcessCpuTracker {
    last_wall: Instant,
    last_proc_100ns: u64,
    num_cpus: f64,
    last_percent: f32,
}

impl Default for ProcessCpuTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessCpuTracker {
    pub fn new() -> Self {
        let num_cpus = std::thread::available_parallelism()
            .map(|n| n.get() as f64)
            .unwrap_or(1.0)
            .max(1.0);
        Self {
            last_wall: Instant::now(),
            last_proc_100ns: read_process_cpu_100ns().unwrap_or(0),
            num_cpus,
            last_percent: 0.0,
        }
    }

    /// Samples CPU utilization since the last call (debounced to >= 250 ms intervals).
    pub fn sample_percent(&mut self) -> f32 {
        let now = Instant::now();
        let wall_secs = now.saturating_duration_since(self.last_wall).as_secs_f64();
        if wall_secs < 0.25 {
            return self.last_percent;
        }

        if let Some(cur_100ns) = read_process_cpu_100ns() {
            let delta_proc_secs = cur_100ns.saturating_sub(self.last_proc_100ns) as f64 * 1e-7;
            let pct = ((delta_proc_secs / (wall_secs * self.num_cpus)) * 100.0).clamp(0.0, 100.0);
            self.last_wall = now;
            self.last_proc_100ns = cur_100ns;
            self.last_percent = pct as f32;
        }
        self.last_percent
    }
}

fn read_process_cpu_100ns() -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();

    // SAFETY: `GetCurrentProcess()` returns a valid pseudo-handle; output pointers are valid stack locals.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .ok()?;

    Some(filetime_to_u64(kernel).saturating_add(filetime_to_u64(user)))
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Top-level telemetry collector owned by `DaemonEngine`.
#[derive(Debug)]
pub struct TelemetryCollector {
    started_at: Instant,
    cpu_tracker: ProcessCpuTracker,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            cpu_tracker: ProcessCpuTracker::new(),
        }
    }

    pub fn build_snapshot(
        &mut self,
        vram_bytes: u64,
        gpu_percent: f32,
        global_paused: bool,
        global_muted: bool,
        attach_strategy: impl Into<String>,
        monitors: Vec<MonitorTelemetry>,
    ) -> DaemonTelemetry {
        let mem = sample_process_memory();
        let cpu_percent = self.cpu_tracker.sample_percent();
        DaemonTelemetry {
            daemon_pid: std::process::id(),
            uptime_secs: self.started_at.elapsed().as_secs(),
            private_ram_bytes: mem.reported_ram_bytes(),
            vram_bytes,
            gpu_percent,
            cpu_percent,
            global_paused,
            global_muted,
            attach_strategy: attach_strategy.into(),
            monitors,
            taskbar_status: Default::default(),
            system_metrics: Default::default(),
            desktop_widgets_status: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_process_memory_sample_reports_nonzero_ram() {
        let sample = sample_process_memory();
        assert!(
            sample.reported_ram_bytes() > 0,
            "expected positive self-process RAM from K32GetProcessMemoryInfo"
        );
        assert!(sample.reported_ram_mb() > 0.1);
    }

    #[test]
    fn fps_tracker_computes_rolling_rate_and_resets_to_zero() {
        let mut tracker = FpsTracker::new(Duration::from_secs(1));
        let t0 = Instant::now();
        assert_eq!(tracker.current_fps(t0), 0.0);

        // Simulate 31 frames over 1.0 second (~30 FPS).
        for i in 0..=30 {
            let t = t0 + Duration::from_millis((i * 1000) / 30);
            tracker.record_frame(t);
        }
        let fps = tracker.current_fps(t0 + Duration::from_secs(1));
        assert!(
            (25.0..=35.0).contains(&fps),
            "expected ~30 FPS, got {fps:.2}"
        );

        tracker.reset();
        assert_eq!(tracker.current_fps(t0 + Duration::from_secs(1)), 0.0);
    }
}
