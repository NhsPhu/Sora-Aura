//! Lightweight scripted IPC CLI (`SoraAuraCli.exe`, `< 50 ms` local Named Pipe client).
//!
//! Connects to `SoraAuraDaemon.exe` over `\\.\pipe\sora-aura-v1` using
//! length-prefixed UTF-8 JSON envelopes (`rwe_core::ipc`).

use std::ffi::OsStr;
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rwe_core::AppPaths;
use rwe_core::ipc::{
    IpcEnvelope, IpcRequest, IpcResponse, MonitorTarget, PIPE_NAME, PlaybackCommand,
    PlaylistAction, read_frame, write_frame,
};
use rwe_core::model::{
    DaemonTelemetry, DesktopWidgetKind, DesktopWidgetStyle, DesktopWidgetsRuntimeStatus,
    DesktopWidgetsSettings, LayoutMode, MonitorAssignment, MonitorInfo, TaskbarStyle,
    TaskbarWidgetAnchor, WidgetAccentTheme, WidgetSurfaceEffect,
};
use rwe_core::widget_pkg::{
    WidgetPackage, WidgetPackageInstallResult, WidgetPackageSummary, install_package,
    pack_package_dir, scan_installed_packages, uninstall_package, validate_package_path,
};
use serde_json::json;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::core::PCWSTR;

const DEFAULT_CONNECT_TIMEOUT_MS: u32 = 2_000;

/// Sub-actions for `SoraAuraCli taskbar <...>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskbarCliAction {
    Status {
        json: bool,
    },
    Enable,
    Disable,
    Style {
        style: TaskbarStyle,
        color_rgba: Option<[u8; 4]>,
    },
    Widget {
        enabled: bool,
        anchor: Option<TaskbarWidgetAnchor>,
        compact: Option<bool>,
    },
}

/// Sub-actions for `SoraAuraCli widgets <...>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetsCliAction {
    Status {
        json: bool,
    },
    Enable {
        kind: DesktopWidgetKind,
    },
    Disable {
        kind: DesktopWidgetKind,
    },
    Preset {
        name: String,
    },
    Theme {
        style: DesktopWidgetStyle,
        accent: Option<WidgetAccentTheme>,
        effect: Option<WidgetSurfaceEffect>,
    },
    Lock,
    Unlock,
    ResetLayout,
    Validate {
        path: PathBuf,
        json: bool,
    },
    Pack {
        dir: PathBuf,
        out: Option<PathBuf>,
        json: bool,
    },
    Install {
        path: PathBuf,
        force: bool,
        json: bool,
    },
    Uninstall {
        package_id: String,
        json: bool,
    },
    List {
        json: bool,
    },
}

/// Parsed CLI command invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    Version,
    Status {
        json: bool,
    },
    Apply {
        wallpaper_id: String,
        target: MonitorTarget,
        layout_mode: Option<LayoutMode>,
    },
    Clear {
        target: MonitorTarget,
    },
    Playback(PlaybackCommand),
    Next {
        monitor_key: String,
    },
    Prev {
        monitor_key: String,
    },
    Profile {
        name_or_id: String,
    },
    Taskbar(TaskbarCliAction),
    Widgets(WidgetsCliAction),
    Reload,
    OpenUi,
    Quit,
}

/// Top-level parsed options including optional `--pipe` override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCli {
    pub pipe_name: String,
    pub command: CliCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliParseError(pub String);

impl std::fmt::Display for CliParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Zero-bloat hand-written CLI argument parser.
pub fn parse_args<I, S>(args: I) -> Result<ParsedCli, CliParseError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let raw: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut pipe_name = PIPE_NAME.to_string();
    let mut tokens: Vec<String> = Vec::with_capacity(raw.len());

    let mut i = 0;
    while i < raw.len() {
        let tok = &raw[i];
        if tok == "--pipe" {
            let val = raw
                .get(i + 1)
                .ok_or_else(|| CliParseError("missing value for --pipe".into()))?;
            pipe_name = val.clone();
            i += 2;
        } else if let Some(val) = tok.strip_prefix("--pipe=") {
            if val.is_empty() {
                return Err(CliParseError("missing value for --pipe=".into()));
            }
            pipe_name = val.to_string();
            i += 1;
        } else if tok == "-control" || tok == "--control" {
            // Compatibility alias for Wallpaper Engine `-control <cmd>` macro scripts.
            i += 1;
        } else {
            tokens.push(tok.clone());
            i += 1;
        }
    }

    if tokens.is_empty() {
        return Ok(ParsedCli {
            pipe_name,
            command: CliCommand::Help,
        });
    }

    let cmd_str = tokens[0].as_str();
    let rest = &tokens[1..];

    let command = match cmd_str {
        "-h" | "--help" | "help" => CliCommand::Help,
        "-V" | "--version" | "version" => CliCommand::Version,
        "status" => {
            let mut json = false;
            for arg in rest {
                match arg.as_str() {
                    "--json" => json = true,
                    "-h" | "--help" => return Ok(ParsedCli { pipe_name, command: CliCommand::Help }),
                    other => {
                        return Err(CliParseError(format!(
                            "unknown flag for `status`: {other}"
                        )));
                    }
                }
            }
            CliCommand::Status { json }
        }
        "apply" | "open" => parse_apply_args(rest)?,
        "clear" => parse_clear_args(rest)?,
        "pause" => {
            ensure_no_extra_args("pause", rest)?;
            CliCommand::Playback(PlaybackCommand::Pause)
        }
        "resume" | "play" => {
            ensure_no_extra_args(cmd_str, rest)?;
            CliCommand::Playback(PlaybackCommand::Resume)
        }
        "toggle-pause" | "toggle_pause" => {
            ensure_no_extra_args(cmd_str, rest)?;
            CliCommand::Playback(PlaybackCommand::TogglePause)
        }
        "mute" => {
            ensure_no_extra_args("mute", rest)?;
            CliCommand::Playback(PlaybackCommand::Mute)
        }
        "unmute" => {
            ensure_no_extra_args("unmute", rest)?;
            CliCommand::Playback(PlaybackCommand::Unmute)
        }
        "toggle-mute" | "toggle_mute" => {
            ensure_no_extra_args(cmd_str, rest)?;
            CliCommand::Playback(PlaybackCommand::ToggleMute)
        }
        "next" => CliCommand::Next {
            monitor_key: parse_optional_monitor_key("next", rest)?,
        },
        "prev" => CliCommand::Prev {
            monitor_key: parse_optional_monitor_key("prev", rest)?,
        },
        "profile" => {
            if rest.is_empty() {
                return Err(CliParseError(
                    "missing profile name or ID: usage `SoraAuraCli profile <name_or_id>`".into(),
                ));
            }
            if rest.len() > 1 {
                return Err(CliParseError(format!(
                    "unexpected extra argument for `profile`: {}",
                    rest[1]
                )));
            }
            CliCommand::Profile {
                name_or_id: rest[0].clone(),
            }
        }
        "taskbar" => parse_taskbar_args(rest)?,
        "widgets" | "widget" => parse_widgets_args(rest)?,
        "reload" => {
            ensure_no_extra_args("reload", rest)?;
            CliCommand::Reload
        }
        "open-ui" | "open_ui" => {
            ensure_no_extra_args(cmd_str, rest)?;
            CliCommand::OpenUi
        }
        "quit" | "shutdown" => {
            ensure_no_extra_args(cmd_str, rest)?;
            CliCommand::Quit
        }
        other => {
            return Err(CliParseError(format!(
                "unknown command `{other}` (run `SoraAuraCli --help` for usage)"
            )));
        }
    };

    Ok(ParsedCli { pipe_name, command })
}

fn ensure_no_extra_args(cmd: &str, rest: &[String]) -> Result<(), CliParseError> {
    if let Some(first) = rest.first() {
        return Err(CliParseError(format!(
            "unexpected argument `{first}` for `{cmd}`"
        )));
    }
    Ok(())
}

fn parse_monitor_target(raw: &str) -> Result<MonitorTarget, CliParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CliParseError("monitor value cannot be empty".into()));
    }
    if trimmed.eq_ignore_ascii_case("all") {
        Ok(MonitorTarget::All)
    } else if trimmed.eq_ignore_ascii_case("primary") {
        Ok(MonitorTarget::Primary)
    } else {
        Ok(MonitorTarget::Monitor(trimmed.to_string()))
    }
}

fn parse_layout_mode(raw: &str) -> Result<LayoutMode, CliParseError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "per-display" | "per_display" | "perdisplay" => Ok(LayoutMode::PerDisplay),
        "span" => Ok(LayoutMode::Span),
        "clone" => Ok(LayoutMode::Clone),
        other => Err(CliParseError(format!(
            "invalid --layout `{other}` (expected: per-display, span, or clone)"
        ))),
    }
}

fn parse_apply_args(rest: &[String]) -> Result<CliCommand, CliParseError> {
    let mut wallpaper_id: Option<String> = None;
    let mut target = MonitorTarget::Primary;
    let mut layout_mode: Option<LayoutMode> = None;

    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--monitor" || arg == "-m" {
            let val = rest
                .get(i + 1)
                .ok_or_else(|| CliParseError("missing value for --monitor".into()))?;
            target = parse_monitor_target(val)?;
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--monitor=") {
            target = parse_monitor_target(val)?;
            i += 1;
        } else if arg == "--layout" || arg == "-l" {
            let val = rest
                .get(i + 1)
                .ok_or_else(|| CliParseError("missing value for --layout".into()))?;
            layout_mode = Some(parse_layout_mode(val)?);
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--layout=") {
            layout_mode = Some(parse_layout_mode(val)?);
            i += 1;
        } else if arg.starts_with('-') {
            return Err(CliParseError(format!("unknown flag for `apply`: {arg}")));
        } else if wallpaper_id.is_none() {
            wallpaper_id = Some(arg.to_string());
            i += 1;
        } else {
            return Err(CliParseError(format!(
                "unexpected positional argument `{arg}` for `apply`"
            )));
        }
    }

    let wallpaper_id = wallpaper_id.ok_or_else(|| {
        CliParseError(
            "missing <wallpaper_id>: usage `SoraAuraCli apply <wallpaper_id> [--monitor <key|all|primary>] [--layout per-display|span|clone]`".into(),
        )
    })?;

    Ok(CliCommand::Apply {
        wallpaper_id,
        target,
        layout_mode,
    })
}

fn parse_clear_args(rest: &[String]) -> Result<CliCommand, CliParseError> {
    let mut target = MonitorTarget::All;
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--monitor" || arg == "-m" {
            let val = rest
                .get(i + 1)
                .ok_or_else(|| CliParseError("missing value for --monitor".into()))?;
            target = parse_monitor_target(val)?;
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--monitor=") {
            target = parse_monitor_target(val)?;
            i += 1;
        } else {
            return Err(CliParseError(format!("unknown argument for `clear`: {arg}")));
        }
    }
    Ok(CliCommand::Clear { target })
}

fn parse_optional_monitor_key(cmd: &str, rest: &[String]) -> Result<String, CliParseError> {
    let mut monitor_key = "primary".to_string();
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i].as_str();
        if arg == "--monitor" || arg == "-m" {
            let val = rest
                .get(i + 1)
                .ok_or_else(|| CliParseError("missing value for --monitor".into()))?;
            if val.trim().is_empty() {
                return Err(CliParseError("monitor value cannot be empty".into()));
            }
            monitor_key = val.trim().to_string();
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--monitor=") {
            if val.trim().is_empty() {
                return Err(CliParseError("monitor value cannot be empty".into()));
            }
            monitor_key = val.trim().to_string();
            i += 1;
        } else {
            return Err(CliParseError(format!("unknown argument for `{cmd}`: {arg}")));
        }
    }
    Ok(monitor_key)
}

fn parse_hex_rgba(raw: &str) -> Result<[u8; 4], CliParseError> {
    let hex = raw.trim().trim_start_matches('#');
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            let g = u8::from_str_radix(&hex[2..4], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            let b = u8::from_str_radix(&hex[4..6], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            Ok([r, g, b, 255])
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            let g = u8::from_str_radix(&hex[2..4], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            let b = u8::from_str_radix(&hex[4..6], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            let a = u8::from_str_radix(&hex[6..8], 16)
                .map_err(|_| CliParseError(format!("invalid hex color `{raw}`")))?;
            Ok([r, g, b, a])
        }
        _ => Err(CliParseError(format!(
            "invalid --color `{raw}` (expected #RRGGBB or #RRGGBBAA)"
        ))),
    }
}

fn parse_taskbar_args(rest: &[String]) -> Result<CliCommand, CliParseError> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err(CliParseError(
            "missing taskbar subcommand: usage `SoraAuraCli taskbar <status|enable|disable|style|widget>`".into(),
        ));
    };
    let tail = &rest[1..];
    match sub {
        "status" => {
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--json" => json = true,
                    other => {
                        return Err(CliParseError(format!(
                            "unknown flag for `taskbar status`: {other}"
                        )));
                    }
                }
            }
            Ok(CliCommand::Taskbar(TaskbarCliAction::Status { json }))
        }
        "enable" | "on" => {
            ensure_no_extra_args("taskbar enable", tail)?;
            Ok(CliCommand::Taskbar(TaskbarCliAction::Enable))
        }
        "disable" | "off" => {
            ensure_no_extra_args("taskbar disable", tail)?;
            Ok(CliCommand::Taskbar(TaskbarCliAction::Disable))
        }
        "style" => {
            let Some(style_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing style: usage `SoraAuraCli taskbar style <normal|clear|blur|acrylic|opaque> [--color #RRGGBBAA]`".into(),
                ));
            };
            let style: TaskbarStyle = style_raw
                .parse()
                .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?;
            let mut color_rgba: Option<[u8; 4]> = None;
            let mut i = 1;
            while i < tail.len() {
                let arg = tail[i].as_str();
                if arg == "--color" || arg == "-c" {
                    let val = tail
                        .get(i + 1)
                        .ok_or_else(|| CliParseError("missing value for --color".into()))?;
                    color_rgba = Some(parse_hex_rgba(val)?);
                    i += 2;
                } else if let Some(val) = arg.strip_prefix("--color=") {
                    color_rgba = Some(parse_hex_rgba(val)?);
                    i += 1;
                } else {
                    return Err(CliParseError(format!(
                        "unknown argument for `taskbar style`: {arg}"
                    )));
                }
            }
            Ok(CliCommand::Taskbar(TaskbarCliAction::Style {
                style,
                color_rgba,
            }))
        }
        "widget" => {
            let Some(state_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing widget state: usage `SoraAuraCli taskbar widget <on|off> [--anchor auto|left|right] [--compact]`".into(),
                ));
            };
            let enabled = match state_raw.to_ascii_lowercase().as_str() {
                "on" | "enable" | "true" | "1" => true,
                "off" | "disable" | "false" | "0" => false,
                other => {
                    return Err(CliParseError(format!(
                        "invalid widget state `{other}` (expected: on or off)"
                    )));
                }
            };
            let mut anchor: Option<TaskbarWidgetAnchor> = None;
            let mut compact: Option<bool> = None;
            let mut i = 1;
            while i < tail.len() {
                let arg = tail[i].as_str();
                if arg == "--anchor" || arg == "-a" {
                    let val = tail
                        .get(i + 1)
                        .ok_or_else(|| CliParseError("missing value for --anchor".into()))?;
                    anchor = Some(
                        val.parse()
                            .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?,
                    );
                    i += 2;
                } else if let Some(val) = arg.strip_prefix("--anchor=") {
                    anchor = Some(
                        val.parse()
                            .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?,
                    );
                    i += 1;
                } else if arg == "--compact" {
                    compact = Some(true);
                    i += 1;
                } else if arg == "--no-compact" {
                    compact = Some(false);
                    i += 1;
                } else {
                    return Err(CliParseError(format!(
                        "unknown argument for `taskbar widget`: {arg}"
                    )));
                }
            }
            Ok(CliCommand::Taskbar(TaskbarCliAction::Widget {
                enabled,
                anchor,
                compact,
            }))
        }
        other => Err(CliParseError(format!(
            "unknown `taskbar` subcommand `{other}` (expected: status, enable, disable, style, widget)"
        ))),
    }
}

fn parse_widgets_args(rest: &[String]) -> Result<CliCommand, CliParseError> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err(CliParseError(
            "missing widgets subcommand: usage `SoraAuraCli widget[s] <status|enable|disable|preset|theme|lock|unlock|reset-layout|validate|pack|install|uninstall|list>`".into(),
        ));
    };
    let tail = &rest[1..];
    match sub {
        "status" => {
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--json" => json = true,
                    other => {
                        return Err(CliParseError(format!(
                            "unknown flag for `widgets status`: {other}"
                        )));
                    }
                }
            }
            Ok(CliCommand::Widgets(WidgetsCliAction::Status { json }))
        }
        "enable" | "on" => {
            let Some(kind_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing widget kind: usage `SoraAuraCli widgets enable <music|clock_calendar|weather|system_monitor|audio_visualizer|network_battery|countdown_timer>`".into(),
                ));
            };
            if tail.len() > 1 {
                return Err(CliParseError(format!(
                    "unexpected extra argument `{}` for `widgets enable`",
                    tail[1]
                )));
            }
            let kind: DesktopWidgetKind = kind_raw
                .parse()
                .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Enable { kind }))
        }
        "disable" | "off" => {
            let Some(kind_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing widget kind: usage `SoraAuraCli widgets disable <music|clock_calendar|weather|system_monitor|audio_visualizer|network_battery|countdown_timer>`".into(),
                ));
            };
            if tail.len() > 1 {
                return Err(CliParseError(format!(
                    "unexpected extra argument `{}` for `widgets disable`",
                    tail[1]
                )));
            }
            let kind: DesktopWidgetKind = kind_raw
                .parse()
                .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Disable { kind }))
        }
        "preset" => {
            let Some(preset_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing preset name: usage `SoraAuraCli widgets preset <aura_classic|sora_classic|liquid_glass|cyber_studio|zen_minimal|anime_editorial|crimson_wuxia|neon_blade|default_trio|creator_desk|minimal_hud|all_off>`".into(),
                ));
            };
            if tail.len() > 1 {
                return Err(CliParseError(format!(
                    "unexpected extra argument `{}` for `widgets preset`",
                    tail[1]
                )));
            }
            let normalized = preset_raw.trim().to_ascii_lowercase().replace('-', "_");
            match normalized.as_str() {
                "aura_classic"
                | "sora_classic"
                | "liquid_glass"
                | "cyber_studio"
                | "zen_minimal"
                | "anime_editorial"
                | "crimson_wuxia"
                | "neon_blade"
                | "default_trio"
                | "creator_desk"
                | "minimal_hud"
                | "all_off" => Ok(CliCommand::Widgets(WidgetsCliAction::Preset {
                    name: normalized,
                })),
                other => Err(CliParseError(format!(
                    "unknown widgets preset `{other}` (expected: aura_classic, sora_classic, liquid_glass, cyber_studio, zen_minimal, anime_editorial, crimson_wuxia, neon_blade, default_trio, creator_desk, minimal_hud, all_off)"
                ))),
            }
        }
        "theme" => {
            let Some(style_raw) = tail.first() else {
                return Err(CliParseError(
                    "missing theme style: usage `SoraAuraCli widgets theme <obsidian_glass|minimal_floating|liquid_aurora|cyber_hud|neon_outline> [accent] [effect]`".into(),
                ));
            };
            if tail.len() > 3 {
                return Err(CliParseError(format!(
                    "unexpected extra argument `{}` for `widgets theme`",
                    tail[3]
                )));
            }
            let style: DesktopWidgetStyle = style_raw
                .parse()
                .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?;
            let accent = match tail.get(1) {
                Some(raw) => Some(
                    raw.parse::<WidgetAccentTheme>()
                        .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?,
                ),
                None => None,
            };
            let effect = match tail.get(2) {
                Some(raw) => Some(
                    raw.parse::<WidgetSurfaceEffect>()
                        .map_err(|e: rwe_core::CoreError| CliParseError(e.to_string()))?,
                ),
                None => None,
            };
            Ok(CliCommand::Widgets(WidgetsCliAction::Theme {
                style,
                accent,
                effect,
            }))
        }
        "lock" => {
            ensure_no_extra_args("widgets lock", tail)?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Lock))
        }
        "unlock" => {
            ensure_no_extra_args("widgets unlock", tail)?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Unlock))
        }
        "reset-layout" | "reset_layout" => {
            ensure_no_extra_args("widgets reset-layout", tail)?;
            Ok(CliCommand::Widgets(WidgetsCliAction::ResetLayout))
        }
        "validate" => {
            let mut path: Option<PathBuf> = None;
            let mut json = false;
            for arg in tail {
                if arg == "--json" {
                    json = true;
                } else if arg.starts_with('-') {
                    return Err(CliParseError(format!(
                        "unknown flag for `widget validate`: {arg}"
                    )));
                } else if path.is_none() {
                    path = Some(PathBuf::from(arg));
                } else {
                    return Err(CliParseError(format!(
                        "unexpected extra argument `{arg}` for `widget validate`"
                    )));
                }
            }
            let path = path.ok_or_else(|| {
                CliParseError(
                    "missing <path>: usage `SoraAuraCli widget validate <path> [--json]`".into(),
                )
            })?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Validate { path, json }))
        }
        "pack" => {
            let mut dir: Option<PathBuf> = None;
            let mut out: Option<PathBuf> = None;
            let mut json = false;
            let mut i = 0;
            while i < tail.len() {
                let arg = tail[i].as_str();
                if arg == "-o" || arg == "--out" {
                    let val = tail
                        .get(i + 1)
                        .ok_or_else(|| CliParseError("missing value for --out".into()))?;
                    if val.trim().is_empty() {
                        return Err(CliParseError("output path for --out cannot be empty".into()));
                    }
                    out = Some(PathBuf::from(val));
                    i += 2;
                } else if let Some(val) = arg.strip_prefix("--out=") {
                    if val.trim().is_empty() {
                        return Err(CliParseError("output path for --out= cannot be empty".into()));
                    }
                    out = Some(PathBuf::from(val));
                    i += 1;
                } else if arg == "--json" {
                    json = true;
                    i += 1;
                } else if arg.starts_with('-') {
                    return Err(CliParseError(format!(
                        "unknown flag for `widget pack`: {arg}"
                    )));
                } else if dir.is_none() {
                    dir = Some(PathBuf::from(arg));
                    i += 1;
                } else {
                    return Err(CliParseError(format!(
                        "unexpected extra argument `{arg}` for `widget pack`"
                    )));
                }
            }
            let dir = dir.ok_or_else(|| {
                CliParseError(
                    "missing <dir>: usage `SoraAuraCli widget pack <dir> [-o|--out <out.soraw>] [--json]`".into(),
                )
            })?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Pack { dir, out, json }))
        }
        "install" => {
            let mut path: Option<PathBuf> = None;
            let mut force = false;
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--force" | "-f" => force = true,
                    "--json" => json = true,
                    other if other.starts_with('-') => {
                        return Err(CliParseError(format!(
                            "unknown flag for `widget install`: {other}"
                        )));
                    }
                    other => {
                        if path.is_none() {
                            path = Some(PathBuf::from(other));
                        } else {
                            return Err(CliParseError(format!(
                                "unexpected extra argument `{other}` for `widget install`"
                            )));
                        }
                    }
                }
            }
            let path = path.ok_or_else(|| {
                CliParseError(
                    "missing <path>: usage `SoraAuraCli widget install <path> [--force] [--json]`"
                        .into(),
                )
            })?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Install {
                path,
                force,
                json,
            }))
        }
        "uninstall" => {
            let mut package_id: Option<String> = None;
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--json" => json = true,
                    other if other.starts_with('-') => {
                        return Err(CliParseError(format!(
                            "unknown flag for `widget uninstall`: {other}"
                        )));
                    }
                    other => {
                        if package_id.is_none() {
                            package_id = Some(other.to_string());
                        } else {
                            return Err(CliParseError(format!(
                                "unexpected extra argument `{other}` for `widget uninstall`"
                            )));
                        }
                    }
                }
            }
            let package_id = package_id.ok_or_else(|| {
                CliParseError(
                    "missing <package_id>: usage `SoraAuraCli widget uninstall <package_id> [--json]`"
                        .into(),
                )
            })?;
            Ok(CliCommand::Widgets(WidgetsCliAction::Uninstall {
                package_id,
                json,
            }))
        }
        "list" => {
            let mut json = false;
            for arg in tail {
                match arg.as_str() {
                    "--json" => json = true,
                    other => {
                        return Err(CliParseError(format!(
                            "unknown flag for `widget list`: {other}"
                        )));
                    }
                }
            }
            Ok(CliCommand::Widgets(WidgetsCliAction::List { json }))
        }
        other => Err(CliParseError(format!(
            "unknown `widgets` subcommand `{other}` (expected: status, enable, disable, preset, theme, lock, unlock, reset-layout, validate, pack, install, uninstall, list)"
        ))),
    }
}

pub fn usage_text() -> &'static str {
    concat!(
        "SoraAuraCli ",
        env!("CARGO_PKG_VERSION"),
        " — Sora Aura Pure-Rust Wallpaper Engine IPC Controller\n\n",
        "USAGE:\n",
        "    SoraAuraCli [--pipe <name>] <COMMAND> [OPTIONS]\n\n",
        "COMMANDS:\n",
        "    status [--json]                                         Query daemon health, telemetry, and display state\n",
        "    apply <wallpaper_id> [--monitor <key|all|primary>]      Apply wallpaper (default monitor: primary)\n",
        "                         [--layout per-display|span|clone]\n",
        "    clear [--monitor <key|all|primary>]                     Clear wallpaper(s) (default: all)\n",
        "    pause | resume | toggle-pause                           Control global playback pause state\n",
        "    mute | unmute | toggle-mute                             Control global audio mute state\n",
        "    next [--monitor <key>]                                  Advance active playlist to next wallpaper\n",
        "    prev [--monitor <key>]                                  Rewind active playlist to previous wallpaper\n",
        "    profile <name_or_id>                                    Apply a saved multi-monitor display profile\n",
        "    taskbar status [--json]                                 Show taskbar style, architecture, widget & system metrics\n",
        "    taskbar enable | disable                                Enable or restore stock Windows taskbar\n",
        "    taskbar style <normal|clear|blur|acrylic|opaque>        Set taskbar style (optional --color #RRGGBBAA)\n",
        "    taskbar widget <on|off> [--anchor auto|left|right]      Toggle taskbar telemetry widget (optional --compact)\n",
        "    widgets status [--json]                                 Show desktop widgets templates, styles, accents, effects & telemetry\n",
        "    widgets enable | disable <kind>                         Enable or disable one of the 7 desktop widgets\n",
        "    widgets preset <aura_classic|liquid_glass|cyber_studio|zen_minimal|\n",
        "                    anime_editorial|crimson_wuxia|neon_blade|\n",
        "                    default_trio|creator_desk|minimal_hud|all_off>\n",
        "                                                            Apply a curated desktop widget desk preset\n",
        "    widgets theme <style> [accent] [effect]                 Apply card style, accent palette & surface effect to all 7 widgets\n",
        "    widgets lock | unlock                                   Lock or unlock desktop widget drag layout globally\n",
        "    widgets reset-layout                                    Reset all desktop widget positions to defaults\n",
        "    widget validate <path> [--json]                         Validate a .soraw/.auraw package or directory offline\n",
        "    widget pack <dir> [-o|--out <out.soraw>] [--json]       Validate and pack a widget directory into a .soraw archive\n",
        "    widget install <path> [--force] [--json]                Install a widget package (via daemon or offline fallback)\n",
        "    widget uninstall <package_id> [--json]                  Uninstall a custom widget package\n",
        "    widget list [--json]                                    List installed widget packages (built-in & custom)\n",
        "    reload                                                  Trigger self-healing Progman/WorkerW re-attach\n",
        "    open-ui                                                 Launch or focus SoraAura.exe\n",
        "    quit                                                    Cleanly restore static desktop & stop daemon\n",
    )
}

// ============================================================================
// Win32 Named Pipe Client Stream
// ============================================================================

struct Win32PipeClient {
    file: File,
    next_request_id: u64,
}

impl Win32PipeClient {
    fn connect(pipe_name: &str, timeout_ms: u32) -> Result<Self, String> {
        let wide = to_wide_null(pipe_name);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(u64::from(timeout_ms));

        loop {
            // SAFETY: `wide` is a valid null-terminated UTF-16 pipe path.
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            };

            match res {
                Ok(handle) if handle != INVALID_HANDLE_VALUE && !handle.is_invalid() => {
                    // SAFETY: `handle` is an exclusively owned valid Win32 file/pipe handle.
                    let file = unsafe { File::from_raw_handle(handle.0) };
                    return Ok(Self {
                        file,
                        next_request_id: 1,
                    });
                }
                Ok(_) => {
                    return Err(format!(
                        "failed to open named pipe `{pipe_name}`: invalid handle returned"
                    ));
                }
                Err(err) => {
                    let code = WIN32_ERROR((err.code().0 & 0xFFFF) as u32);
                    if code == ERROR_FILE_NOT_FOUND {
                        return Err(format!(
                            "Sora Aura daemon is not running (named pipe `{pipe_name}` was not found). Launch SoraAuraDaemon.exe first."
                        ));
                    }
                    if code == ERROR_PIPE_BUSY {
                        let now = std::time::Instant::now();
                        if now >= deadline {
                            return Err(format!(
                                "timed out after {timeout_ms} ms waiting for busy named pipe `{pipe_name}`"
                            ));
                        }
                        let remaining_ms = deadline.duration_since(now).as_millis().min(500) as u32;
                        // SAFETY: `wide` is valid null-terminated UTF-16.
                        let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), remaining_ms.max(50)) };
                        continue;
                    }
                    return Err(format!(
                        "failed to connect to daemon named pipe `{pipe_name}`: {err}"
                    ));
                }
            }
        }
    }

    fn call(&mut self, req: IpcRequest) -> Result<IpcResponse, String> {
        let req_id = self.next_request_id;
        self.next_request_id += 1;
        let env = IpcEnvelope::new(req_id, req);
        write_frame(&mut self.file, &env)
            .map_err(|e| format!("failed to send IPC request: {e}"))?;
        let resp: IpcEnvelope<IpcResponse> =
            read_frame(&mut self.file).map_err(|e| format!("failed to read IPC response: {e}"))?;
        Ok(resp.payload)
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

// ============================================================================
// Command Execution & Formatting
// ============================================================================

fn execute(parsed: ParsedCli) -> Result<String, String> {
    match parsed.command {
        CliCommand::Help => return Ok(usage_text().to_string()),
        CliCommand::Version => {
            return Ok(format!("SoraAuraCli {}", env!("CARGO_PKG_VERSION")));
        }
        CliCommand::Widgets(WidgetsCliAction::Validate { path, json }) => {
            return execute_widget_validate(&path, json);
        }
        CliCommand::Widgets(WidgetsCliAction::Pack { dir, out, json }) => {
            return execute_widget_pack(&dir, out.as_deref(), json);
        }
        CliCommand::Widgets(WidgetsCliAction::Install { path, force, json }) => {
            let widgets_dir = AppPaths::default_windows()
                .map_err(|e| format!("failed to resolve Sora Aura widgets directory: {e}"))?
                .widgets_dir();
            return execute_widget_install_with_dir(
                &parsed.pipe_name,
                &widgets_dir,
                &path,
                force,
                json,
            );
        }
        CliCommand::Widgets(WidgetsCliAction::Uninstall { package_id, json }) => {
            let widgets_dir = AppPaths::default_windows()
                .map_err(|e| format!("failed to resolve Sora Aura widgets directory: {e}"))?
                .widgets_dir();
            return execute_widget_uninstall_with_dir(
                &parsed.pipe_name,
                &widgets_dir,
                &package_id,
                json,
            );
        }
        CliCommand::Widgets(WidgetsCliAction::List { json }) => {
            let widgets_dir = AppPaths::default_windows()
                .map_err(|e| format!("failed to resolve Sora Aura widgets directory: {e}"))?
                .widgets_dir();
            return execute_widget_list_with_dir(&parsed.pipe_name, &widgets_dir, json);
        }
        _ => {}
    }

    let mut client = Win32PipeClient::connect(&parsed.pipe_name, DEFAULT_CONNECT_TIMEOUT_MS)?;

    match parsed.command {
        CliCommand::Help | CliCommand::Version => unreachable!(),
        CliCommand::Status { json: as_json } => {
            let pong = unwrap_ok_response(client.call(IpcRequest::Ping)?)?;
            let telemetry_resp = unwrap_ok_response(client.call(IpcRequest::GetTelemetry)?)?;
            let state_resp = unwrap_ok_response(client.call(IpcRequest::GetState)?)?;

            if as_json {
                let doc = json!({
                    "ping": pong,
                    "telemetry": telemetry_resp,
                    "state": state_resp,
                });
                serde_json::to_string_pretty(&doc)
                    .map_err(|e| format!("failed to format JSON status: {e}"))
            } else {
                Ok(format_human_status(&pong, &telemetry_resp, &state_resp))
            }
        }
        CliCommand::Apply {
            wallpaper_id,
            target,
            layout_mode,
        } => {
            let resp = unwrap_ok_response(client.call(IpcRequest::ApplyWallpaper {
                target,
                wallpaper_id: wallpaper_id.clone(),
                layout_mode,
            })?)?;
            match resp {
                IpcResponse::Applied {
                    applied_monitors,
                    warnings,
                } => {
                    let mut out = format!(
                        "Applied `{wallpaper_id}` to {} monitor(s): {}",
                        applied_monitors.len(),
                        applied_monitors.join(", ")
                    );
                    for w in warnings {
                        out.push_str(&format!("\nWarning: {w}"));
                    }
                    Ok(out)
                }
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::Clear { target } => {
            unwrap_ok_response(client.call(IpcRequest::ClearMonitor { target })?)?;
            Ok("Cleared monitor wallpaper(s).".to_string())
        }
        CliCommand::Playback(command) => {
            let resp = unwrap_ok_response(client.call(IpcRequest::SetGlobalPlayback { command })?)?;
            match resp {
                IpcResponse::PlaybackState {
                    is_paused,
                    is_muted,
                } => Ok(format!(
                    "Playback: {} | Audio: {}",
                    if is_paused { "Paused" } else { "Playing" },
                    if is_muted { "Muted" } else { "Unmuted" }
                )),
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::Next { monitor_key } => {
            let resp = unwrap_ok_response(client.call(IpcRequest::PlaylistControl {
                monitor_key,
                action: PlaylistAction::Next,
            })?)?;
            match resp {
                IpcResponse::PlaylistState(st) => Ok(format!(
                    "Playlist `{}` on `{}` advanced to index {}.",
                    st.playlist_id.as_deref().unwrap_or("none"),
                    st.monitor_key,
                    st.current_index
                )),
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::Prev { monitor_key } => {
            let resp = unwrap_ok_response(client.call(IpcRequest::PlaylistControl {
                monitor_key,
                action: PlaylistAction::Prev,
            })?)?;
            match resp {
                IpcResponse::PlaylistState(st) => Ok(format!(
                    "Playlist `{}` on `{}` switched to index {}.",
                    st.playlist_id.as_deref().unwrap_or("none"),
                    st.monitor_key,
                    st.current_index
                )),
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::Profile { name_or_id } => {
            let resp = unwrap_ok_response(client.call(IpcRequest::ApplyDisplayProfile {
                profile_id: name_or_id.clone(),
            })?)?;
            match resp {
                IpcResponse::Applied {
                    applied_monitors,
                    warnings,
                } => {
                    let mut out = format!(
                        "Applied display profile `{name_or_id}` across {} monitor(s).",
                        applied_monitors.len()
                    );
                    for w in warnings {
                        out.push_str(&format!("\nWarning: {w}"));
                    }
                    Ok(out)
                }
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::Taskbar(action) => execute_taskbar_command(&mut client, action),
        CliCommand::Widgets(action) => execute_widgets_command(&mut client, action),
        CliCommand::Reload => {
            let resp = unwrap_ok_response(client.call(IpcRequest::ReloadDesktopAttachment)?)?;
            match resp {
                IpcResponse::Reloaded {
                    strategy_used,
                    monitors_attached,
                } => Ok(format!(
                    "Reloaded desktop attachment ({strategy_used}, {monitors_attached} monitor(s) attached)."
                )),
                other => Ok(format!("{other:?}")),
            }
        }
        CliCommand::OpenUi => {
            unwrap_ok_response(client.call(IpcRequest::OpenUi)?)?;
            Ok("Requested Sora Aura UI launch/focus.".to_string())
        }
        CliCommand::Quit => {
            unwrap_ok_response(client.call(IpcRequest::ShutdownDaemon)?)?;
            Ok("Requested daemon shutdown.".to_string())
        }
    }
}

fn unwrap_ok_response(resp: IpcResponse) -> Result<IpcResponse, String> {
    if let IpcResponse::Error { code, message } = resp {
        Err(format!("Daemon error [{code}]: {message}"))
    } else {
        Ok(resp)
    }
}

fn execute_taskbar_command(
    client: &mut Win32PipeClient,
    action: TaskbarCliAction,
) -> Result<String, String> {
    match action {
        TaskbarCliAction::Status { json: as_json } => {
            let tel_resp = unwrap_ok_response(client.call(IpcRequest::GetTelemetry)?)?;
            let state_resp = unwrap_ok_response(client.call(IpcRequest::GetState)?)?;
            let (taskbar_cfg, widget_cfg) = match &state_resp {
                IpcResponse::State { settings, .. } => {
                    (settings.taskbar.clone(), settings.taskbar_widget.clone())
                }
                _ => return Err("unexpected response to GetState".into()),
            };
            let (status, metrics) = match &tel_resp {
                IpcResponse::Telemetry(t) => (t.taskbar_status.clone(), t.system_metrics),
                _ => return Err("unexpected response to GetTelemetry".into()),
            };

            if as_json {
                let doc = json!({
                    "taskbar": taskbar_cfg,
                    "widget": widget_cfg,
                    "runtime_status": status,
                    "system_metrics": metrics,
                });
                serde_json::to_string_pretty(&doc)
                    .map_err(|e| format!("failed to format JSON taskbar status: {e}"))
            } else {
                let ram_used_gb = metrics.ram_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let ram_tot_gb = metrics.ram_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let down_kb = metrics.net_down_bps as f64 / 1024.0;
                let up_kb = metrics.net_up_bps as f64 / 1024.0;
                let widget_state = if status.widget_visible {
                    "visible".to_string()
                } else if let Some(reason) = &status.widget_hidden_reason {
                    format!("hidden ({reason})")
                } else {
                    "hidden".to_string()
                };
                let bat_str = match metrics.battery_percent {
                    Some(pct) => format!(
                        "{pct}% ({})",
                        if metrics.on_ac_power { "AC" } else { "Battery" }
                    ),
                    None => "Desktop / AC".to_string(),
                };
                Ok(format!(
                    "Taskbar:  {} | Active Style: {} | Styled: {} | Arch: {} | TAP: {}\nWidget:   {} (enabled={}, style={}, anchor={}, compact={})\nMetrics:  CPU {:.1}% | RAM {}% ({:.1}/{:.1} GB) | Net ↓{:.1} KB/s ↑{:.1} KB/s | Power: {}",
                    if taskbar_cfg.enabled { "enabled" } else { "disabled" },
                    status.active_style,
                    status.styled_taskbar_count,
                    status.architecture.display_label(),
                    if status.tap_active { "active" } else { "inactive" },
                    widget_state,
                    widget_cfg.enabled,
                    widget_cfg.style,
                    widget_cfg.anchor,
                    widget_cfg.compact,
                    metrics.cpu_percent,
                    metrics.ram_percent,
                    ram_used_gb,
                    ram_tot_gb,
                    down_kb,
                    up_kb,
                    bat_str,
                ))
            }
        }
        TaskbarCliAction::Enable => {
            let mut tb = fetch_current_taskbar_settings(client)?.0;
            tb.activate(true);
            tb = tb.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateTaskbar {
                taskbar: Some(tb.clone()),
                widget: None,
            })?)?;
            Ok(format!(
                "Taskbar styling enabled (desktop style: {}).",
                tb.desktop.style
            ))
        }
        TaskbarCliAction::Disable => {
            let mut tb = fetch_current_taskbar_settings(client)?.0;
            tb.enabled = false;
            unwrap_ok_response(client.call(IpcRequest::UpdateTaskbar {
                taskbar: Some(tb),
                widget: None,
            })?)?;
            Ok("Taskbar styling disabled (restored stock Windows taskbar).".to_string())
        }
        TaskbarCliAction::Style { style, color_rgba } => {
            let mut tb = fetch_current_taskbar_settings(client)?.0;
            if style == TaskbarStyle::Normal {
                tb.enabled = false;
            } else {
                let was_enabled = tb.enabled;
                tb.desktop.style = style;
                if let Some(rgba) = color_rgba {
                    tb.desktop.color_rgba = rgba;
                } else {
                    match style {
                        TaskbarStyle::Clear => tb.desktop.color_rgba[3] = 0,
                        TaskbarStyle::Acrylic if tb.desktop.color_rgba[3] < 24 => {
                            tb.desktop.color_rgba[3] = 160;
                        }
                        TaskbarStyle::Blur if tb.desktop.color_rgba[3] == 0 => {
                            tb.desktop.color_rgba[3] = 128;
                        }
                        TaskbarStyle::Opaque if tb.desktop.color_rgba[3] < 180 => {
                            tb.desktop.color_rgba[3] = 235;
                        }
                        _ => {}
                    }
                }
                tb.activate(!was_enabled);
            }
            tb = tb.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateTaskbar {
                taskbar: Some(tb.clone()),
                widget: None,
            })?)?;
            Ok(format!(
                "Taskbar style set to `{}` (enabled={}, rgba={:?}).",
                if tb.enabled { tb.desktop.style } else { TaskbarStyle::Normal },
                tb.enabled,
                tb.desktop.color_rgba
            ))
        }
        TaskbarCliAction::Widget {
            enabled,
            anchor,
            compact,
        } => {
            let mut w = fetch_current_taskbar_settings(client)?.1;
            w.enabled = enabled;
            if let Some(a) = anchor {
                w.anchor = a;
            }
            if let Some(c) = compact {
                w.compact = c;
            }
            w = w.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateTaskbar {
                taskbar: None,
                widget: Some(w.clone()),
            })?)?;
            Ok(format!(
                "Taskbar widget {} (anchor={}, compact={}).",
                if w.enabled { "enabled" } else { "disabled" },
                w.anchor,
                w.compact
            ))
        }
    }
}

fn fetch_current_taskbar_settings(
    client: &mut Win32PipeClient,
) -> Result<(rwe_core::TaskbarSettings, rwe_core::TaskbarWidgetSettings), String> {
    match unwrap_ok_response(client.call(IpcRequest::GetState)?)? {
        IpcResponse::State { settings, .. } => Ok((settings.taskbar, settings.taskbar_widget)),
        other => Err(format!("unexpected GetState response: {other:?}")),
    }
}

fn fetch_current_widgets_settings(
    client: &mut Win32PipeClient,
) -> Result<DesktopWidgetsSettings, String> {
    match unwrap_ok_response(client.call(IpcRequest::GetState)?)? {
        IpcResponse::State { settings, .. } => Ok(settings.desktop_widgets.clamped()),
        other => Err(format!("unexpected GetState response: {other:?}")),
    }
}

fn widget_active_template(kind: DesktopWidgetKind, cfg: &DesktopWidgetsSettings) -> &'static str {
    match kind {
        DesktopWidgetKind::Music => cfg.music.template.as_str(),
        DesktopWidgetKind::ClockCalendar => cfg.clock.template.as_str(),
        DesktopWidgetKind::Weather => cfg.weather.template.as_str(),
        DesktopWidgetKind::SystemMonitor => cfg.system_monitor.template.as_str(),
        DesktopWidgetKind::AudioVisualizer => cfg.audio_visualizer.mode.as_str(),
        DesktopWidgetKind::NetworkBattery => cfg.network_battery.template.as_str(),
        DesktopWidgetKind::CountdownTimer => cfg.timer.template.as_str(),
    }
}

fn format_widgets_status_human(
    cfg: &DesktopWidgetsSettings,
    runtime: &DesktopWidgetsRuntimeStatus,
) -> String {
    let mut lines = vec![format!(
        "Widgets:  {} / 7 enabled | {} visible | Layout: {}",
        runtime.enabled_count,
        runtime.visible_count,
        if cfg.layout_locked {
            "LOCKED"
        } else {
            "unlocked"
        }
    )];
    for inst in &cfg.instances {
        let mon = inst.monitor_key.as_deref().unwrap_or("primary");
        let tpl = widget_active_template(inst.kind, cfg);
        lines.push(format!(
            "  - {:<18} {:<8} | template={:<17} | style={:<16} | accent={:<16} | effect={:<19} | monitor={} | pos=({},{}) | scale={:.0}%",
            inst.kind.as_str(),
            if inst.enabled { "enabled" } else { "disabled" },
            tpl,
            inst.style.as_str(),
            inst.accent_theme.as_str(),
            inst.surface_effect.as_str(),
            mon,
            inst.x_px,
            inst.y_px,
            inst.scale * 100.0,
        ));
    }
    let music = runtime
        .music_title
        .as_deref()
        .map(|t| {
            format!(
                "{} ({})",
                t,
                if runtime.music_playing { "playing" } else { "paused" }
            )
        })
        .unwrap_or_else(|| "idle".to_string());
    let weather = match (cfg.weather.city_name.trim(), runtime.weather_temp_c) {
        (city, Some(c)) if !city.is_empty() => format!("{city} {c:.1}°C"),
        (city, None) if !city.is_empty() => format!("{city} (pending)"),
        _ => "not set".to_string(),
    };
    let audio = if runtime.audio_active {
        "live 16-band"
    } else {
        "silent (0 FPS)"
    };
    let timer = format!(
        "{:02}:{:02} ({})",
        runtime.timer_remaining_secs / 60,
        runtime.timer_remaining_secs % 60,
        if runtime.timer_finished {
            "finished"
        } else if runtime.timer_running {
            "running"
        } else {
            "idle"
        }
    );
    lines.push(format!(
        "Telemetry: Music: {music} | Weather: {weather} | Audio: {audio} | Timer: {timer}"
    ));
    lines.join("\n")
}

fn execute_widgets_command(
    client: &mut Win32PipeClient,
    action: WidgetsCliAction,
) -> Result<String, String> {
    match action {
        WidgetsCliAction::Status { json: as_json } => {
            let tel_resp = unwrap_ok_response(client.call(IpcRequest::GetTelemetry)?)?;
            let state_resp = unwrap_ok_response(client.call(IpcRequest::GetState)?)?;
            let cfg = match &state_resp {
                IpcResponse::State { settings, .. } => settings.desktop_widgets.clone().clamped(),
                _ => return Err("unexpected response to GetState".into()),
            };
            let runtime = match &tel_resp {
                IpcResponse::Telemetry(t) => t.desktop_widgets_status.clone(),
                _ => return Err("unexpected response to GetTelemetry".into()),
            };

            if as_json {
                let doc = json!({
                    "config": cfg,
                    "runtime_status": runtime,
                });
                serde_json::to_string_pretty(&doc)
                    .map_err(|e| format!("failed to format JSON widgets status: {e}"))
            } else {
                Ok(format_widgets_status_human(&cfg, &runtime))
            }
        }
        WidgetsCliAction::Enable { kind } => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            cfg.instance_mut(kind).enabled = true;
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            Ok(format!("Enabled desktop widget `{}`.", kind.as_str()))
        }
        WidgetsCliAction::Disable { kind } => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            cfg.instance_mut(kind).enabled = false;
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            Ok(format!("Disabled desktop widget `{}`.", kind.as_str()))
        }
        WidgetsCliAction::Preset { name } => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            if name == "all_off" {
                for inst in &mut cfg.instances {
                    inst.enabled = false;
                }
            } else if !cfg.apply_preset(&name) {
                return Err(format!("unknown widgets preset `{name}`"));
            }
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            Ok(format!("Applied desktop widgets preset `{name}`."))
        }
        WidgetsCliAction::Theme {
            style,
            accent,
            effect,
        } => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            cfg.apply_theme_to_all(Some(style), accent, effect);
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            let mut parts = vec![format!("style={}", style.as_str())];
            if let Some(a) = accent {
                parts.push(format!("accent={}", a.as_str()));
            }
            if let Some(e) = effect {
                parts.push(format!("effect={}", e.as_str()));
            }
            Ok(format!(
                "Applied desktop widgets theme across all 7 widgets ({}).",
                parts.join(", ")
            ))
        }
        WidgetsCliAction::Lock => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            cfg.layout_locked = true;
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            Ok("Desktop widgets layout locked (dragging disabled; interactive buttons remain clickable).".to_string())
        }
        WidgetsCliAction::Unlock => {
            let mut cfg = fetch_current_widgets_settings(client)?;
            cfg.layout_locked = false;
            cfg = cfg.clamped();
            unwrap_ok_response(client.call(IpcRequest::UpdateDesktopWidgets { config: cfg })?)?;
            Ok("Desktop widgets layout unlocked (widgets can be dragged freely).".to_string())
        }
        WidgetsCliAction::ResetLayout => {
            unwrap_ok_response(client.call(IpcRequest::ResetDesktopWidgetLayout)?)?;
            Ok("Reset all desktop widget positions to default layout.".to_string())
        }
        WidgetsCliAction::Validate { .. }
        | WidgetsCliAction::Pack { .. }
        | WidgetsCliAction::Install { .. }
        | WidgetsCliAction::Uninstall { .. }
        | WidgetsCliAction::List { .. } => unreachable!("handled prior to daemon pipe connect"),
    }
}

fn default_pack_output_path(dir: &Path) -> PathBuf {
    let trimmed = dir.to_string_lossy();
    let clean_str = trimmed.trim_end_matches(['/', '\\']);
    let clean_path = if clean_str.is_empty() {
        dir
    } else {
        Path::new(clean_str)
    };
    let name = clean_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("widget");
    let file_name = format!("{name}.soraw");
    match clean_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

fn format_permissions_list(perms: &[rwe_core::WidgetPermission]) -> String {
    if perms.is_empty() {
        "none".to_string()
    } else {
        perms
            .iter()
            .map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn format_widget_validate_human(pkg: &WidgetPackage) -> String {
    let mut lines = vec![
        format!(
            "Package:     {} (v{})",
            pkg.manifest.id, pkg.manifest.version
        ),
        format!("Name (VI):   {}", pkg.manifest.name_vi),
        format!("Name (EN):   {}", pkg.manifest.name_en),
        format!("Category:    {}", pkg.manifest.category.as_str()),
        format!(
            "Author:      {} | License: {}",
            pkg.manifest.author, pkg.manifest.license
        ),
        format!(
            "Permissions: {}",
            format_permissions_list(&pkg.manifest.permissions)
        ),
        format!("BLAKE3:      {}", pkg.blake3_hex),
        format!(
            "Signature:   {}",
            if pkg.signed {
                "signed (signature.minisig present)"
            } else {
                "UNSIGNED (Warning: no signature.minisig — install only from trusted sources)"
            }
        ),
    ];
    for w in &pkg.warnings {
        lines.push(format!("Warning:     {w}"));
    }
    lines.join("\n")
}

fn execute_widget_validate(path: &Path, as_json: bool) -> Result<String, String> {
    let pkg = validate_package_path(path)
        .map_err(|e| format!("Invalid widget package `{}`: {e}", path.display()))?;
    if as_json {
        let doc = json!({
            "valid": true,
            "license": pkg.manifest.license,
            "package": pkg.summary(),
        });
        serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("failed to format JSON validation result: {e}"))
    } else {
        Ok(format_widget_validate_human(&pkg))
    }
}

fn execute_widget_pack(dir: &Path, out: Option<&Path>, as_json: bool) -> Result<String, String> {
    let out_path = out
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_pack_output_path(dir));
    let summary = pack_package_dir(dir, &out_path)
        .map_err(|e| format!("Failed to pack widget directory `{}`: {e}", dir.display()))?;
    if as_json {
        let doc = json!({
            "packed": true,
            "output": out_path,
            "package": summary,
        });
        serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("failed to format JSON pack result: {e}"))
    } else {
        let mut lines = vec![
            format!(
                "Packed widget `{}` v{} -> {}",
                summary.id,
                summary.version,
                out_path.display()
            ),
            format!("Name:        {} / {}", summary.name_vi, summary.name_en),
            format!("Category:    {}", summary.category.as_str()),
            format!(
                "Permissions: {}",
                format_permissions_list(&summary.permissions)
            ),
            format!("BLAKE3:      {}", summary.blake3_hex),
        ];
        if !summary.signed {
            lines.push(
                "Warning:     Package is unsigned (no signature.minisig).".to_string(),
            );
        }
        Ok(lines.join("\n"))
    }
}

fn execute_widget_install_with_dir(
    pipe_name: &str,
    widgets_dir: &Path,
    path: &Path,
    force: bool,
    as_json: bool,
) -> Result<String, String> {
    // Always validate strictly before contacting daemon or modifying disk.
    let _validated = validate_package_path(path)
        .map_err(|e| format!("Invalid widget package `{}`: {e}", path.display()))?;

    let abs_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (res, offline_fallback): (WidgetPackageInstallResult, bool) =
        match Win32PipeClient::connect(pipe_name, DEFAULT_CONNECT_TIMEOUT_MS) {
            Ok(mut client) => {
                let resp = unwrap_ok_response(
                    client.call(IpcRequest::InstallWidgetPackage {
                        path: abs_path,
                        force,
                    })?,
                )?;
                match resp {
                    IpcResponse::WidgetPackageInstalled(installed) => (installed, false),
                    other => {
                        return Err(format!(
                            "unexpected response to InstallWidgetPackage: {other:?}"
                        ));
                    }
                }
            }
            Err(_) => {
                let installed = install_package(path, widgets_dir, force).map_err(|e| {
                    format!("Offline widget install failed for `{}`: {e}", path.display())
                })?;
                (installed, true)
            }
        };

    if as_json {
        let doc = json!({
            "installed": true,
            "offline_fallback": offline_fallback,
            "result": res,
        });
        serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("failed to format JSON install result: {e}"))
    } else {
        let mode_note = if offline_fallback {
            " (offline; daemon not running)"
        } else {
            ""
        };
        let action_word = if res.replaced_existing {
            "Updated"
        } else {
            "Installed"
        };
        let mut lines = vec![
            format!(
                "{action_word} widget package `{}` v{}{mode_note}",
                res.package.id, res.package.version
            ),
            format!(
                "Name:        {} / {}",
                res.package.name_vi, res.package.name_en
            ),
            format!("Directory:   {}", res.installed_dir.display()),
            format!(
                "Permissions: {}",
                format_permissions_list(&res.package.permissions)
            ),
            format!("BLAKE3:      {}", res.package.blake3_hex),
        ];
        if !res.package.signed {
            lines.push(
                "Warning:     Unsigned package (no signature.minisig) — verify trust before enabling."
                    .to_string(),
            );
        }
        for w in &res.warnings {
            if !lines.iter().any(|l| l.contains(w)) {
                lines.push(format!("Warning:     {w}"));
            }
        }
        Ok(lines.join("\n"))
    }
}

fn execute_widget_uninstall_with_dir(
    pipe_name: &str,
    widgets_dir: &Path,
    package_id: &str,
    as_json: bool,
) -> Result<String, String> {
    let offline_fallback = match Win32PipeClient::connect(pipe_name, DEFAULT_CONNECT_TIMEOUT_MS) {
        Ok(mut client) => {
            unwrap_ok_response(client.call(IpcRequest::UninstallWidgetPackage {
                package_id: package_id.to_string(),
            })?)?;
            false
        }
        Err(_) => {
            uninstall_package(widgets_dir, package_id)
                .map_err(|e| format!("Offline widget uninstall failed for `{package_id}`: {e}"))?;
            true
        }
    };

    if as_json {
        let doc = json!({
            "uninstalled": true,
            "package_id": package_id,
            "offline_fallback": offline_fallback,
        });
        serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("failed to format JSON uninstall result: {e}"))
    } else if offline_fallback {
        Ok(format!(
            "Uninstalled widget package `{package_id}` (offline; daemon not running)."
        ))
    } else {
        Ok(format!("Uninstalled widget package `{package_id}`."))
    }
}

fn execute_widget_list_with_dir(
    pipe_name: &str,
    widgets_dir: &Path,
    as_json: bool,
) -> Result<String, String> {
    let (packages, offline_fallback): (Vec<WidgetPackageSummary>, bool) =
        match Win32PipeClient::connect(pipe_name, DEFAULT_CONNECT_TIMEOUT_MS) {
            Ok(mut client) => {
                let resp = unwrap_ok_response(client.call(IpcRequest::ListWidgetPackages)?)?;
                match resp {
                    IpcResponse::WidgetPackages(list) => (list, false),
                    other => {
                        return Err(format!(
                            "unexpected response to ListWidgetPackages: {other:?}"
                        ));
                    }
                }
            }
            Err(_) => {
                let scanned = scan_installed_packages(widgets_dir)
                    .into_iter()
                    .map(|p| p.summary())
                    .collect();
                (scanned, true)
            }
        };

    if as_json {
        let doc = json!({
            "offline_fallback": offline_fallback,
            "count": packages.len(),
            "packages": packages,
        });
        serde_json::to_string_pretty(&doc)
            .map_err(|e| format!("failed to format JSON widget package list: {e}"))
    } else {
        let mode_note = if offline_fallback {
            " (offline; daemon not running)"
        } else {
            ""
        };
        if packages.is_empty() {
            return Ok(format!("No widget packages installed{mode_note}."));
        }
        let mut lines = vec![format!(
            "Widget Packages ({}){mode_note}:",
            packages.len()
        )];
        for pkg in &packages {
            let origin = if pkg.is_builtin { "built-in" } else { "custom" };
            let sig = if pkg.signed { "signed" } else { "unsigned" };
            let short_hash = &pkg.blake3_hex[..pkg.blake3_hex.len().min(12)];
            lines.push(format!(
                "  - {:<24} v{:<8} [{:<8} | {:<8}] {:<16} {} / {} | perms={} | blake3={short_hash}..",
                pkg.id,
                pkg.version,
                origin,
                sig,
                pkg.category.as_str(),
                pkg.name_en,
                pkg.name_vi,
                format_permissions_list(&pkg.permissions),
            ));
        }
        Ok(lines.join("\n"))
    }
}

fn format_human_status(
    pong: &IpcResponse,
    telemetry_resp: &IpcResponse,
    state_resp: &IpcResponse,
) -> String {
    let mut lines = Vec::new();
    if let IpcResponse::Pong {
        daemon_pid,
        version,
        protocol_version,
    } = pong
    {
        lines.push(format!(
            "Daemon:   running (PID {daemon_pid}, v{version}, IPC v{protocol_version})"
        ));
    }

    if let IpcResponse::Telemetry(DaemonTelemetry {
        uptime_secs,
        private_ram_bytes,
        vram_bytes,
        cpu_percent,
        global_paused,
        global_muted,
        attach_strategy,
        monitors,
        ..
    }) = telemetry_resp
    {
        let ram_mb = *private_ram_bytes as f64 / (1024.0 * 1024.0);
        let vram_mb = *vram_bytes as f64 / (1024.0 * 1024.0);
        lines.push(format!(
            "Runtime:  RAM {ram_mb:.1} MB | VRAM {vram_mb:.1} MB | CPU {cpu_percent:.1}% | Uptime {uptime_secs}s"
        ));
        lines.push(format!(
            "State:    {} | {} | Attach: {attach_strategy}",
            if *global_paused { "Paused" } else { "Active" },
            if *global_muted { "Muted" } else { "Unmuted" }
        ));
        if !monitors.is_empty() {
            lines.push(format!("Monitors ({}):", monitors.len()));
            for m in monitors {
                let wp = m.wallpaper_title.as_deref().unwrap_or("<none>");
                lines.push(format!(
                    "  - {} [{}]: {} | {:?} ({:?}) | {:.1} FPS | {}",
                    m.friendly_name,
                    m.monitor_key,
                    wp,
                    m.state,
                    m.pause_reason,
                    m.fps,
                    m.backend_label
                ));
            }
        }
    }

    if let IpcResponse::State {
        monitors,
        layout_mode,
        assignments,
        ..
    } = state_resp
    {
        let mon_summary: Vec<String> = monitors
            .iter()
            .map(|m: &MonitorInfo| {
                let assigned = assignments
                    .get(&m.monitor_key)
                    .and_then(|a: &MonitorAssignment| a.wallpaper_id.as_deref())
                    .unwrap_or("none");
                format!(
                    "{} ({}x{}@{}Hz, wp={})",
                    m.friendly_name, m.width, m.height, m.refresh_hz, assigned
                )
            })
            .collect();
        lines.push(format!(
            "Layout:   {} | {}",
            layout_mode.as_str(),
            mon_summary.join("; ")
        ));
    }

    lines.join("\n")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match parse_args(&args) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Error: {err}");
            return ExitCode::from(2);
        }
    };

    match execute(parsed) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_and_json_flag() {
        let p = parse_args(["status"]).unwrap();
        assert_eq!(p.pipe_name, PIPE_NAME);
        assert_eq!(p.command, CliCommand::Status { json: false });

        let p_json = parse_args(["status", "--json"]).unwrap();
        assert_eq!(p_json.command, CliCommand::Status { json: true });

        let p_custom_pipe = parse_args(["--pipe", r"\\.\pipe\test-pipe", "status", "--json"]).unwrap();
        assert_eq!(p_custom_pipe.pipe_name, r"\\.\pipe\test-pipe");
        assert_eq!(p_custom_pipe.command, CliCommand::Status { json: true });
    }

    #[test]
    fn parses_apply_with_defaults_and_options() {
        let p = parse_args(["apply", "bundled-obsidian-waves"]).unwrap();
        assert_eq!(
            p.command,
            CliCommand::Apply {
                wallpaper_id: "bundled-obsidian-waves".into(),
                target: MonitorTarget::Primary,
                layout_mode: None,
            }
        );

        let p2 = parse_args([
            "apply",
            "wp-42",
            "--monitor",
            "all",
            "--layout",
            "span",
        ])
        .unwrap();
        assert_eq!(
            p2.command,
            CliCommand::Apply {
                wallpaper_id: "wp-42".into(),
                target: MonitorTarget::All,
                layout_mode: Some(LayoutMode::Span),
            }
        );

        let p3 = parse_args([
            "apply",
            "wp-42",
            "--monitor=DISPLAY#1",
            "--layout=per-display",
        ])
        .unwrap();
        assert_eq!(
            p3.command,
            CliCommand::Apply {
                wallpaper_id: "wp-42".into(),
                target: MonitorTarget::Monitor("DISPLAY#1".into()),
                layout_mode: Some(LayoutMode::PerDisplay),
            }
        );
    }

    #[test]
    fn parses_clear_playback_playlist_profile_and_control_commands() {
        assert_eq!(
            parse_args(["clear"]).unwrap().command,
            CliCommand::Clear {
                target: MonitorTarget::All
            }
        );
        assert_eq!(
            parse_args(["clear", "--monitor", "primary"]).unwrap().command,
            CliCommand::Clear {
                target: MonitorTarget::Primary
            }
        );
        assert_eq!(
            parse_args(["pause"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::Pause)
        );
        assert_eq!(
            parse_args(["-control", "resume"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::Resume)
        );
        assert_eq!(
            parse_args(["toggle-pause"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::TogglePause)
        );
        assert_eq!(
            parse_args(["mute"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::Mute)
        );
        assert_eq!(
            parse_args(["unmute"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::Unmute)
        );
        assert_eq!(
            parse_args(["toggle-mute"]).unwrap().command,
            CliCommand::Playback(PlaybackCommand::ToggleMute)
        );
        assert_eq!(
            parse_args(["next"]).unwrap().command,
            CliCommand::Next {
                monitor_key: "primary".into()
            }
        );
        assert_eq!(
            parse_args(["prev", "--monitor", "mon-2"]).unwrap().command,
            CliCommand::Prev {
                monitor_key: "mon-2".into()
            }
        );
        assert_eq!(
            parse_args(["profile", "Gaming Setup"]).unwrap().command,
            CliCommand::Profile {
                name_or_id: "Gaming Setup".into()
            }
        );
        assert_eq!(parse_args(["reload"]).unwrap().command, CliCommand::Reload);
        assert_eq!(parse_args(["open-ui"]).unwrap().command, CliCommand::OpenUi);
        assert_eq!(parse_args(["quit"]).unwrap().command, CliCommand::Quit);
    }

    #[test]
    fn rejects_invalid_or_incomplete_arguments() {
        assert!(parse_args(["apply"]).is_err());
        assert!(parse_args(["apply", "wp-1", "--layout", "bogus"]).is_err());
        assert!(parse_args(["profile"]).is_err());
        assert!(parse_args(["pause", "extra"]).is_err());
        assert!(parse_args(["unknown-cmd"]).is_err());
        assert!(parse_args(["--pipe"]).is_err());
    }

    #[test]
    fn missing_pipe_reports_clear_daemon_not_running_error() {
        let missing_pipe = r"\\.\pipe\rwe-nonexistent-cli-test-pipe-000000";
        let err = Win32PipeClient::connect(missing_pipe, 100).err().unwrap();
        assert!(
            err.contains("not running") && err.contains("Launch SoraAuraDaemon.exe first."),
            "expected clear SoraAuraDaemon not-running message, got: {err}"
        );
        assert!(usage_text().contains("SoraAuraCli"));
        assert!(usage_text().contains("SoraAura.exe"));
    }

    #[test]
    fn parses_taskbar_subcommands_and_flags() {
        assert_eq!(
            parse_args(["taskbar", "status"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Status { json: false })
        );
        assert_eq!(
            parse_args(["taskbar", "status", "--json"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Status { json: true })
        );
        assert_eq!(
            parse_args(["taskbar", "enable"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Enable)
        );
        assert_eq!(
            parse_args(["taskbar", "disable"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Disable)
        );
        assert_eq!(
            parse_args(["taskbar", "style", "clear"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Style {
                style: TaskbarStyle::Clear,
                color_rgba: None,
            })
        );
        assert_eq!(
            parse_args(["taskbar", "style", "acrylic", "--color", "#0A0E17B4"])
                .unwrap()
                .command,
            CliCommand::Taskbar(TaskbarCliAction::Style {
                style: TaskbarStyle::Acrylic,
                color_rgba: Some([0x0A, 0x0E, 0x17, 0xB4]),
            })
        );
        assert_eq!(
            parse_args(["taskbar", "style", "opaque", "--color=#112233"])
                .unwrap()
                .command,
            CliCommand::Taskbar(TaskbarCliAction::Style {
                style: TaskbarStyle::Opaque,
                color_rgba: Some([0x11, 0x22, 0x33, 0xFF]),
            })
        );
        assert_eq!(
            parse_args(["taskbar", "widget", "on", "--anchor", "left", "--compact"])
                .unwrap()
                .command,
            CliCommand::Taskbar(TaskbarCliAction::Widget {
                enabled: true,
                anchor: Some(TaskbarWidgetAnchor::Left),
                compact: Some(true),
            })
        );
        assert_eq!(
            parse_args(["taskbar", "widget", "off"]).unwrap().command,
            CliCommand::Taskbar(TaskbarCliAction::Widget {
                enabled: false,
                anchor: None,
                compact: None,
            })
        );

        // Rejects invalid taskbar invocations
        assert!(parse_args(["taskbar"]).is_err());
        assert!(parse_args(["taskbar", "style"]).is_err());
        assert!(parse_args(["taskbar", "style", "glass"]).is_err());
        assert!(parse_args(["taskbar", "style", "clear", "--color", "nothex"]).is_err());
        assert!(parse_args(["taskbar", "widget", "maybe"]).is_err());
        assert!(parse_args(["taskbar", "widget", "on", "--anchor", "top"]).is_err());
    }

    #[test]
    fn parses_widgets_subcommands_and_rejects_invalid_invocations() {
        assert_eq!(
            parse_args(["widgets", "status"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Status { json: false })
        );
        assert_eq!(
            parse_args(["widgets", "status", "--json"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Status { json: true })
        );
        assert_eq!(
            parse_args(["widgets", "enable", "music"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Enable {
                kind: DesktopWidgetKind::Music,
            })
        );
        assert_eq!(
            parse_args(["widgets", "enable", "clock_calendar"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Enable {
                kind: DesktopWidgetKind::ClockCalendar,
            })
        );
        assert_eq!(
            parse_args(["widgets", "disable", "audio_visualizer"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Disable {
                kind: DesktopWidgetKind::AudioVisualizer,
            })
        );
        assert_eq!(
            parse_args(["widgets", "disable", "countdown_timer"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Disable {
                kind: DesktopWidgetKind::CountdownTimer,
            })
        );
        // New v2 curated designer presets (underscore and hyphenated forms)
        assert_eq!(
            parse_args(["widgets", "preset", "aura_classic"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "aura_classic".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "liquid-glass"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "liquid_glass".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "cyber_studio"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "cyber_studio".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "zen-minimal"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "zen_minimal".into(),
            })
        );
        // Editorial v3 desk presets (underscore and hyphenated forms)
        assert_eq!(
            parse_args(["widgets", "preset", "anime_editorial"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "anime_editorial".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "anime-editorial"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "anime_editorial".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "crimson_wuxia"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "crimson_wuxia".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "crimson-wuxia"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "crimson_wuxia".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "neon_blade"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "neon_blade".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "neon-blade"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "neon_blade".into(),
            })
        );
        // Legacy presets remain supported
        assert_eq!(
            parse_args(["widgets", "preset", "default_trio"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "default_trio".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "creator-desk"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "creator_desk".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "minimal_hud"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "minimal_hud".into(),
            })
        );
        assert_eq!(
            parse_args(["widgets", "preset", "all_off"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Preset {
                name: "all_off".into(),
            })
        );
        // Theme command: style only, style + accent, style + accent + effect
        assert_eq!(
            parse_args(["widgets", "theme", "liquid_aurora"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Theme {
                style: DesktopWidgetStyle::LiquidAurora,
                accent: None,
                effect: None,
            })
        );
        assert_eq!(
            parse_args(["widgets", "theme", "cyber_hud", "cyber_violet"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Theme {
                style: DesktopWidgetStyle::CyberHud,
                accent: Some(WidgetAccentTheme::CyberViolet),
                effect: None,
            })
        );
        assert_eq!(
            parse_args([
                "widgets",
                "theme",
                "neon-outline",
                "crimson-rose",
                "border-shimmer"
            ])
            .unwrap()
            .command,
            CliCommand::Widgets(WidgetsCliAction::Theme {
                style: DesktopWidgetStyle::NeonOutline,
                accent: Some(WidgetAccentTheme::CrimsonRose),
                effect: Some(WidgetSurfaceEffect::BorderShimmer),
            })
        );
        assert_eq!(
            parse_args(["widgets", "lock"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Lock)
        );
        assert_eq!(
            parse_args(["widgets", "unlock"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::Unlock)
        );
        assert_eq!(
            parse_args(["widgets", "reset-layout"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::ResetLayout)
        );

        // Rejects invalid widgets invocations
        assert!(parse_args(["widgets", "lock", "extra"]).is_err());
        assert!(parse_args(["widgets", "unlock", "extra"]).is_err());
        assert!(parse_args(["widgets"]).is_err());
        assert!(parse_args(["widgets", "enable"]).is_err());
        assert!(parse_args(["widgets", "enable", "unknown_widget"]).is_err());
        assert!(parse_args(["widgets", "disable", "music", "extra"]).is_err());
        assert!(parse_args(["widgets", "preset"]).is_err());
        assert!(parse_args(["widgets", "preset", "neon_party"]).is_err());
        assert!(parse_args(["widgets", "theme"]).is_err());
        assert!(parse_args(["widgets", "theme", "unknown_style"]).is_err());
        assert!(parse_args(["widgets", "theme", "cyber_hud", "unknown_accent"]).is_err());
        assert!(parse_args(["widgets", "theme", "cyber_hud", "aura_ice", "unknown_fx"]).is_err());
        assert!(
            parse_args([
                "widgets",
                "theme",
                "cyber_hud",
                "aura_ice",
                "none",
                "extra"
            ])
            .is_err()
        );
        assert!(parse_args(["widgets", "reset-layout", "extra"]).is_err());
        assert!(parse_args(["widgets", "status", "--bogus"]).is_err());
    }

    #[test]
    fn widgets_status_formatter_includes_style_accent_effect_and_template() {
        let mut cfg = DesktopWidgetsSettings::default();
        assert!(cfg.apply_preset("cyber_studio"));
        let runtime = DesktopWidgetsRuntimeStatus {
            enabled_count: 4,
            visible_count: 4,
            ..Default::default()
        };
        let out = format_widgets_status_human(&cfg, &runtime);
        assert!(out.contains("Layout: unlocked"));
        assert!(out.contains("template=flip_retro"));
        assert!(out.contains("template=liquid_orbit"));
        assert!(out.contains("template=radial_gauges"));
        assert!(out.contains("template=dual_deck"));
        assert!(out.contains("style=cyber_hud"));
        assert!(out.contains("accent=cyber_violet"));
        assert!(out.contains("effect=audio_reactive_glow"));
        assert!(usage_text().contains("widgets theme <style> [accent] [effect]"));
        assert!(usage_text().contains("widgets lock | unlock"));
        assert!(usage_text().contains("aura_classic|liquid_glass|cyber_studio|zen_minimal"));
        assert!(usage_text().contains("anime_editorial|crimson_wuxia|neon_blade"));

        cfg.layout_locked = true;
        let locked_out = format_widgets_status_human(&cfg, &runtime);
        assert!(locked_out.contains("Layout: LOCKED"));

        // Verify all 3 Editorial v3 presets apply cleanly and report editorial template keys
        for (preset, expected_templates) in [
            (
                "anime_editorial",
                ["template=editorial_poster", "template=spectrum_deck", "template=horizon_skyline"],
            ),
            (
                "crimson_wuxia",
                ["template=editorial_poster", "template=spectrum_deck", "template=editorial_weather"],
            ),
            (
                "neon_blade",
                ["template=script_overlap", "template=editorial_line", "template=editorial_hud"],
            ),
        ] {
            let mut ed_cfg = DesktopWidgetsSettings::default();
            assert!(ed_cfg.apply_preset(preset), "preset {preset} must apply");
            let ed_out = format_widgets_status_human(&ed_cfg, &runtime);
            for tpl in expected_templates {
                assert!(
                    ed_out.contains(tpl),
                    "expected `{tpl}` in status output for `{preset}`, got:\n{ed_out}"
                );
            }
        }
    }

    #[test]
    fn parses_widget_package_subcommands_and_rejects_invalid_args() {
        assert_eq!(
            parse_args(["widget", "validate", "C:/tmp/clock.soraw"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Validate {
                path: PathBuf::from("C:/tmp/clock.soraw"),
                json: false,
            })
        );
        assert_eq!(
            parse_args(["widgets", "validate", "C:/tmp/clock.soraw", "--json"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Validate {
                path: PathBuf::from("C:/tmp/clock.soraw"),
                json: true,
            })
        );
        assert_eq!(
            parse_args(["widget", "pack", "C:/tmp/my-clock"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Pack {
                dir: PathBuf::from("C:/tmp/my-clock"),
                out: None,
                json: false,
            })
        );
        assert_eq!(
            parse_args([
                "widget",
                "pack",
                "C:/tmp/my-clock",
                "-o",
                "C:/out/custom.soraw",
                "--json"
            ])
            .unwrap()
            .command,
            CliCommand::Widgets(WidgetsCliAction::Pack {
                dir: PathBuf::from("C:/tmp/my-clock"),
                out: Some(PathBuf::from("C:/out/custom.soraw")),
                json: true,
            })
        );
        assert_eq!(
            parse_args(["widget", "pack", "C:/tmp/my-clock", "--out=C:/out/a.auraw"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Pack {
                dir: PathBuf::from("C:/tmp/my-clock"),
                out: Some(PathBuf::from("C:/out/a.auraw")),
                json: false,
            })
        );
        assert_eq!(
            parse_args(["widget", "install", "C:/tmp/clock.soraw", "--force", "--json"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Install {
                path: PathBuf::from("C:/tmp/clock.soraw"),
                force: true,
                json: true,
            })
        );
        assert_eq!(
            parse_args(["widget", "uninstall", "sora-clock-mini"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Uninstall {
                package_id: "sora-clock-mini".into(),
                json: false,
            })
        );
        assert_eq!(
            parse_args(["widget", "uninstall", "sora-clock-mini", "--json"])
                .unwrap()
                .command,
            CliCommand::Widgets(WidgetsCliAction::Uninstall {
                package_id: "sora-clock-mini".into(),
                json: true,
            })
        );
        assert_eq!(
            parse_args(["widget", "list"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::List { json: false })
        );
        assert_eq!(
            parse_args(["widgets", "list", "--json"]).unwrap().command,
            CliCommand::Widgets(WidgetsCliAction::List { json: true })
        );

        // Usage text mentions all new package subcommands
        let help = usage_text();
        assert!(help.contains("widget validate <path> [--json]"));
        assert!(help.contains("widget pack <dir>"));
        assert!(help.contains("widget install <path>"));
        assert!(help.contains("widget uninstall <package_id>"));
        assert!(help.contains("widget list [--json]"));

        // Reject invalid / incomplete package invocations
        assert!(parse_args(["widget", "validate"]).is_err());
        assert!(parse_args(["widget", "validate", "a.soraw", "extra"]).is_err());
        assert!(parse_args(["widget", "validate", "--bogus"]).is_err());
        assert!(parse_args(["widget", "pack"]).is_err());
        assert!(parse_args(["widget", "pack", "dir", "-o"]).is_err());
        assert!(parse_args(["widget", "pack", "dir", "--out="]).is_err());
        assert!(parse_args(["widget", "install"]).is_err());
        assert!(parse_args(["widget", "install", "a.soraw", "--unknown"]).is_err());
        assert!(parse_args(["widget", "uninstall"]).is_err());
        assert!(parse_args(["widget", "uninstall", "id", "extra"]).is_err());
        assert!(parse_args(["widget", "list", "--bogus"]).is_err());
    }

    #[test]
    fn widget_package_cli_offline_round_trip_and_invalid_rejection() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("sora-cli-pkg-test-{nonce}"));
        let src_dir = root.join("sora-cli-clock");
        let widgets_dir = root.join("installed_widgets");
        std::fs::create_dir_all(&src_dir).unwrap();

        let manifest = r#"[package]
id = "sora-cli-clock"
name_vi = "Đồng hồ CLI"
name_en = "CLI Clock"
description_vi = "Gói thử nghiệm CLI"
description_en = "CLI test widget package"
category = "clock"
author = "Sora Aura"
version = "1.0.0"
license = "MIT"
default_width = 260
default_height = 110
min_width = 180
min_height = 80
permissions = ["system-stats"]
"#;
        let style = r#"[style]
card_style = "frosted_glass"
palette = "sora_ice"
"#;
        let layout = r#"{"id":"root","kind":"group","children":[{"id":"time_lbl","kind":"text","text":"12:00"}]}"#;
        let bindings = r#"[{"target_layer":"time_lbl","property":"text","expr":"round(system.cpu_percent)"}]"#;

        std::fs::write(src_dir.join("manifest.toml"), manifest).unwrap();
        std::fs::write(src_dir.join("style.toml"), style).unwrap();
        std::fs::write(src_dir.join("layout.json"), layout).unwrap();
        std::fs::write(src_dir.join("properties.json"), "[]").unwrap();
        std::fs::write(src_dir.join("bindings.json"), bindings).unwrap();
        std::fs::write(src_dir.join("animations.json"), "[]").unwrap();

        let missing_pipe = r"\\.\pipe\rwe-nonexistent-cli-pkg-test-pipe-000000";

        // 1. Pack using default output (<dir>.soraw in parent dir)
        let pack_out = execute_widget_pack(&src_dir, None, false).unwrap();
        let expected_archive = root.join("sora-cli-clock.soraw");
        assert!(expected_archive.is_file());
        assert!(pack_out.contains("sora-cli-clock"));
        assert!(pack_out.contains("BLAKE3:"));
        assert!(pack_out.contains("unsigned"));

        // 2. Validate offline (human + JSON)
        let val_human = execute_widget_validate(&expected_archive, false).unwrap();
        assert!(val_human.contains("sora-cli-clock (v1.0.0)"));
        assert!(val_human.contains("Đồng hồ CLI"));
        assert!(val_human.contains("CLI Clock"));
        assert!(val_human.contains("system-stats"));
        assert!(val_human.contains("UNSIGNED"));

        let val_json = execute_widget_validate(&expected_archive, true).unwrap();
        let parsed_val: serde_json::Value = serde_json::from_str(&val_json).unwrap();
        assert_eq!(parsed_val["valid"], true);
        assert_eq!(parsed_val["package"]["id"], "sora-cli-clock");
        assert_eq!(parsed_val["package"]["signed"], false);

        // 3. Install offline fallback (daemon pipe absent)
        let inst_human = execute_widget_install_with_dir(
            missing_pipe,
            &widgets_dir,
            &expected_archive,
            false,
            false,
        )
        .unwrap();
        assert!(inst_human.contains("Installed widget package `sora-cli-clock`"));
        assert!(inst_human.contains("BLAKE3:"));
        assert!(inst_human.contains("Unsigned package"));

        // Duplicate install without --force must fail; with --force succeeds
        assert!(
            execute_widget_install_with_dir(
                missing_pipe,
                &widgets_dir,
                &expected_archive,
                false,
                false,
            )
            .is_err()
        );
        let inst_force_json = execute_widget_install_with_dir(
            missing_pipe,
            &widgets_dir,
            &expected_archive,
            true,
            true,
        )
        .unwrap();
        let parsed_inst: serde_json::Value = serde_json::from_str(&inst_force_json).unwrap();
        assert_eq!(parsed_inst["installed"], true);
        assert_eq!(parsed_inst["offline_fallback"], true);
        assert_eq!(parsed_inst["result"]["replaced_existing"], true);

        // 4. List offline fallback (human + JSON)
        let list_human = execute_widget_list_with_dir(missing_pipe, &widgets_dir, false).unwrap();
        assert!(list_human.contains("sora-cli-clock"));
        assert!(list_human.contains("CLI Clock"));
        let list_json = execute_widget_list_with_dir(missing_pipe, &widgets_dir, true).unwrap();
        let parsed_list: serde_json::Value = serde_json::from_str(&list_json).unwrap();
        assert_eq!(parsed_list["count"], 1);

        // 5. Uninstall offline fallback
        let uninst = execute_widget_uninstall_with_dir(
            missing_pipe,
            &widgets_dir,
            "sora-cli-clock",
            false,
        )
        .unwrap();
        assert!(uninst.contains("Uninstalled widget package `sora-cli-clock`"));
        let list_after = execute_widget_list_with_dir(missing_pipe, &widgets_dir, true).unwrap();
        let parsed_after: serde_json::Value = serde_json::from_str(&list_after).unwrap();
        assert_eq!(parsed_after["count"], 0);

        // 6. Invalid package returns Err (non-zero exit in main)
        let bad_dir = root.join("broken_pkg");
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(bad_dir.join("manifest.toml"), "id = \"BAD ID\"").unwrap();
        assert!(execute_widget_validate(&bad_dir, false).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }
}
