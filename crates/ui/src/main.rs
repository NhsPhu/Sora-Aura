//! Ephemeral Pure-Rust Sora Aura Desktop UI (`SoraAura.exe`).
//!
//! Configured with `eframe 0.38.0` (`App::ui`) + optimized `wgpu 30.0` DX12-only
//! (`wgpu_no_default_features`, `PowerPreference::None` = DXGI `EnumAdapters1(0)` primary
//! desktop-compositing GPU, `MemoryHints::MemoryUsage`, `PresentMode::Fifo`) so Sora Aura always
//! runs on the active DWM display adapter (keeping dGPUs asleep on Hybrid/Optimus laptops while
//! avoiding unconnected secondary iGPU wakeups & cross-adapter copies on MUX laptops/desktops),
//! minimizes DX12 heap allocation, and exits cleanly with `std::process::exit(0)` on window close
//! to guarantee **0.0 MB RAM / 0.0 MB VRAM** when closed to the system tray.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod i18n;
mod icons;
mod ipc_client;
mod logic;
mod theme;
mod thumb_loader;
mod views;
mod widgets;

use std::io::Write as _;
use std::sync::Arc;

use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use rwe_core::AppPaths;

use crate::app::StudioApp;
use crate::theme::StudioTheme;
use crate::widgets::load_sora_aura_icon_data;

const APP_USER_MODEL_ID: &str = "SoraAura.Desktop";

/// Sets the Win32 explicit AppUserModelID so Windows Taskbar grouping, Jump Lists, and
/// Task Manager consistently identify this window as Sora Aura.
#[cfg(windows)]
fn set_ui_app_user_model_id() {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = std::ffi::OsStr::new(APP_USER_MODEL_ID)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a valid null-terminated UTF-16 string.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr())) };
}

#[cfg(not(windows))]
fn set_ui_app_user_model_id() {}

/// Installs a local-only panic hook writing crash diagnostics to `%LOCALAPPDATA%\SoraAura\logs\ui_crash.log`.
fn install_local_ui_crash_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(paths) = AppPaths::default_windows() {
            let log_dir = paths.logs_dir();
            let _ = std::fs::create_dir_all(&log_dir);
            let crash_file = log_dir.join("ui_crash.log");
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(crash_file)
            {
                let ts = chrono::Utc::now().to_rfc3339();
                let _ = writeln!(f, "[{ts}] SoraAura UI panic: {info}");
            }
        }
        prev(info);
    }));
}

/// Loads the embedded 256x256 RGBA Sora Aura window icon for HiDPI titlebar, taskbar & Alt-Tab.
fn load_window_icon() -> Option<egui::IconData> {
    load_sora_aura_icon_data()
}

fn main() {
    set_ui_app_user_model_id();
    install_local_ui_crash_hook();

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let studio = match StudioTheme::load_embedded() {
        Ok(theme) => theme,
        Err(err) => {
            tracing::error!(error = %err, "Failed to load embedded Sora Aura design tokens");
            std::process::exit(1);
        }
    };

    let default_w = studio.tokens.layout.window_default.width;
    let default_h = studio.tokens.layout.window_default.height;
    let min_w = studio.tokens.layout.window_min.width;
    let min_h = studio.tokens.layout.window_min.height;

    let mut wgpu_setup = WgpuSetupCreateNew::without_display_handle();
    // Use `PowerPreference::None` so `wgpu` preserves DXGI `EnumAdapters1(0)` (the adapter
    // actively driving the primary desktop output). On Hybrid/Optimus laptops this keeps the
    // discrete GPU asleep; on MUX laptops and desktops with unconnected CPU iGPUs it avoids
    // waking the secondary iGPU (`amdxc64.dll` spin + dual-driver RAM + cross-adapter copies).
    wgpu_setup.power_preference = wgpu::PowerPreference::None;
    wgpu_setup.instance_descriptor.backends = wgpu::Backends::DX12;
    wgpu_setup.instance_descriptor.flags = wgpu::InstanceFlags::empty();
    wgpu_setup.instance_descriptor.backend_options.dx12.shader_compiler =
        wgpu::Dx12Compiler::Fxc;
    wgpu_setup.device_descriptor = Arc::new(|adapter| {
        let base_limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        wgpu::DeviceDescriptor {
            label: Some("sora-aura-ui"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: base_limits.max_texture_dimension_2d.min(8192),
                ..base_limits
            },
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }
    });

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Sora Aura")
        .with_app_id("SoraAura.Desktop")
        .with_inner_size([default_w, default_h])
        .with_min_inner_size([min_w, min_h]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        centered: true,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        wgpu_options: WgpuConfiguration {
            surface: SurfaceConfig {
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: Some(1),
            },
            wgpu_setup: WgpuSetup::CreateNew(wgpu_setup),
            ..Default::default()
        },
        ..Default::default()
    };

    let run_result = eframe::run_native(
        "Sora Aura",
        native_options,
        Box::new(move |cc| Ok(Box::new(StudioApp::new(cc, studio)))),
    );

    if let Err(err) = run_result {
        tracing::error!(?err, "Sora Aura UI terminated with error");
        std::process::exit(1);
    }

    // Guarantee immediate, clean process exit to 0.0 MB RAM when closed to tray.
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sora_aura_window_icon_decodes_to_valid_rgba() {
        let icon = load_window_icon().expect("embedded sora_aura_256.png must decode cleanly");
        assert!(icon.width >= 32, "icon width must be >= 32, got {}", icon.width);
        assert!(icon.height >= 32, "icon height must be >= 32, got {}", icon.height);
        assert_eq!(icon.width, icon.height, "window icon should be square");
        assert_eq!(
            icon.rgba.len(),
            (icon.width as usize) * (icon.height as usize) * 4,
            "RGBA buffer length must equal width * height * 4"
        );
        assert!(
            icon.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "decoded Sora Aura icon must contain visible non-transparent pixels"
        );
    }
}
