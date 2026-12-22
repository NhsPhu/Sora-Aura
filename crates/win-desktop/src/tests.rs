use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rwe_core::{
    AppRule, AppRuleCondition, MonitorIdMode, MonitorInfo, PauseAction, PauseReason,
    PerformanceRules,
};

use crate::host::{
    AttachStrategy, DesktopCapabilities, DesktopError, DesktopHost, MockDesktopHost, PhysicalRect,
    ProgmanChildNode, SurfaceHandle, WIN11_24H2_BUILD, Win32Host, apply_progman_surface_placement,
    is_progman_surface_zorder_healthy, push_progman_workerws_to_bottom_model,
    query_os_build_number, select_attach_strategy, virtual_to_parent_client_rect,
};
use crate::monitors::{
    build_layout_key, compute_span_uv_rects, compute_virtual_desktop_bounds,
    display_config_abi_sizes, enumerate_monitors,
};
use crate::occlusion::{
    DesktopWindowInfo, UserNotificationState, evaluate_pause_state,
    evaluate_pause_state_with_quns, is_ignored_process_name,
    should_ignore_win_event_location_change, summarize_running_processes,
};
use crate::power::{
    PowerEvent, PowerSnapshot, PowerWatcher, apply_power_event, parse_system_power_flags,
};
use crate::recovery::{
    DebounceTracker, RecoveryBackoff, register_taskbar_created_message,
};
use crate::system::{
    abgr_u32_to_rgba, argb_u32_to_rgba, cursor_point_to_norm, format_autostart_command,
    parse_night_light_blob,
};
use crate::wallpaper_guard::WallpaperGuard;

fn make_monitor(
    key: &str,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    taskbar_h: u32,
    is_primary: bool,
) -> MonitorInfo {
    MonitorInfo {
        monitor_key: key.to_string(),
        layout_key: format!("layout:{key}"),
        friendly_name: format!("Monitor {key}"),
        x,
        y,
        width,
        height,
        work_x: x,
        work_y: y,
        work_width: width,
        work_height: height.saturating_sub(taskbar_h),
        dpi_scale: 1.0,
        refresh_hz: 60,
        is_primary,
        adapter_luid: Some(0x0000_0001_0000_1234),
    }
}

fn make_window(
    hwnd: isize,
    pid: u32,
    process_name: Option<&str>,
    rect: PhysicalRect,
    monitor_key: Option<&str>,
    z_order: usize,
) -> DesktopWindowInfo {
    DesktopWindowInfo {
        hwnd,
        pid,
        process_name: process_name.map(|s| s.to_string()),
        window_title: process_name.unwrap_or("Protected Window").to_string(),
        class_name: "TestWindowClass".to_string(),
        rect,
        monitor_key: monitor_key.map(|s| s.to_string()),
        is_focused: false,
        is_maximized: false,
        is_playing_audio: false,
        z_order,
    }
}

fn make_app_rule(
    process_name: &str,
    condition: AppRuleCondition,
    action: PauseAction,
    enabled: bool,
    target_profile_id: Option<&str>,
) -> AppRule {
    AppRule {
        id: format!("rule-{process_name}-{condition:?}"),
        process_name: process_name.to_string(),
        condition,
        action,
        target_profile_id: target_profile_id.map(|s| s.to_string()),
        enabled,
        created_at: "2026-12-11T00:00:00Z".to_string(),
        updated_at: "2026-12-11T00:00:00Z".to_string(),
    }
}

// ============================================================================
// 1. MockDesktopHost Lifecycle & Strategy Selection Branch Tests
// ============================================================================

#[test]
fn mock_desktop_host_full_lifecycle() {
    let mut host = MockDesktopHost::new();
    assert_eq!(host.attach_strategy(), AttachStrategy::MockHeadless);
    assert_eq!(host.surfaces().len(), 0);
    assert_eq!(host.heal_count(), 0);

    // Zero-area rect rejected
    let bad_rect = PhysicalRect {
        x: 0,
        y: 0,
        width: 0,
        height: 1080,
    };
    assert!(matches!(
        host.create_monitor_surface("mon-a", bad_rect),
        Err(DesktopError::InvalidRect(_))
    ));

    // Create two surfaces (including negative virtual coordinates)
    let s1 = host
        .create_monitor_surface(
            "mon-left",
            PhysicalRect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
        )
        .expect("create left surface");
    let s2 = host
        .create_monitor_surface(
            "mon-primary",
            PhysicalRect {
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
            },
        )
        .expect("create primary surface");
    assert_ne!(s1.id, s2.id);
    assert_eq!(host.surfaces().len(), 2);

    // Update rect
    let resized = PhysicalRect {
        x: 0,
        y: 0,
        width: 3840,
        height: 2160,
    };
    host.update_surface_rect(s2, resized).expect("update rect");
    assert_eq!(host.surfaces()[&s2.id].rect, resized);

    // Z-order heal simulation
    assert!(!host.verify_and_heal_zorder().unwrap());
    host.simulate_zorder_buried();
    assert!(host.verify_and_heal_zorder().unwrap());
    assert_eq!(host.heal_count(), 1);
    assert!(!host.verify_and_heal_zorder().unwrap());

    // Destroy & missing handle check
    host.destroy_surface(s1).expect("destroy s1");
    assert!(matches!(
        host.destroy_surface(s1),
        Err(DesktopError::SurfaceNotFound(_))
    ));
    assert!(matches!(
        host.update_surface_rect(
            SurfaceHandle { id: 999, hwnd: 0 },
            resized
        ),
        Err(DesktopError::SurfaceNotFound(999))
    ));

    // Detach all
    host.detach_all().expect("detach all");
    assert!(host.surfaces().is_empty());
}

#[test]
fn strategy_selection_win10_vs_win11_24h2_and_26h2() {
    // Windows 10 22H2 (build 19045): Legacy top-level WorkerW
    let win10 = select_attach_strategy(DesktopCapabilities {
        os_build: 19045,
        progman_has_noredirectionbitmap: false,
        has_progman_child_defview: false,
        has_legacy_workerw: true,
    })
    .unwrap();
    assert_eq!(win10, AttachStrategy::LegacyTopLevelWorkerW);

    // Windows 11 23H2 (build 22631): Legacy top-level WorkerW
    let win11_23h2 = select_attach_strategy(DesktopCapabilities {
        os_build: 22631,
        progman_has_noredirectionbitmap: false,
        has_progman_child_defview: true,
        has_legacy_workerw: true,
    })
    .unwrap();
    assert_eq!(win11_23h2, AttachStrategy::LegacyTopLevelWorkerW);

    // Windows 11 24H2 (build 26100): Raised-desktop Progman child
    let win11_24h2 = select_attach_strategy(DesktopCapabilities {
        os_build: WIN11_24H2_BUILD,
        progman_has_noredirectionbitmap: false,
        has_progman_child_defview: true,
        has_legacy_workerw: false,
    })
    .unwrap();
    assert_eq!(win11_24h2, AttachStrategy::Win11RaisedDesktopProgmanChild);

    // Windows 11 26H2 (build 26300) with WS_EX_NOREDIRECTIONBITMAP
    let win11_26h2 = select_attach_strategy(DesktopCapabilities {
        os_build: 26300,
        progman_has_noredirectionbitmap: true,
        has_progman_child_defview: true,
        has_legacy_workerw: true,
    })
    .unwrap();
    assert_eq!(win11_26h2, AttachStrategy::Win11RaisedDesktopProgmanChild);

    // Capability-only detection (even if RtlGetVersion returned 0)
    let cap_only = select_attach_strategy(DesktopCapabilities {
        os_build: 0,
        progman_has_noredirectionbitmap: true,
        has_progman_child_defview: true,
        has_legacy_workerw: false,
    })
    .unwrap();
    assert_eq!(cap_only, AttachStrategy::Win11RaisedDesktopProgmanChild);

    // Shell not ready when neither branch has a valid target
    let not_ready = select_attach_strategy(DesktopCapabilities {
        os_build: 26300,
        progman_has_noredirectionbitmap: true,
        has_progman_child_defview: false,
        has_legacy_workerw: false,
    });
    assert!(matches!(not_ready, Err(DesktopError::ShellNotReady)));
}

#[test]
fn rtl_get_version_returns_valid_windows_build() {
    let build = query_os_build_number();
    assert!(build >= 10240, "Expected Windows 10/11 build >= 10240, got {build}");
}

// ============================================================================
// 2. Negative-Coord Virtual-to-Client & Span UV Math Tests
// ============================================================================

#[test]
fn negative_virtual_to_parent_client_mapping() {
    // Monitor A is left and above Primary: (-1920, -360), Primary is (0, 0).
    // Progman/WorkerW spans the virtual desktop starting at (-1920, -360).
    let parent_origin = (-1920, -360);
    let left_rect = PhysicalRect {
        x: -1920,
        y: -360,
        width: 1920,
        height: 1080,
    };
    let primary_rect = PhysicalRect {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };

    assert_eq!(
        virtual_to_parent_client_rect(left_rect, parent_origin),
        PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }
    );
    assert_eq!(
        virtual_to_parent_client_rect(primary_rect, parent_origin),
        PhysicalRect {
            x: 1920,
            y: 360,
            width: 2560,
            height: 1440,
        }
    );
}

#[test]
fn span_uv_rects_handle_negative_coordinates_and_mixed_sizes() {
    // Left monitor: 1920x1080 at (-1920, 0)
    // Primary monitor: 2560x1440 at (0, -360)
    // Union bounds: x=-1920, y=-360, width=4480, height=1440
    let left = make_monitor("mon-left", -1920, 0, 1920, 1080, 40, false);
    let primary = make_monitor("mon-primary", 0, -360, 2560, 1440, 48, true);
    let monitors = vec![left, primary];

    let bounds = compute_virtual_desktop_bounds(&monitors).unwrap();
    assert_eq!(
        bounds,
        PhysicalRect {
            x: -1920,
            y: -360,
            width: 4480,
            height: 1440,
        }
    );

    let uvs = compute_span_uv_rects(&monitors);
    let uv_left = uvs["mon-left"];
    let uv_primary = uvs["mon-primary"];

    assert!((uv_left[0] - 0.0).abs() < 1e-6);
    assert!((uv_left[1] - (360.0 / 1440.0)).abs() < 1e-6);
    assert!((uv_left[2] - (1920.0 / 4480.0)).abs() < 1e-6);
    assert!((uv_left[3] - 1.0).abs() < 1e-6);

    assert!((uv_primary[0] - (1920.0 / 4480.0)).abs() < 1e-6);
    assert!((uv_primary[1] - 0.0).abs() < 1e-6);
    assert!((uv_primary[2] - 1.0).abs() < 1e-6);
    assert!((uv_primary[3] - 1.0).abs() < 1e-6);

    // Single monitor span covers full [0, 0, 1, 1]
    let single = compute_span_uv_rects(&monitors[1..]);
    assert_eq!(single["mon-primary"], [0.0, 0.0, 1.0, 1.0]);

    // Empty slice yields empty map
    assert!(compute_span_uv_rects(&[]).is_empty());
}

#[test]
fn display_config_struct_sizes_match_win32_x64_abi() {
    assert_eq!(display_config_abi_sizes(), (72, 64, 20, 84, 420));
    assert_eq!(
        build_layout_key(0, true, 2560, 1440),
        "layout:0:p1:2560x1440"
    );
    assert_eq!(
        build_layout_key(1, false, 1920, 1080),
        "layout:1:p0:1920x1080"
    );
}

// ============================================================================
// 3. Full-Z-Order Per-Monitor Occlusion & Precedence Tests
// ============================================================================

#[test]
fn unfocused_borderless_game_on_monitor_b_pauses_only_monitor_b_when_per_monitor_enabled() {
    let mon_a = make_monitor("mon-a", 0, 0, 1920, 1080, 40, true);
    let mon_b = make_monitor("mon-b", 1920, 0, 1920, 1080, 40, false);
    let monitors = vec![mon_a, mon_b];

    // Small focused browser window on Monitor A (not maximized, not fullscreen)
    let mut browser = make_window(
        1,
        100,
        Some("firefox.exe"),
        PhysicalRect {
            x: 100,
            y: 100,
            width: 1000,
            height: 700,
        },
        Some("mon-a"),
        0,
    );
    browser.is_focused = true;

    // Unfocused borderless-fullscreen game covering 100% of Monitor B
    let game = make_window(
        2,
        200,
        Some("eldenring.exe"),
        PhysicalRect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        },
        Some("mon-b"),
        1,
    );

    let rules = PerformanceRules::gaming_zero_impact(); // per_monitor_pause = true, focused = KeepRunning, fullscreen = StopFreeMemory
    let decisions = evaluate_pause_state(
        &monitors,
        &[browser.clone(), game.clone()],
        &PowerSnapshot::default(),
        &rules,
        &[],
        false,
    );

    assert_eq!(decisions["mon-a"].action, PauseAction::KeepRunning);
    assert_eq!(decisions["mon-a"].reason, PauseReason::None);

    assert_eq!(decisions["mon-b"].action, PauseAction::StopFreeMemory);
    assert_eq!(decisions["mon-b"].reason, PauseReason::OtherAppFullscreen);
    assert_eq!(
        decisions["mon-b"].triggering_process.as_deref(),
        Some("eldenring.exe")
    );

    // Balanced preset pauses in place (never StopFreeMemory) for both focused and fullscreen apps.
    let balanced_decisions = evaluate_pause_state(
        &monitors,
        &[browser.clone(), game.clone()],
        &PowerSnapshot::default(),
        &PerformanceRules::balanced(),
        &[],
        false,
    );
    assert_eq!(balanced_decisions["mon-a"].action, PauseAction::Pause);
    assert_eq!(balanced_decisions["mon-a"].reason, PauseReason::OtherAppFocused);
    assert_eq!(
        balanced_decisions["mon-a"].triggering_process.as_deref(),
        Some("firefox.exe")
    );
    assert_eq!(balanced_decisions["mon-b"].action, PauseAction::Pause);
    assert_eq!(
        balanced_decisions["mon-b"].reason,
        PauseReason::OtherAppFullscreen
    );
    assert_eq!(
        balanced_decisions["mon-b"].triggering_process.as_deref(),
        Some("eldenring.exe")
    );

    // With per_monitor_pause = false, Monitor B's fullscreen game stops Monitor A too
    let mut global_rules = rules;
    global_rules.per_monitor_pause = false;
    let global_decisions = evaluate_pause_state(
        &monitors,
        &[browser, game],
        &PowerSnapshot::default(),
        &global_rules,
        &[],
        false,
    );
    assert_eq!(global_decisions["mon-a"].action, PauseAction::StopFreeMemory);
    assert_eq!(
        global_decisions["mon-a"].reason,
        PauseReason::OtherAppFullscreen
    );
    assert_eq!(global_decisions["mon-b"].action, PauseAction::StopFreeMemory);
}

#[test]
fn anti_cheat_inaccessible_process_still_triggers_fullscreen_pause() {
    let mon_a = make_monitor("mon-a", 0, 0, 2560, 1440, 48, true);
    // OpenProcess returned ERROR_ACCESS_DENIED -> process_name is None, rect covers >=98%
    let anticheat_game = make_window(
        42,
        4242,
        None,
        PhysicalRect {
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        },
        None, // also verifies geometric monitor resolution when monitor_key is None
        0,
    );

    // Balanced preset pauses in place on fullscreen anti-cheat games.
    let balanced_decisions = evaluate_pause_state(
        std::slice::from_ref(&mon_a),
        std::slice::from_ref(&anticheat_game),
        &PowerSnapshot::default(),
        &PerformanceRules::balanced(),
        &[],
        false,
    );
    assert_eq!(balanced_decisions["mon-a"].action, PauseAction::Pause);
    assert_eq!(
        balanced_decisions["mon-a"].reason,
        PauseReason::OtherAppFullscreen
    );
    assert_eq!(balanced_decisions["mon-a"].triggering_process, None);

    // Gaming Zero-Impact preset stops and frees memory on fullscreen anti-cheat games.
    let gaming_decisions = evaluate_pause_state(
        &[mon_a],
        &[anticheat_game],
        &PowerSnapshot::default(),
        &PerformanceRules::gaming_zero_impact(),
        &[],
        false,
    );
    assert_eq!(
        gaming_decisions["mon-a"].action,
        PauseAction::StopFreeMemory
    );
    assert_eq!(
        gaming_decisions["mon-a"].reason,
        PauseReason::OtherAppFullscreen
    );
    assert_eq!(gaming_decisions["mon-a"].triggering_process, None);
}

#[test]
fn per_app_keep_running_overrides_global_fullscreen_pause() {
    let mon_a = make_monitor("mon-a", 0, 0, 1920, 1080, 40, true);
    let mon_b = make_monitor("mon-b", 1920, 0, 1920, 1080, 40, false);

    let vlc_fs = make_window(
        10,
        555,
        Some("vlc.exe"),
        PhysicalRect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        },
        Some("mon-b"),
        0,
    );

    let app_rules = vec![make_app_rule(
        "VLC.EXE", // case-insensitive matching
        AppRuleCondition::Fullscreen,
        PauseAction::KeepRunning,
        true,
        None,
    )];

    let mut rules = PerformanceRules::balanced();
    rules.per_monitor_pause = false; // even in global mode, exempted app must NOT pause mon-a or mon-b

    let decisions = evaluate_pause_state_with_quns(
        &[mon_a, mon_b],
        &[vlc_fs],
        &PowerSnapshot::default(),
        &rules,
        &app_rules,
        false,
        UserNotificationState::RunningD3dFullScreen,
    );

    assert_eq!(decisions["mon-b"].action, PauseAction::KeepRunning);
    assert!(decisions["mon-b"].overridden_by_app_rule);
    assert_eq!(decisions["mon-a"].action, PauseAction::KeepRunning);
}

#[test]
fn precedence_manual_over_sleep_over_rdp_over_app_rule_over_battery_saver() {
    let mon = make_monitor("mon-a", 0, 0, 1920, 1080, 40, true);
    let monitors = vec![mon];
    let rules = PerformanceRules::balanced();
    let app_rules = vec![
        make_app_rule(
            "blender.exe",
            AppRuleCondition::Running,
            PauseAction::LoadProfile,
            true,
            Some("profile-render"),
        ),
        make_app_rule(
            "disabled.exe",
            AppRuleCondition::Running,
            PauseAction::StopFreeMemory,
            false,
            None,
        ),
    ];

    let blender = make_window(
        7,
        700,
        Some("blender.exe"),
        PhysicalRect {
            x: 50,
            y: 50,
            width: 800,
            height: 600,
        },
        Some("mon-a"),
        0,
    );

    // 1. Manual Pause wins over everything (even Sleep, RDP, AppRule, Battery Saver)
    let all_power = PowerSnapshot {
        on_battery: true,
        battery_saver: true,
        is_rdp: true,
        is_locked: true,
        display_off: true,
        is_suspended: true,
    };
    let d_manual = evaluate_pause_state(&monitors, std::slice::from_ref(&blender), &all_power, &rules, &app_rules, true);
    assert_eq!(d_manual["mon-a"].action, PauseAction::Pause);
    assert_eq!(d_manual["mon-a"].reason, PauseReason::Manual);

    // 2. Sleep/Lock wins over RDP & AppRule
    let d_sleep = evaluate_pause_state(&monitors, std::slice::from_ref(&blender), &all_power, &rules, &app_rules, false);
    assert_eq!(d_sleep["mon-a"].action, PauseAction::StopFreeMemory);
    assert_eq!(d_sleep["mon-a"].reason, PauseReason::SleepOrLock);

    // 3. RDP wins over AppRule & Battery Saver when pause_on_rdp = true
    let rdp_power = PowerSnapshot {
        is_rdp: true,
        battery_saver: true,
        ..Default::default()
    };
    let d_rdp = evaluate_pause_state(&monitors, std::slice::from_ref(&blender), &rdp_power, &rules, &app_rules, false);
    assert_eq!(d_rdp["mon-a"].action, PauseAction::Pause);
    assert_eq!(d_rdp["mon-a"].reason, PauseReason::RdpSession);

    // 4. Per-App Rule wins over Battery Saver when not manual/locked/RDP
    let saver_power = PowerSnapshot {
        on_battery: true,
        battery_saver: true,
        ..Default::default()
    };
    let d_app = evaluate_pause_state(&monitors, &[blender], &saver_power, &rules, &app_rules, false);
    assert_eq!(d_app["mon-a"].action, PauseAction::LoadProfile);
    assert_eq!(d_app["mon-a"].reason, PauseReason::AppRule);
    assert_eq!(
        d_app["mon-a"].load_profile_id.as_deref(),
        Some("profile-render")
    );

    // 5. Battery Saver fires when no higher-precedence rule matches (and disabled app rule is ignored)
    let disabled_win = make_window(
        8,
        800,
        Some("disabled.exe"),
        PhysicalRect {
            x: 10,
            y: 10,
            width: 500,
            height: 400,
        },
        Some("mon-a"),
        0,
    );
    let d_saver = evaluate_pause_state(&monitors, &[disabled_win], &saver_power, &rules, &app_rules, false);
    assert_eq!(d_saver["mon-a"].action, PauseAction::Pause);
    assert_eq!(d_saver["mon-a"].reason, PauseReason::BatterySaver);

    // 6. Maximized >=95% rcWork without IsZoomed triggers OtherAppMaximized
    let near_max = make_window(
        9,
        900,
        Some("code.exe"),
        PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040, // 100% of rcWork (1920x1040), 96.3% of rcMonitor (< 98%)
        },
        Some("mon-a"),
        0,
    );
    let d_max = evaluate_pause_state(
        &monitors,
        &[near_max],
        &PowerSnapshot::default(),
        &rules,
        &[],
        false,
    );
    assert_eq!(d_max["mon-a"].action, PauseAction::Pause);
    assert_eq!(d_max["mon-a"].reason, PauseReason::OtherAppMaximized);
    assert_eq!(d_max["mon-a"].triggering_process.as_deref(), Some("code.exe"));
}

#[test]
fn summarize_running_processes_deduplicates_and_merges_flags() {
    let mon = make_monitor("mon-a", 0, 0, 1920, 1080, 40, true);
    let mut w1 = make_window(
        1,
        50,
        Some("Discord.exe"),
        PhysicalRect {
            x: 10,
            y: 10,
            width: 800,
            height: 600,
        },
        Some("mon-a"),
        0,
    );
    w1.window_title = String::new();
    let mut w2 = make_window(
        2,
        50,
        Some("discord.exe"),
        PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        },
        Some("mon-a"),
        1,
    );
    w2.window_title = "Discord Main".to_string();
    w2.is_maximized = true;
    let unknown = make_window(
        3,
        60,
        None,
        PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        Some("mon-a"),
        2,
    );

    let list = summarize_running_processes(&[mon], &[w1, w2, unknown]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].process_name, "discord.exe");
    assert_eq!(list[0].window_title, "Discord Main");
    assert!(list[0].is_maximized);
    assert!(!list[0].is_fullscreen);
}

#[test]
fn focused_or_maximized_wallpaper_ui_never_pauses_or_stops_wallpapers() {
    assert!(is_ignored_process_name("soraaura.exe"));
    assert!(is_ignored_process_name("SoraAura.exe"));
    assert!(is_ignored_process_name("SoraAuraDaemon.exe"));
    assert!(is_ignored_process_name("SORAAURADAEMON.EXE"));
    assert!(is_ignored_process_name("wallpaper-ui.exe"));
    assert!(is_ignored_process_name("Wallpaper-UI.EXE"));
    assert!(is_ignored_process_name("wallpaper-daemon.exe"));
    assert!(is_ignored_process_name("WALLPAPER-DAEMON.EXE"));
    assert!(!is_ignored_process_name("antigravity.exe"));
    assert!(!is_ignored_process_name("cs2.exe"));

    let mon_a = make_monitor("mon-a", 0, 0, 1920, 1080, 40, true);
    let mon_b = make_monitor("mon-b", 1920, 0, 1920, 1080, 40, false);

    let mut ui_win = make_window(
        101,
        1001,
        Some("SoraAura.exe"),
        PhysicalRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        Some("mon-a"),
        0,
    );
    ui_win.is_focused = true;
    ui_win.is_maximized = true;

    let mut daemon_win = make_window(
        102,
        1002,
        Some("SoraAuraDaemon.exe"),
        PhysicalRect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1040,
        },
        Some("mon-b"),
        1,
    );
    daemon_win.is_maximized = true;

    // Even under the most aggressive rules (pause on focus, stop on maximized/fullscreen, global pause),
    // Sora Aura's own UI and daemon windows MUST NEVER pause or stop wallpapers.
    let mut aggressive_rules = PerformanceRules::gaming_zero_impact();
    aggressive_rules.on_other_app_focused = PauseAction::Pause;
    aggressive_rules.on_other_app_maximized = PauseAction::StopFreeMemory;
    aggressive_rules.per_monitor_pause = false;

    let decisions = evaluate_pause_state(
        &[mon_a, mon_b],
        &[ui_win, daemon_win],
        &PowerSnapshot::default(),
        &aggressive_rules,
        &[],
        false,
    );

    assert_eq!(decisions["mon-a"].action, PauseAction::KeepRunning);
    assert_eq!(decisions["mon-a"].reason, PauseReason::None);
    assert_eq!(decisions["mon-a"].triggering_process, None);
    assert_eq!(decisions["mon-b"].action, PauseAction::KeepRunning);
    assert_eq!(decisions["mon-b"].reason, PauseReason::None);
    assert_eq!(decisions["mon-b"].triggering_process, None);
}

// ============================================================================
// 4. Power, Backoff, Debounce & System Pure Helpers Tests
// ============================================================================

#[test]
fn power_flags_and_state_machine_transitions() {
    assert_eq!(parse_system_power_flags(0, 1), (true, true));
    assert_eq!(parse_system_power_flags(1, 0), (false, false));
    assert_eq!(parse_system_power_flags(255, 0), (false, false));

    let mut snap = PowerSnapshot::default();
    assert!(!snap.is_sleep_or_locked());
    assert!(apply_power_event(&mut snap, PowerEvent::SessionLocked));
    assert!(!apply_power_event(&mut snap, PowerEvent::SessionLocked)); // idempotent
    assert!(snap.is_sleep_or_locked());

    assert!(apply_power_event(&mut snap, PowerEvent::SessionUnlocked));
    assert!(!snap.is_sleep_or_locked());

    assert!(apply_power_event(
        &mut snap,
        PowerEvent::DisplayStateChanged { display_off: true }
    ));
    assert!(snap.is_sleep_or_locked());

    let watcher = PowerWatcher::with_snapshot(snap);
    assert!(watcher.snapshot().display_off);
}

#[test]
fn recovery_backoff_schedule_and_reset() {
    let mut backoff = RecoveryBackoff::default();
    assert_eq!(backoff.max_retries(), 5);
    assert!(!backoff.is_exhausted());

    let expected = [
        Duration::from_millis(250),
        Duration::from_millis(500),
        Duration::from_millis(1000),
        Duration::from_millis(2000),
        Duration::from_millis(2000),
    ];
    for (idx, exp) in expected.iter().enumerate() {
        assert_eq!(backoff.next_delay(), Some(*exp));
        assert_eq!(backoff.attempts(), (idx + 1) as u32);
    }
    assert!(backoff.is_exhausted());
    assert_eq!(backoff.next_delay(), None);

    backoff.reset();
    assert!(!backoff.is_exhausted());
    assert_eq!(backoff.attempts(), 0);
    assert_eq!(backoff.next_delay(), Some(Duration::from_millis(250)));
}

#[test]
fn display_change_debounce_coalesces_bursts() {
    let mut debounce = DebounceTracker::for_display_change();
    assert_eq!(debounce.window(), Duration::from_millis(250));
    assert!(!debounce.is_pending());

    let t0 = Instant::now();
    debounce.trigger_at(t0);
    assert!(debounce.is_pending());
    assert!(!debounce.poll_ready_at(t0 + Duration::from_millis(100)));

    // Burst re-trigger pushes deadline to t0 + 450ms
    debounce.trigger_at(t0 + Duration::from_millis(200));
    assert!(!debounce.poll_ready_at(t0 + Duration::from_millis(300)));
    assert!(!debounce.poll_ready_at(t0 + Duration::from_millis(449)));
    assert_eq!(
        debounce.remaining_at(t0 + Duration::from_millis(400)),
        Some(Duration::from_millis(50))
    );

    // Fires exactly once at t0 + 450ms
    assert!(debounce.poll_ready_at(t0 + Duration::from_millis(450)));
    assert!(!debounce.is_pending());
    assert!(!debounce.poll_ready_at(t0 + Duration::from_millis(500)));
}

#[test]
fn taskbar_created_message_registers_nonzero_id() {
    let msg = register_taskbar_created_message();
    assert!(msg >= 0xC000, "Expected registered window message >= 0xC000, got {msg:#x}");
}

#[test]
fn system_pure_helpers_and_wallpaper_guard_metadata() {
    assert_eq!(crate::AUTOSTART_VALUE_NAME, "SoraAura");
    let cmd = format_autostart_command(Path::new(r"C:\Program Files\SoraAura\SoraAuraDaemon.exe"));
    assert_eq!(cmd, r#""C:\Program Files\SoraAura\SoraAuraDaemon.exe""#);

    // #2DD4BF -> ARGB 0xFF2DD4BF / ABGR 0xFFBFD42D
    let from_argb = argb_u32_to_rgba(0xFF2D_D4BF);
    let from_abgr = abgr_u32_to_rgba(0xFFBF_D42D);
    for i in 0..4 {
        assert!((from_argb[i] - from_abgr[i]).abs() < 1e-6);
    }
    assert!((from_argb[0] - (0x2D as f32 / 255.0)).abs() < 1e-6);
    assert!((from_argb[3] - 1.0).abs() < 1e-6);

    // Night Light binary blob
    let mut active_blob = vec![0u8; 32];
    active_blob[18] = 0x15;
    assert_eq!(parse_night_light_blob(&active_blob), 1.0);
    active_blob[18] = 0x13;
    assert_eq!(parse_night_light_blob(&active_blob), 0.0);
    assert_eq!(parse_night_light_blob(&[0x15; 10]), 0.0);

    // Cursor norm with negative monitor origin & clamping
    let left_rect = PhysicalRect {
        x: -1920,
        y: -1080,
        width: 1920,
        height: 1080,
    };
    assert_eq!(cursor_point_to_norm(-960, -540, left_rect), [0.5, 0.5]);
    assert_eq!(cursor_point_to_norm(-3000, 500, left_rect), [0.0, 1.0]);
    assert_eq!(
        cursor_point_to_norm(10, 10, PhysicalRect::default()),
        [0.5, 0.5]
    );

    // WallpaperGuard headless path construction (does not touch live desktop on Drop)
    let guard = WallpaperGuard::from_path(Some(PathBuf::from(r"C:\Windows\Web\Wallpaper\img0.jpg")));
    assert_eq!(
        guard.original_path(),
        Some(Path::new(r"C:\Windows\Web\Wallpaper\img0.jpg"))
    );
    assert!(!guard.is_restored());
}

#[test]
fn multi_monitor_progman_zorder_invariant_never_buries_sibling_surface() {
    let defview = 100;
    let s1 = 4458366;
    let s2 = 4328310;
    let s3 = 5000001;
    let workerw = 999999;

    // Initial raised-desktop Progman child list (top-to-bottom):
    // DefView, WorkerW, plus newly parented monitor surfaces appended at various positions.
    let mut children = vec![
        ProgmanChildNode {
            hwnd: defview,
            class_name: "SHELLDLL_DefView".to_string(),
        },
        ProgmanChildNode {
            hwnd: workerw,
            class_name: "WorkerW".to_string(),
        },
        ProgmanChildNode {
            hwnd: s1,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
        ProgmanChildNode {
            hwnd: s2,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
        ProgmanChildNode {
            hwnd: s3,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
    ];

    // Before placement, all 3 surfaces sit below WorkerW -> unhealthy.
    assert!(!is_progman_surface_zorder_healthy(&children, defview, s1));
    assert!(!is_progman_surface_zorder_healthy(&children, defview, s2));
    assert!(!is_progman_surface_zorder_healthy(&children, defview, s3));

    // Place Monitor 1, then Monitor 2, then Monitor 3 using HWND_BOTTOM for WorkerW.
    apply_progman_surface_placement(&mut children, defview, s1, true);
    assert!(is_progman_surface_zorder_healthy(&children, defview, s1));

    apply_progman_surface_placement(&mut children, defview, s2, true);
    // Placing s2 MUST keep BOTH s1 and s2 simultaneously healthy (no ping-pong!).
    assert!(is_progman_surface_zorder_healthy(&children, defview, s1));
    assert!(is_progman_surface_zorder_healthy(&children, defview, s2));

    apply_progman_surface_placement(&mut children, defview, s3, true);
    assert!(is_progman_surface_zorder_healthy(&children, defview, s1));
    assert!(is_progman_surface_zorder_healthy(&children, defview, s2));
    assert!(is_progman_surface_zorder_healthy(&children, defview, s3));

    // Exact top-to-bottom invariant: DefView -> surfaces -> WorkerW at bottom.
    assert_eq!(children.first().unwrap().hwnd, defview);
    assert_eq!(children.last().unwrap().hwnd, workerw);

    // Regression test: if WorkerW were ever placed immediately after s1 (the old ping-pong bug),
    // s2 becomes buried and is flagged unhealthy.
    let buggy_order = vec![
        ProgmanChildNode {
            hwnd: defview,
            class_name: "SHELLDLL_DefView".to_string(),
        },
        ProgmanChildNode {
            hwnd: s1,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
        ProgmanChildNode {
            hwnd: workerw,
            class_name: "WorkerW".to_string(),
        },
        ProgmanChildNode {
            hwnd: s2,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
    ];
    assert!(is_progman_surface_zorder_healthy(&buggy_order, defview, s1));
    assert!(!is_progman_surface_zorder_healthy(&buggy_order, defview, s2));

    // Simulate Win+D / shell reset hoisting WorkerW above all surfaces, then verify heal pass
    // (place unhealthy surfaces after DefView, then push WorkerW to bottom ONCE).
    let mut buried = vec![
        ProgmanChildNode {
            hwnd: defview,
            class_name: "SHELLDLL_DefView".to_string(),
        },
        ProgmanChildNode {
            hwnd: workerw,
            class_name: "WorkerW".to_string(),
        },
        ProgmanChildNode {
            hwnd: s1,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
        ProgmanChildNode {
            hwnd: s2,
            class_name: "RweDesktopRenderSurface".to_string(),
        },
    ];
    assert!(!is_progman_surface_zorder_healthy(&buried, defview, s1));
    assert!(!is_progman_surface_zorder_healthy(&buried, defview, s2));

    apply_progman_surface_placement(&mut buried, defview, s1, false);
    apply_progman_surface_placement(&mut buried, defview, s2, false);
    push_progman_workerws_to_bottom_model(&mut buried);

    assert!(is_progman_surface_zorder_healthy(&buried, defview, s1));
    assert!(is_progman_surface_zorder_healthy(&buried, defview, s2));
    assert_eq!(buried.last().unwrap().hwnd, workerw);
}

#[test]
fn win_event_location_change_filter_skips_shell_and_render_surface_churn() {
    assert!(should_ignore_win_event_location_change("WorkerW"));
    assert!(should_ignore_win_event_location_change("workerw"));
    assert!(should_ignore_win_event_location_change("Progman"));
    assert!(should_ignore_win_event_location_change("SoraAuraRenderSurface"));
    assert!(should_ignore_win_event_location_change("SoraAuraTaskbarWidget"));
    assert!(should_ignore_win_event_location_change("SoraAuraDesktopWidget"));
    assert!(should_ignore_win_event_location_change("SoraAuraTrayMenu"));
    assert!(should_ignore_win_event_location_change("RweDesktopRenderSurface"));
    assert!(should_ignore_win_event_location_change("RweMonitorIdentifyOverlay"));
    assert!(should_ignore_win_event_location_change("RweTaskbarWidgetOverlay"));
    assert!(!should_ignore_win_event_location_change("Chrome_WidgetWin_1"));
    assert!(!should_ignore_win_event_location_change("ApplicationFrameWindow"));
}

// ============================================================================
// 4b. Taskbar Styler & System Metrics Unit Tests
// ============================================================================

#[test]
fn taskbar_rgba_to_abgr_packs_exact_dwm_byte_order() {
    use crate::taskbar::rgba_to_abgr;
    // R=0x0A, G=0x0E, B=0x17, A=0xB4 -> 0xAABBGGRR = 0xB4170E0A
    assert_eq!(rgba_to_abgr([0x0A, 0x0E, 0x17, 0xB4]), 0xB417_0E0A);
    assert_eq!(rgba_to_abgr([255, 0, 0, 255]), 0xFF00_00FF);
    assert_eq!(rgba_to_abgr([0, 255, 0, 128]), 0x8000_FF00);
    assert_eq!(rgba_to_abgr([0, 0, 255, 1]), 0x01FF_0000);
}

#[test]
fn taskbar_accent_policy_enforces_acrylic_flags_zero_alpha_min_1_and_win11_blur_upgrade() {
    use crate::taskbar::{
        ACCENT_DISABLED, ACCENT_ENABLE_ACRYLICBLURBEHIND, ACCENT_ENABLE_BLURBEHIND,
        ACCENT_ENABLE_GRADIENT, ACCENT_ENABLE_TRANSPARENTGRADIENT, build_accent_policy,
    };
    use rwe_core::{TaskbarRuleAppearance, TaskbarStyle};

    // Acrylic MUST use flags=0 and clamp alpha == 0 to 1.
    let acrylic_zero = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Acrylic, [10, 14, 23, 0], false),
        26300,
    );
    assert_eq!(acrylic_zero.accent_state, ACCENT_ENABLE_ACRYLICBLURBEHIND);
    assert_eq!(acrylic_zero.accent_flags, 0);
    assert_eq!(acrylic_zero.gradient_color >> 24, 1);

    // Win10 Blur stays ACCENT_ENABLE_BLURBEHIND (3) with flags=2.
    let win10_blur = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Blur, [10, 14, 23, 80], false),
        19045,
    );
    assert_eq!(win10_blur.accent_state, ACCENT_ENABLE_BLURBEHIND);
    assert_eq!(win10_blur.accent_flags, 2);

    // Win11 Blur auto-upgrades to Acrylic (4) with flags=0 and alpha >= 1.
    let win11_blur = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Blur, [10, 14, 23, 0], false),
        22000,
    );
    assert_eq!(win11_blur.accent_state, ACCENT_ENABLE_ACRYLICBLURBEHIND);
    assert_eq!(win11_blur.accent_flags, 0);
    assert_eq!(win11_blur.gradient_color >> 24, 1);

    // Clear with alpha 0 -> state 2, flags 2, color 0.
    let clear = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Clear, [10, 14, 23, 0], false),
        26300,
    );
    assert_eq!(clear.accent_state, ACCENT_ENABLE_TRANSPARENTGRADIENT);
    assert_eq!(clear.accent_flags, 2);
    assert_eq!(clear.gradient_color, 0);

    // Opaque alpha=255 -> state 1, alpha=200 -> state 2.
    let opaque_full = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Opaque, [10, 14, 23, 255], false),
        26300,
    );
    assert_eq!(opaque_full.accent_state, ACCENT_ENABLE_GRADIENT);
    assert_eq!(opaque_full.accent_flags, 2);

    let opaque_semi = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Opaque, [10, 14, 23, 200], false),
        26300,
    );
    assert_eq!(opaque_semi.accent_state, ACCENT_ENABLE_TRANSPARENTGRADIENT);
    assert_eq!(opaque_semi.accent_flags, 2);

    // Normal -> ACCENT_DISABLED.
    let normal = build_accent_policy(
        TaskbarRuleAppearance::new(TaskbarStyle::Normal, [10, 14, 23, 255], true),
        26300,
    );
    assert_eq!(normal.accent_state, ACCENT_DISABLED);
    assert_eq!(normal.accent_flags, 0);
    assert_eq!(normal.gradient_color, 0);
}

#[test]
fn taskbar_rule_precedence_fullscreen_gt_battery_gt_start_gt_maximized_gt_desktop() {
    use crate::taskbar::resolve_taskbar_appearance;
    use rwe_core::{TaskbarRuleAppearance, TaskbarSettings, TaskbarStyle};

    let cfg = TaskbarSettings {
        enabled: true,
        desktop: TaskbarRuleAppearance::new(TaskbarStyle::Clear, [0, 0, 0, 0], false),
        rules: rwe_core::TaskbarDynamicRules {
            on_maximized: Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Blur,
                [10, 14, 23, 120],
                false,
            )),
            on_start_open: Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Acrylic,
                [10, 14, 23, 210],
                false,
            )),
            on_battery: Some(TaskbarRuleAppearance::new(
                TaskbarStyle::Opaque,
                [10, 14, 23, 255],
                false,
            )),
            restore_on_fullscreen: true,
        },
        ..Default::default()
    };

    let ac = PowerSnapshot::default();
    let battery = PowerSnapshot {
        on_battery: true,
        ..PowerSnapshot::default()
    };

    // 1. Disabled -> Normal regardless of all flags.
    let mut disabled = cfg.clone();
    disabled.enabled = false;
    assert_eq!(
        resolve_taskbar_appearance(&disabled, false, true, true, &battery).style,
        TaskbarStyle::Normal
    );

    // 2. Fullscreen wins over Battery, Start, Maximized, Desktop.
    assert_eq!(
        resolve_taskbar_appearance(&cfg, true, true, true, &battery).style,
        TaskbarStyle::Normal
    );

    // 3. Battery wins over Start, Maximized, Desktop.
    assert_eq!(
        resolve_taskbar_appearance(&cfg, false, true, true, &battery).style,
        TaskbarStyle::Opaque
    );

    // 4. Start wins over Maximized & Desktop.
    assert_eq!(
        resolve_taskbar_appearance(&cfg, false, true, true, &ac).style,
        TaskbarStyle::Acrylic
    );

    // 5. Maximized wins over Desktop.
    assert_eq!(
        resolve_taskbar_appearance(&cfg, false, true, false, &ac).style,
        TaskbarStyle::Blur
    );

    // 6. Idle desktop fallback.
    assert_eq!(
        resolve_taskbar_appearance(&cfg, false, false, false, &ac).style,
        TaskbarStyle::Clear
    );
}

#[test]
fn taskbar_architecture_classifier_and_flyout_matcher() {
    use crate::taskbar::{classify_architecture_from_probe, is_shell_flyout_process_and_class};
    use rwe_core::TaskbarArchitecture;

    assert_eq!(
        classify_architecture_from_probe(19045, 0),
        TaskbarArchitecture::Classic
    );
    assert_eq!(
        classify_architecture_from_probe(22000, 2),
        TaskbarArchitecture::Mixed
    );
    assert_eq!(
        classify_architecture_from_probe(26300, 1),
        TaskbarArchitecture::Xaml
    );

    assert!(is_shell_flyout_process_and_class(
        "StartMenuExperienceHost.exe",
        "Windows.UI.Core.CoreWindow"
    ));
    assert!(is_shell_flyout_process_and_class(
        "SearchHost.exe",
        "Windows.UI.Core.CoreWindow"
    ));
    assert!(is_shell_flyout_process_and_class(
        "ShellExperienceHost.exe",
        "XamlExplorerHostIslandWindow"
    ));
    assert!(is_shell_flyout_process_and_class(
        "Widgets.exe",
        "Windows.UI.Core.CoreWindow"
    ));
    assert!(!is_shell_flyout_process_and_class(
        "notepad.exe",
        "Notepad"
    ));
}

#[test]
fn sysmetrics_pure_cpu_rate_and_formatting_helpers() {
    use crate::sysmetrics::{
        CpuTimesSample, SystemMetricsCollector, compute_cpu_percent, compute_rate_bps,
        format_bytes_rate,
    };

    // Kernel includes idle: delta_total = 800 + 200 = 1000, delta_idle = 600 -> busy = 400 (40%).
    let prev = CpuTimesSample {
        idle: 1000,
        kernel: 2000,
        user: 500,
    };
    let cur = CpuTimesSample {
        idle: 1600,
        kernel: 2800,
        user: 700,
    };
    let pct = compute_cpu_percent(prev, cur);
    assert!((pct - 40.0).abs() < 0.01, "expected 40.0%, got {pct}");

    // Zero delta returns 0% safely.
    assert_eq!(compute_cpu_percent(cur, cur), 0.0);

    // Rate calculation & counter reset guard.
    assert_eq!(compute_rate_bps(1_000, 3_000, 2.0), 1_000);
    assert_eq!(compute_rate_bps(5_000, 1_000, 1.0), 0);
    assert_eq!(compute_rate_bps(0, 1_000, 0.0), 0);

    // Human formatting.
    assert_eq!(format_bytes_rate(0), "0K");
    assert_eq!(format_bytes_rate(512), "512B");
    assert_eq!(format_bytes_rate(2_048), "2.0K");
    assert_eq!(format_bytes_rate(320 * 1024), "320K");
    assert_eq!(format_bytes_rate(1_572_864), "1.5M");
    assert_eq!(format_bytes_rate(2 * 1024 * 1024 * 1024), "2.0G");

    // Live Win32 smoke check: RAM total > 0 on Windows.
    let mut collector = SystemMetricsCollector::new();
    let snap = collector.sample();
    assert!(snap.ram_total_bytes > 0);
    assert!(snap.ram_percent <= 100);
}

#[test]
fn taskbar_tap_client_command_formatting_and_clsid_contract() {
    use crate::taskbar_tap_client::{
        RWE_TASKBAR_TAP_CLSID, TAP_DLL_FILENAME, TAP_PIPE_NAME, TaskbarTapClient,
        format_tap_apply_command,
    };

    assert_eq!(
        RWE_TASKBAR_TAP_CLSID,
        windows_core::GUID::from_u128(0x9a4f3c21_7b8e_4d1a_9c6f_3e2b1a8d5f40)
    );
    assert_eq!(TAP_PIPE_NAME, r"\\.\pipe\sora-aura-tap-v1");
    assert_eq!(TAP_DLL_FILENAME, "sora_taskbar_tap.dll");
    assert!(crate::is_tested_tap_windows_build(22621));
    assert!(crate::is_tested_tap_windows_build(26300));
    assert!(crate::is_tested_tap_windows_build(27999));
    assert!(!crate::is_tested_tap_windows_build(19045));
    assert!(!crate::is_tested_tap_windows_build(29000));
    assert!(crate::verify_tap_hello_version("HELLO 1.0.0\n", "1.0.0"));
    assert!(!crate::verify_tap_hello_version("HELLO 0.9.9\n", "1.0.0"));
    assert!(!crate::verify_tap_hello_version("APPLY 0 0\n", "1.0.0"));

    // Kill-switch trips on >= 2 Explorer restarts within 10 minutes, not across > 10 min
    let mut crashes = Vec::new();
    assert!(!crate::record_explorer_crash_and_check_kill_switch(&mut crashes, 1000));
    assert!(crate::record_explorer_crash_and_check_kill_switch(&mut crashes, 1200));
    let mut spaced = Vec::new();
    assert!(!crate::record_explorer_crash_and_check_kill_switch(&mut spaced, 1000));
    assert!(!crate::record_explorer_crash_and_check_kill_switch(&mut spaced, 1700));
    assert_eq!(format_tap_apply_command(0.0, 0.0), "APPLY 0.000 0.000\n");
    assert_eq!(format_tap_apply_command(0.0, 1.0), "APPLY 0.000 1.000\n");
    assert_eq!(format_tap_apply_command(-1.0, 2.5), "APPLY 0.000 1.000\n");

    let client = TaskbarTapClient::new();
    assert!(!client.is_active());
}

#[test]
fn desktop_widget_window_class_is_ignored_by_occlusion() {
    use crate::occlusion::{is_ignored_shell_class, is_ignored_shell_host_process};
    use crate::taskbar::evaluate_monitor_window_flags;

    assert!(is_ignored_shell_class("SoraAuraDesktopWidget"));
    assert!(is_ignored_shell_class("SoraAuraTaskbarWidget"));
    assert!(is_ignored_shell_class("SoraAuraRenderSurface"));
    assert!(is_ignored_shell_class("SoraAuraTrayMenu"));
    assert!(is_ignored_shell_class("NotifyIconOverflowWindow"));
    assert!(is_ignored_shell_class("TopLevelWindowForOverflowXamlIsland"));
    assert!(is_ignored_shell_class("XamlExplorerHostIslandWindow"));
    assert!(is_ignored_shell_class("ControlCenterWindow"));
    assert!(is_ignored_shell_class("RweDesktopWidget"));
    assert!(is_ignored_shell_class("RweTaskbarWidgetOverlay"));
    assert!(is_ignored_shell_class("RweDesktopRenderSurface"));
    assert!(!is_ignored_shell_class("Chrome_WidgetWin_1"));
    assert!(!is_ignored_shell_class("CabinetWClass"));

    assert!(is_ignored_shell_host_process("TextInputHost.exe"));
    assert!(is_ignored_shell_host_process("ShellExperienceHost.exe"));
    assert!(is_ignored_shell_host_process("StartMenuExperienceHost.exe"));
    assert!(!is_ignored_shell_host_process("explorer.exe"));

    // QUNS_BUSY must NOT falsely trigger fullscreen taskbar fallback without a >= 98% window.
    let primary = make_monitor("\\\\.\\DISPLAY1", 0, 0, 1920, 1080, 48, true);
    let (fs_busy, max_busy) =
        evaluate_monitor_window_flags(&primary, &[], crate::UserNotificationState::Busy);
    assert!(!fs_busy);
    assert!(!max_busy);
    let (fs_d3d, _) = evaluate_monitor_window_flags(
        &primary,
        &[],
        crate::UserNotificationState::RunningD3dFullScreen,
    );
    assert!(fs_d3d);
}

#[test]
fn sysmetrics_duration_and_total_bytes_formatting() {
    use crate::sysmetrics::{format_bytes_total, format_duration_hm};

    assert_eq!(format_duration_hm(0), "<1m");
    assert_eq!(format_duration_hm(59), "<1m");
    assert_eq!(format_duration_hm(60), "1m");
    assert_eq!(format_duration_hm(2700), "45m");
    assert_eq!(format_duration_hm(3600), "1h 00m");
    assert_eq!(format_duration_hm(8100), "2h 15m");

    assert_eq!(format_bytes_total(0), "0 B");
    assert_eq!(format_bytes_total(512), "512 B");
    assert_eq!(format_bytes_total(1024), "1 KB");
    assert_eq!(format_bytes_total(512 * 1024), "512 KB");
    assert_eq!(format_bytes_total(48 * 1024 * 1024 + 512 * 1024), "48.5 MB");
    assert_eq!(format_bytes_total(2 * 1024 * 1024 * 1024), "2.00 GB");
}

// ============================================================================
// 5. Interactive Windows Desktop Attach Smoke Test (Explicitly Ignored in CI)
// ============================================================================

#[test]
#[ignore = "requires interactive Windows desktop session"]
fn live_win32_host_attach_create_heal_detach_smoke() {
    let monitors = enumerate_monitors(MonitorIdMode::DevicePath).expect("enumerate monitors");
    assert!(!monitors.is_empty(), "Expected at least 1 active display");

    let mut host = Win32Host::attach().expect("Win32Host::attach");
    assert_ne!(host.attach_strategy(), AttachStrategy::MockHeadless);

    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .unwrap_or(&monitors[0]);
    let handle = host
        .create_monitor_surface(&primary.monitor_key, PhysicalRect::from(primary))
        .expect("create_monitor_surface");
    assert_ne!(handle.hwnd, 0);
    assert!(host.is_surface_alive(handle));

    let _healed = host
        .verify_and_heal_zorder()
        .expect("verify_and_heal_zorder");

    host.destroy_surface(handle).expect("destroy_surface");
    assert!(!host.is_surface_alive(handle));
    host.detach_all().expect("detach_all");
}
