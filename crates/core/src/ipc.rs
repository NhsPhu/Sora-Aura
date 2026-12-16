use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{
    ActivePlaylistState, AppRule, AppSettings, CoreError, CoreResult, DaemonTelemetry,
    DesktopMediaAction, DesktopTimerAction, DesktopWidgetsSettings, HotkeyBinding, LayoutMode,
    MonitorAssignment, MonitorInfo, PerformanceRules, PlaybackOverride, ProcessSummary,
    TaskbarSettings, TaskbarWidgetSettings, UpdateCheckResult, Wallpaper, WeatherCityMatch,
    WidgetPackageInstallResult, WidgetPackageSummary,
};

/// Win32 Named Pipe endpoint shared by `SoraAuraDaemon`, `SoraAura`, and `SoraAuraCli`.
pub const PIPE_NAME: &str = r"\\.\pipe\sora-aura-v1";

/// Current wire protocol version.
pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum JSON payload length per IPC frame (1 MiB).
pub const MAX_IPC_PAYLOAD: usize = 1_048_576;

/// Versioned request/response frame envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpcEnvelope<T> {
    pub protocol_version: u16,
    pub request_id: u64,
    pub payload: T,
}

impl<T> IpcEnvelope<T> {
    pub fn new(request_id: u64, payload: T) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            payload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorTarget {
    All,
    Primary,
    Monitor(String),
    Monitors(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackCommand {
    Pause,
    Resume,
    TogglePause,
    Mute,
    Unmute,
    ToggleMute,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistAction {
    Activate { playlist_id: String },
    Deactivate,
    Next,
    Prev,
    PauseTimer,
    ResumeTimer,
    ToggleTimer,
    Reload { playlist_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    #[default]
    Link,
    Copy,
}

/// Complete client -> daemon IPC request set (`architecture.md` §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum IpcRequest {
    Ping,
    GetTelemetry,
    GetState,
    ApplyWallpaper {
        target: MonitorTarget,
        wallpaper_id: String,
        #[serde(default)]
        layout_mode: Option<LayoutMode>,
    },
    ClearMonitor {
        target: MonitorTarget,
    },
    UpdatePlaybackOverride {
        wallpaper_id: String,
        override_cfg: PlaybackOverride,
        persist: bool,
    },
    UpdateWallpaperProperty {
        wallpaper_id: String,
        prop_key: String,
        value: serde_json::Value,
        persist: bool,
    },
    SetGlobalPlayback {
        command: PlaybackCommand,
    },
    IdentifyMonitors,
    SaveDisplayProfile {
        name: String,
    },
    ApplyDisplayProfile {
        profile_id: String,
    },
    ImportMedia {
        paths: Vec<PathBuf>,
        mode: ImportMode,
    },
    PlaylistControl {
        monitor_key: String,
        action: PlaylistAction,
    },
    UpdatePerformanceRules {
        rules: PerformanceRules,
    },
    UpsertAppRule {
        rule: AppRule,
    },
    DeleteAppRule {
        rule_id: String,
    },
    ListRunningProcesses,
    UpdateSettings {
        settings: AppSettings,
        #[serde(default)]
        hotkeys: Option<Vec<HotkeyBinding>>,
    },
    UpdateTaskbar {
        #[serde(default)]
        taskbar: Option<TaskbarSettings>,
        #[serde(default)]
        widget: Option<TaskbarWidgetSettings>,
    },
    UpdateDesktopWidgets {
        config: DesktopWidgetsSettings,
    },
    SearchWeatherCity {
        query: String,
    },
    RefreshWeatherNow,
    TimerControl {
        action: DesktopTimerAction,
    },
    MediaControl {
        action: DesktopMediaAction,
    },
    ResetDesktopWidgetLayout,
    ListWidgetPackages,
    InstallWidgetPackage {
        path: PathBuf,
        #[serde(default)]
        force: bool,
    },
    UninstallWidgetPackage {
        package_id: String,
    },
    ReloadWidgetPackages,
    CheckForUpdates {
        #[serde(default)]
        repo_slug: Option<String>,
    },
    ReloadDesktopAttachment,
    OpenUi,
    ShutdownDaemon,
}

/// Complete daemon -> client IPC response set (`architecture.md` §5.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong {
        daemon_pid: u32,
        version: String,
        protocol_version: u16,
    },
    Telemetry(DaemonTelemetry),
    State {
        monitors: Vec<MonitorInfo>,
        layout_mode: LayoutMode,
        assignments: BTreeMap<String, MonitorAssignment>,
        settings: AppSettings,
        rules: PerformanceRules,
    },
    Applied {
        applied_monitors: Vec<String>,
        warnings: Vec<String>,
    },
    Ok,
    PlaybackState {
        is_paused: bool,
        is_muted: bool,
    },
    ProfileSaved {
        profile_id: String,
    },
    ImportResult {
        imported: Vec<Wallpaper>,
        skipped: Vec<String>,
        errors: Vec<String>,
    },
    PlaylistState(ActivePlaylistState),
    RunningProcesses(Vec<ProcessSummary>),
    SettingsUpdated {
        hotkey_conflicts: Vec<String>,
    },
    Reloaded {
        strategy_used: String,
        monitors_attached: usize,
    },
    WeatherCities {
        results: Vec<WeatherCityMatch>,
    },
    UpdateInfo(UpdateCheckResult),
    WidgetPackages(Vec<WidgetPackageSummary>),
    WidgetPackageInstalled(WidgetPackageInstallResult),
    Error {
        code: String,
        message: String,
    },
}

/// Writes a length-prefixed (`u32` little-endian) UTF-8 JSON IPC frame to `writer`.
pub fn write_frame<W: Write, T: Serialize>(
    writer: &mut W,
    envelope: &IpcEnvelope<T>,
) -> CoreResult<()> {
    let payload = serde_json::to_vec(envelope)?;
    if payload.is_empty() {
        return Err(CoreError::EmptyPayload);
    }
    if payload.len() > MAX_IPC_PAYLOAD {
        return Err(CoreError::PayloadTooLarge {
            size: payload.len(),
            max: MAX_IPC_PAYLOAD,
        });
    }
    let len_le = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len_le)?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads and validates a length-prefixed (`u32` little-endian) UTF-8 JSON IPC frame from `reader`.
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> CoreResult<IpcEnvelope<T>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let payload_len = u32::from_le_bytes(len_buf) as usize;

    if payload_len == 0 {
        return Err(CoreError::EmptyPayload);
    }
    if payload_len > MAX_IPC_PAYLOAD {
        return Err(CoreError::PayloadTooLarge {
            size: payload_len,
            max: MAX_IPC_PAYLOAD,
        });
    }

    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload)?;

    let envelope: IpcEnvelope<T> = serde_json::from_slice(&payload)?;
    if envelope.protocol_version != PROTOCOL_VERSION {
        return Err(CoreError::ProtocolMismatch {
            expected: PROTOCOL_VERSION,
            actual: envelope.protocol_version,
        });
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::{TaskbarStyle, TaskbarWidgetAnchor};

    #[test]
    fn update_taskbar_ipc_frame_round_trips() {
        let tb = TaskbarSettings {
            enabled: true,
            desktop: crate::TaskbarRuleAppearance {
                style: TaskbarStyle::Blur,
                ..Default::default()
            },
            ..Default::default()
        };

        let widget = TaskbarWidgetSettings {
            enabled: true,
            anchor: TaskbarWidgetAnchor::Right,
            offset_x_px: -24,
            ..Default::default()
        };

        let env = IpcEnvelope::new(
            7,
            IpcRequest::UpdateTaskbar {
                taskbar: Some(tb),
                widget: Some(widget),
            },
        );
        let mut buf = Vec::new();
        write_frame(&mut buf, &env).expect("write_frame must succeed");

        let mut cursor = Cursor::new(buf);
        let decoded: IpcEnvelope<IpcRequest> = read_frame(&mut cursor).expect("read_frame must succeed");
        assert_eq!(decoded, env);
    }

    #[test]
    fn update_taskbar_ipc_partial_params_default_missing_field_to_none() {
        let raw = r#"{"protocol_version":1,"request_id":9,"payload":{"method":"update_taskbar","params":{"taskbar":{"enabled":true}}}}"#;
        let decoded: IpcEnvelope<IpcRequest> = serde_json::from_str(raw).unwrap();
        match decoded.payload {
            IpcRequest::UpdateTaskbar { taskbar, widget } => {
                assert!(taskbar.unwrap().enabled);
                assert!(widget.is_none());
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn desktop_widgets_ipc_requests_and_responses_round_trip() {
        let requests = vec![
            IpcRequest::UpdateDesktopWidgets {
                config: DesktopWidgetsSettings::default(),
            },
            IpcRequest::SearchWeatherCity {
                query: "Ho Chi Minh".to_string(),
            },
            IpcRequest::RefreshWeatherNow,
            IpcRequest::TimerControl {
                action: DesktopTimerAction::Toggle,
            },
            IpcRequest::MediaControl {
                action: DesktopMediaAction::PlayPause,
            },
            IpcRequest::ResetDesktopWidgetLayout,
        ];

        for (idx, req) in requests.into_iter().enumerate() {
            let env = IpcEnvelope::new(idx as u64 + 1, req);
            let mut buf = Vec::new();
            write_frame(&mut buf, &env).unwrap();
            let mut cursor = Cursor::new(buf);
            let decoded: IpcEnvelope<IpcRequest> = read_frame(&mut cursor).unwrap();
            assert_eq!(decoded, env);
        }

        let resp_env = IpcEnvelope::new(
            42,
            IpcResponse::WeatherCities {
                results: vec![WeatherCityMatch {
                    name: "Hanoi".to_string(),
                    admin1: Some("Hanoi".to_string()),
                    country: Some("Vietnam".to_string()),
                    latitude: 21.0285,
                    longitude: 105.8542,
                }],
            },
        );
        let mut buf = Vec::new();
        write_frame(&mut buf, &resp_env).unwrap();
        let mut cursor = Cursor::new(buf);
        let decoded: IpcEnvelope<IpcResponse> = read_frame(&mut cursor).unwrap();
        assert_eq!(decoded, resp_env);
    }

    #[test]
    fn check_for_updates_ipc_round_trips_and_defaults_optional_slug() {
        let reqs = [
            IpcRequest::CheckForUpdates { repo_slug: None },
            IpcRequest::CheckForUpdates {
                repo_slug: Some("sora-aura/sora-aura".to_string()),
            },
        ];
        for (idx, req) in reqs.into_iter().enumerate() {
            let env = IpcEnvelope::new(100 + idx as u64, req);
            let mut buf = Vec::new();
            write_frame(&mut buf, &env).unwrap();
            let mut cursor = Cursor::new(buf);
            let decoded: IpcEnvelope<IpcRequest> = read_frame(&mut cursor).unwrap();
            assert_eq!(decoded, env);
        }

        // Missing repo_slug field in params defaults cleanly to None
        let raw = r#"{"protocol_version":1,"request_id":105,"payload":{"method":"check_for_updates","params":{}}}"#;
        let decoded: IpcEnvelope<IpcRequest> = serde_json::from_str(raw).unwrap();
        assert_eq!(
            decoded.payload,
            IpcRequest::CheckForUpdates { repo_slug: None }
        );

        let resp_env = IpcEnvelope::new(
            106,
            IpcResponse::UpdateInfo(UpdateCheckResult {
                status: crate::UpdateCheckStatus::UpdateAvailable,
                current_version: "1.0.0".to_string(),
                latest_version: Some("1.0.1".to_string()),
                release_name: Some("v1.0.1 Hotfix".to_string()),
                release_notes: Some("Bug fixes".to_string()),
                html_url: Some("https://github.com/sora-aura/sora-aura/releases/tag/v1.0.1".to_string()),
                published_at: Some("2026-12-25T12:00:00Z".to_string()),
                message: "Update available: v1.0.1".to_string(),
            }),
        );
        let mut buf = Vec::new();
        write_frame(&mut buf, &resp_env).unwrap();
        let mut cursor = Cursor::new(buf);
        let decoded_resp: IpcEnvelope<IpcResponse> = read_frame(&mut cursor).unwrap();
        assert_eq!(decoded_resp, resp_env);
    }

    #[test]
    fn ipc_parser_fuzz_malformed_frames() {
        // 1. Zero-length frame must fail
        let mut cur = Cursor::new(0u32.to_le_bytes().to_vec());
        assert!(read_frame::<_, IpcRequest>(&mut cur).is_err());

        // 2. Oversized (> 1 MiB) length header must fail without allocating huge buffers
        let oversized = ((MAX_IPC_PAYLOAD as u32) + 1).to_le_bytes().to_vec();
        let mut cur = Cursor::new(oversized);
        assert!(matches!(
            read_frame::<_, IpcRequest>(&mut cur),
            Err(CoreError::PayloadTooLarge { .. })
        ));

        // 3. Truncated payload must fail cleanly
        let mut trunc = 32u32.to_le_bytes().to_vec();
        trunc.extend_from_slice(b"{\"protocol_version\":1");
        let mut cur = Cursor::new(trunc);
        assert!(read_frame::<_, IpcRequest>(&mut cur).is_err());

        // 4. Invalid UTF-8 payload must fail cleanly
        let bad_utf8: &[u8] = &[0xFF, 0xFE, 0xFD, 0x80, 0x81];
        let mut frame = (bad_utf8.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(bad_utf8);
        let mut cur = Cursor::new(frame);
        assert!(read_frame::<_, IpcRequest>(&mut cur).is_err());

        // 5. Protocol version mismatch (0, 2, 999) must fail with ProtocolMismatch
        for bad_ver in [0u16, 2, 999] {
            let json = format!(
                r#"{{"protocol_version":{bad_ver},"request_id":1,"payload":{{"method":"ping"}}}}"#
            );
            let mut frame = (json.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(json.as_bytes());
            let mut cur = Cursor::new(frame);
            assert!(matches!(
                read_frame::<_, IpcRequest>(&mut cur),
                Err(CoreError::ProtocolMismatch {
                    expected: PROTOCOL_VERSION,
                    actual
                }) if actual == bad_ver
            ));
        }

        // 6. Deeply nested JSON must fail cleanly without stack overflow
        let nested = "[".repeat(256) + &"]".repeat(256);
        let mut frame = (nested.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(nested.as_bytes());
        let mut cur = Cursor::new(frame);
        assert!(read_frame::<_, IpcRequest>(&mut cur).is_err());

        // 7. 200 deterministic pseudo-random malformed frames must never panic
        let mut seed: u64 = 0x5EED_C0DE_1234_5678;
        for i in 0..200usize {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = ((seed >> 32) as usize % 96) + 1;
            let mut bytes = Vec::with_capacity(4 + len);
            bytes.extend_from_slice(&(len as u32).to_le_bytes());
            for j in 0..len {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(j as u64 + i as u64);
                bytes.push((seed >> 56) as u8);
            }
            let mut cur = Cursor::new(bytes);
            let _ = read_frame::<_, IpcRequest>(&mut cur);
        }
    }

    #[test]
    fn widget_package_ipc_requests_and_responses_round_trip() {
        let reqs = vec![
            IpcRequest::ListWidgetPackages,
            IpcRequest::InstallWidgetPackage {
                path: PathBuf::from("C:/widgets/clock.soraw"),
                force: true,
            },
            IpcRequest::UninstallWidgetPackage {
                package_id: "sora-clock-mini".into(),
            },
            IpcRequest::ReloadWidgetPackages,
        ];
        for (idx, req) in reqs.into_iter().enumerate() {
            let env = IpcEnvelope::new(200 + idx as u64, req);
            let mut buf = Vec::new();
            write_frame(&mut buf, &env).unwrap();
            let mut cursor = Cursor::new(buf);
            let decoded: IpcEnvelope<IpcRequest> = read_frame(&mut cursor).unwrap();
            assert_eq!(decoded, env);
        }

        let summary = WidgetPackageSummary {
            id: "sora-clock-mini".into(),
            name_vi: "Đồng hồ Mini".into(),
            name_en: "Mini Clock".into(),
            description_vi: String::new(),
            description_en: String::new(),
            category: crate::WidgetCategory::Clock,
            author: "Sora Aura".into(),
            version: "1.0.0".into(),
            default_width: 280,
            default_height: 120,
            legacy_kind: None,
            legacy_template: None,
            permissions: vec![crate::WidgetPermission::SystemStats],
            blake3_hex: "a".repeat(64),
            signed: false,
            is_builtin: false,
            has_preview: true,
            source_dir: Some(PathBuf::from("C:/SoraAura/widgets/sora-clock-mini")),
            warnings: vec!["unsigned".into()],
        };
        let resps = vec![
            IpcResponse::WidgetPackages(vec![summary.clone()]),
            IpcResponse::WidgetPackageInstalled(WidgetPackageInstallResult {
                package: summary,
                installed_dir: PathBuf::from("C:/SoraAura/widgets/sora-clock-mini"),
                replaced_existing: false,
                warnings: vec!["unsigned".into()],
            }),
        ];
        for (idx, resp) in resps.into_iter().enumerate() {
            let env = IpcEnvelope::new(300 + idx as u64, resp);
            let mut buf = Vec::new();
            write_frame(&mut buf, &env).unwrap();
            let mut cursor = Cursor::new(buf);
            let decoded: IpcEnvelope<IpcResponse> = read_frame(&mut cursor).unwrap();
            assert_eq!(decoded, env);
        }
    }
}
