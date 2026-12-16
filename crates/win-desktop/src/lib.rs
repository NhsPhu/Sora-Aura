//! Windows 10 / Windows 11 (24H2–26H2) desktop wallpaper attachment host,
//! multi-monitor geometry, full-Z-order occlusion, power/session handling,
//! wallpaper restoration guard, recovery timers, and Windows system integration.

pub mod audio_fft;
pub mod host;
pub mod monitors;
pub mod occlusion;
pub mod power;
pub mod recovery;
pub mod smtc;
pub mod sysmetrics;
pub mod system;
pub mod taskbar;
pub mod taskbar_tap_client;
pub mod updater;
pub mod wallpaper_guard;
pub mod weather;

#[cfg(test)]
mod tests;

pub use audio_fft::{
    AudioSpectrumSnapshot, FFT_SIZE, SILENCE_HOLD_SECS, SILENCE_RMS_THRESHOLD, SilenceGate,
    WasapiAudioVisualizer, apply_hann_window, compute_log_spectrum_bands, downsample_to_16_bands,
    smooth_bands,
};
pub use host::{
    AttachStrategy, DesktopCapabilities, DesktopError, DesktopHost, MockDesktopHost, MockSurface,
    PhysicalRect, ProgmanChildNode, SurfaceHandle, WIN11_24H2_BUILD, Win32Host,
    apply_progman_surface_placement, is_progman_surface_zorder_healthy,
    push_progman_workerws_to_bottom_model, query_os_build_number, select_attach_strategy,
    virtual_to_parent_client_rect,
};
pub use monitors::{
    build_layout_key, compute_span_uv_rects, compute_virtual_desktop_bounds, enumerate_monitors,
};
pub use occlusion::{
    DesktopWindowInfo, FULLSCREEN_COVERAGE_THRESHOLD, MAXIMIZED_COVERAGE_THRESHOLD,
    MonitorPauseDecision, OcclusionEngine, UserNotificationState, WinEventHookGuard,
    coverage_ratio, evaluate_pause_state, evaluate_pause_state_with_quns, is_ignored_process_name,
    is_ignored_shell_class, list_running_processes, query_user_notification_state,
    rect_intersection_area, resolve_primary_monitor_key, sample_desktop_windows,
    summarize_running_processes,
};
pub use power::{
    GUID_CONSOLE_DISPLAY_STATE, PowerEvent, PowerSnapshot, PowerWatcher, apply_power_event,
    parse_system_power_flags, query_power_status,
};
pub use recovery::{
    DEFAULT_BACKOFF_BASE, DEFAULT_BACKOFF_MAX, DEFAULT_BACKOFF_MAX_RETRIES,
    DEFAULT_DISPLAY_CHANGE_DEBOUNCE, DebounceTracker, RecoveryBackoff,
    register_taskbar_created_message,
};
pub use smtc::{
    SmtcMusicProvider, SmtcSnapshot, SmtcThumbnail, compute_track_thumbnail_key,
    decode_thumbnail_to_bgra64,
};
pub use sysmetrics::{
    CpuTimesSample, NetOctetsSample, SystemMetricsCollector, compute_cpu_percent,
    compute_rate_bps, format_bytes_rate, format_bytes_total, format_duration_hm,
};
pub use system::{
    APP_USER_MODEL_ID, AUTOSTART_VALUE_NAME, FALLBACK_ACCENT_RGBA, abgr_u32_to_rgba,
    argb_u32_to_rgba, cursor_point_to_norm, enable_win32_dark_mode_menus,
    format_autostart_command, is_autostart_enabled, parse_night_light_blob, query_cursor_norm,
    query_night_light_factor, query_windows_accent_rgba, register_global_hotkey, set_autostart,
    set_dwm_dark_titlebar, set_process_app_user_model_id, show_monitor_identify_overlay,
    toggle_desktop_icons, unregister_global_hotkey,
};
pub use taskbar::{
    ACCENT_DISABLED, ACCENT_ENABLE_ACRYLICBLURBEHIND, ACCENT_ENABLE_BLURBEHIND,
    ACCENT_ENABLE_GRADIENT, ACCENT_ENABLE_TRANSPARENTGRADIENT, AccentPolicy,
    TAP_KILL_SWITCH_THRESHOLD, TAP_KILL_SWITCH_WINDOW_SECS, TaskbarStyler, TaskbarWindowInfo,
    WCA_ACCENT_POLICY, WIN11_MIN_BUILD, build_accent_policy, classify_architecture_from_probe,
    detect_conflicting_taskbar_process, detect_shell_flyout_monitor, detect_taskbar_architecture,
    enumerate_taskbar_windows,
    evaluate_monitor_window_flags, is_shell_flyout_process_and_class,
    record_explorer_crash_and_check_kill_switch, resolve_taskbar_appearance, restore_all_taskbars,
    rgba_to_abgr,
};
pub use taskbar_tap_client::{
    RWE_TASKBAR_TAP_CLSID, TAP_DLL_FILENAME, TAP_PIPE_NAME, TAP_TARGETS_SHM_NAME, TapTargetEntry,
    TapTargetList, TaskbarTapClient, format_tap_apply_command, is_tested_tap_windows_build,
    parse_tap_hello_version, parse_tap_status_line, resolve_tap_dll_path, restore_global_tap,
    stage_tap_dll_copy, verify_tap_hello_version,
};
pub use updater::{
    MAX_RELEASE_NOTES_CHARS, check_github_latest_release, is_newer_version,
    normalize_github_repo_slug, parse_github_latest_release_json, parse_semver_triplet,
};
pub use wallpaper_guard::WallpaperGuard;
pub use weather::{
    HourlyForecastPoint, WeatherIconKind, WeatherSnapshot, WinHttpWeatherProvider,
    celsius_to_fahrenheit, map_wmo_weather_code, parse_open_meteo_forecast_json,
    parse_open_meteo_geocoding_json, percent_encode_query, winhttp_https_get,
    winhttp_https_get_with_headers,
};
