//! Wrapper-agnostic Win11 22H2–26H2 (`Build 26300`) XAML Visual Tree matcher & command parser.
//!
//! Pure Rust logic with zero COM/Win32 dependencies so it is 100% unit-testable.

use std::collections::{HashMap, HashSet};

use crate::xamlom::InstanceHandle;

/// Maximum ancestor walk depth when matching `BackgroundFill` / `BackgroundStroke` to
/// `Taskbar.TaskbarFrame` / `Taskbar.TaskbarBackground`.
///
/// Windows 11 26H2 (`Build 26300`) inserts `Border -> ScrollContentPresenter -> ScrollViewer`
/// wrappers above `Taskbar.TaskbarFrame`; walking up to 16 ancestors keeps matching immune to
/// wrapper layout shifts on both `Shell_TrayWnd` and `Shell_SecondaryTrayWnd`.
pub const MAX_ANCESTOR_HOPS: usize = 16;

/// Shared memory & named event IPC contract between `SoraAuraDaemon.exe` and `sora_taskbar_tap.dll`.
pub const TAP_TARGETS_SHM_NAME: &str = r"Local\SoraAura.TaskbarClear.v1";
pub const TAP_READY_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Ready.v1.";
pub const TAP_BUILD_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Build.v1.";
pub const TAP_WATCHING_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Watching.v1.";
pub const TAP_CLEARED_EVENT_PREFIX: &str = r"Local\SoraAura.TaskbarTap.Cleared.v1.";
pub const TAP_RETIRE_EVENT_NAME: &str = r"Local\SoraAura.TaskbarTap.Retire.v1";
pub const TAP_MAX_TARGETS: usize = 16;
pub const TAP_SHM_VERSION_MAGIC: u32 = 0x534F_5241; // "SORA"

/// Per-monitor taskbar target entry stored inside `Local\SoraAura.TaskbarClear.v1`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TapTargetEntry {
    pub hwnd: u64,
    /// Desired `BackgroundFill` opacity in `[0..=1000]` (0 = transparent, 1000 = native).
    pub fill_opacity_milli: u32,
    /// Desired `BackgroundStroke` opacity in `[0..=1000]` (0 = hidden, 1000 = native).
    pub stroke_opacity_milli: u32,
}

/// Kernel-managed shared memory block listing the exact taskbar HWNDs to clear.
/// Automatically destroyed by Windows if `SoraAuraDaemon.exe` exits or crashes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TapTargetList {
    pub count: u32,
    pub version_magic: u32,
    pub targets: [TapTargetEntry; TAP_MAX_TARGETS],
}

impl Default for TapTargetList {
    fn default() -> Self {
        Self {
            count: 0,
            version_magic: TAP_SHM_VERSION_MAGIC,
            targets: [TapTargetEntry::default(); TAP_MAX_TARGETS],
        }
    }
}

const _: () = {
    assert!(core::mem::size_of::<TapTargetEntry>() == 16);
    assert!(core::mem::size_of::<TapTargetList>() == 8 + 16 * TAP_MAX_TARGETS);
};

/// Resolves the desired opacity (`Some(0.0..=1.0)`) for a taskbar background surface,
/// or `None` when the surface should restore its native Win11 XAML opacity.
pub fn resolve_target_opacity(
    surface_hwnd: Option<u64>,
    kind: TargetElementKind,
    targets: &[TapTargetEntry],
    total_taskbar_windows: usize,
) -> Option<f32> {
    if targets.is_empty() {
        return None;
    }

    let pick = |entry: &TapTargetEntry| -> Option<f32> {
        let milli = match kind {
            TargetElementKind::BackgroundFill => entry.fill_opacity_milli,
            TargetElementKind::BackgroundStroke => entry.stroke_opacity_milli,
        };
        if milli >= 999 {
            None
        } else {
            Some((milli.min(1000) as f32) / 1000.0)
        }
    };

    if let Some(hwnd) = surface_hwnd {
        return targets.iter().find(|e| e.hwnd == hwnd).and_then(pick);
    }

    // Surface HWND not resolved yet: apply safely on single-monitor setups or when every
    // detected taskbar window is listed with uniform opacity.
    if total_taskbar_windows <= 1 {
        return targets.first().and_then(pick);
    }
    if targets.len() >= total_taskbar_windows {
        let first = pick(&targets[0]);
        if targets.iter().all(|e| pick(e) == first) {
            return first;
        }
    }
    None
}

/// Target XAML rectangle role inside `Taskbar.TaskbarBackground`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetElementKind {
    BackgroundFill,
    BackgroundStroke,
}

/// Desired opacity override applied by TAP to tracked taskbar rectangles.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TapOpacityState {
    pub fill_opacity: f32,
    pub stroke_opacity: f32,
}

/// Line-delimited ASCII command received from `SoraAuraDaemon.exe` (legacy test coverage).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TapCommand {
    Apply {
        fill_opacity: f32,
        stroke_opacity: f32,
    },
    Restore,
    Detach,
}

/// Parses a single ASCII line from the daemon TAP Named Pipe (legacy test coverage).
#[allow(dead_code)]
pub fn parse_tap_command(line: &str) -> Option<TapCommand> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut parts = trimmed.split_whitespace();
    let verb = parts.next()?;
    if verb.eq_ignore_ascii_case("RESTORE") {
        return Some(TapCommand::Restore);
    }
    if verb.eq_ignore_ascii_case("DETACH") {
        return Some(TapCommand::Detach);
    }
    if verb.eq_ignore_ascii_case("APPLY") {
        let fill_raw: f32 = parts.next()?.parse().ok()?;
        let stroke_raw: f32 = parts.next()?.parse().ok()?;
        if !fill_raw.is_finite() || !stroke_raw.is_finite() {
            return None;
        }
        return Some(TapCommand::Apply {
            fill_opacity: fill_raw.clamp(0.0, 1.0),
            stroke_opacity: stroke_raw.clamp(0.0, 1.0),
        });
    }
    None
}

#[derive(Debug, Clone)]
struct TreeNode {
    parent: InstanceHandle,
    elem_type: String,
    #[allow(dead_code)]
    name: String,
}

/// Pure, wrapper-agnostic XAML visual tree tracker discovering every `BackgroundFill` and
/// `BackgroundStroke` belonging to primary & secondary Windows 11 taskbars.
#[derive(Debug, Default)]
pub struct VisualTreeTracker {
    nodes: HashMap<InstanceHandle, TreeNode>,
    xaml_sources: HashSet<InstanceHandle>,
    tracked_fills: HashSet<InstanceHandle>,
    tracked_strokes: HashSet<InstanceHandle>,
    pending_candidates: HashMap<InstanceHandle, TargetElementKind>,
}

impl VisualTreeTracker {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a `VisualMutationType::Add` event and returns any newly matched taskbar background
    /// elements `(handle, kind)` (including out-of-order pending candidates that just linked up).
    pub fn on_add(
        &mut self,
        parent: InstanceHandle,
        handle: InstanceHandle,
        elem_type: String,
        name: String,
    ) -> Vec<(InstanceHandle, TargetElementKind)> {
        if handle == 0 {
            return Vec::new();
        }

        let target_kind = classify_target_name(&name);
        if elem_type.ends_with("Hosting.DesktopWindowXamlSource") {
            self.xaml_sources.insert(handle);
        }
        self.nodes.insert(
            handle,
            TreeNode {
                parent,
                elem_type,
                name,
            },
        );

        let mut newly_matched = Vec::new();

        if let Some(kind) = target_kind {
            if self.has_taskbar_ancestor(handle) {
                if self.insert_tracked(handle, kind) {
                    newly_matched.push((handle, kind));
                }
                self.pending_candidates.remove(&handle);
            } else {
                self.pending_candidates.insert(handle, kind);
            }
        }

        if !self.pending_candidates.is_empty() {
            let promoted: Vec<(InstanceHandle, TargetElementKind)> = self
                .pending_candidates
                .iter()
                .filter_map(|(&cand_handle, &kind)| {
                    self.has_taskbar_ancestor(cand_handle)
                        .then_some((cand_handle, kind))
                })
                .collect();
            for (cand_handle, kind) in promoted {
                self.pending_candidates.remove(&cand_handle);
                if self.insert_tracked(cand_handle, kind) {
                    newly_matched.push((cand_handle, kind));
                }
            }
        }

        newly_matched
    }

    /// Records a `VisualMutationType::Remove` event and purges all tracking state for `handle`.
    /// Returns `true` if `handle` was an actively tracked fill or stroke element.
    pub fn on_remove(&mut self, handle: InstanceHandle) -> bool {
        self.nodes.remove(&handle);
        self.xaml_sources.remove(&handle);
        self.pending_candidates.remove(&handle);
        let removed_fill = self.tracked_fills.remove(&handle);
        let removed_stroke = self.tracked_strokes.remove(&handle);
        removed_fill || removed_stroke
    }

    /// Walks up to 32 ancestors above `rect_handle` to locate the enclosing
    /// `DesktopWindowXamlSource`, the `TaskbarFrame`'s parent handle (for `get_Content`
    /// identity fallback), and a snapshot of all known `DesktopWindowXamlSource` handles.
    pub fn resolve_frame_and_source(
        &self,
        rect_handle: InstanceHandle,
    ) -> (
        Option<InstanceHandle>,
        Option<InstanceHandle>,
        Vec<InstanceHandle>,
    ) {
        let mut cursor = match self.nodes.get(&rect_handle) {
            Some(node) => node.parent,
            None => 0,
        };
        let mut above_frame = false;
        let mut frame_parent: Option<InstanceHandle> = None;
        let mut direct_source: Option<InstanceHandle> = None;

        for _ in 0..32 {
            if cursor == 0 {
                break;
            }
            let Some(node) = self.nodes.get(&cursor) else {
                break;
            };
            if !above_frame && (node.elem_type.ends_with("Taskbar.TaskbarFrame") || node.name == "TaskbarFrame") {
                above_frame = true;
                if node.parent != 0 {
                    frame_parent = Some(node.parent);
                }
            } else if above_frame && node.elem_type.ends_with("Hosting.DesktopWindowXamlSource") {
                direct_source = Some(cursor);
                break;
            }
            if node.parent == cursor {
                break;
            }
            cursor = node.parent;
        }

        (
            direct_source,
            frame_parent,
            self.xaml_sources.iter().copied().collect(),
        )
    }

    /// Returns snapshots of all currently live `(fills, strokes)` handles.
    #[allow(dead_code)]
    pub fn tracked_handles(&self) -> (Vec<InstanceHandle>, Vec<InstanceHandle>) {
        (
            self.tracked_fills.iter().copied().collect(),
            self.tracked_strokes.iter().copied().collect(),
        )
    }

    #[cfg(test)]
    pub fn tracked_count(&self) -> usize {
        self.tracked_fills.len() + self.tracked_strokes.len()
    }

    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.xaml_sources.clear();
        self.tracked_fills.clear();
        self.tracked_strokes.clear();
        self.pending_candidates.clear();
    }

    fn insert_tracked(&mut self, handle: InstanceHandle, kind: TargetElementKind) -> bool {
        match kind {
            TargetElementKind::BackgroundFill => self.tracked_fills.insert(handle),
            TargetElementKind::BackgroundStroke => self.tracked_strokes.insert(handle),
        }
    }

    fn has_taskbar_ancestor(&self, start_handle: InstanceHandle) -> bool {
        let mut cursor = match self.nodes.get(&start_handle) {
            Some(node) => node.parent,
            None => return false,
        };

        let mut saw_taskbar_frame = false;
        for _ in 0..MAX_ANCESTOR_HOPS {
            if cursor == 0 {
                break;
            }
            let Some(node) = self.nodes.get(&cursor) else {
                break;
            };
            if is_flyout_or_popup_ancestor(&node.elem_type, &node.name) {
                return false;
            }
            if is_taskbar_frame_ancestor(&node.elem_type, &node.name) {
                saw_taskbar_frame = true;
            }
            if node.parent == cursor {
                break;
            }
            cursor = node.parent;
        }

        saw_taskbar_frame
    }
}

fn classify_target_name(name: &str) -> Option<TargetElementKind> {
    match name {
        "BackgroundFill" => Some(TargetElementKind::BackgroundFill),
        "BackgroundStroke" => Some(TargetElementKind::BackgroundStroke),
        _ => None,
    }
}

fn is_taskbar_frame_ancestor(elem_type: &str, name: &str) -> bool {
    elem_type == "Taskbar.TaskbarFrame"
        || elem_type.ends_with(".TaskbarFrame")
        || name == "TaskbarFrame"
}

fn is_flyout_or_popup_ancestor(elem_type: &str, name: &str) -> bool {
    elem_type.contains("Flyout")
        || name.contains("Flyout")
        || elem_type.ends_with(".Popup")
        || elem_type == "Popup"
}

/// Extracts the 12-char hex content hash from a staged TAP DLL path
/// (`...\sora_taskbar_tap.<hash12>.dll` -> `Some("<hash12>")`).
pub fn extract_tap_dll_build_tag(path_str: &str) -> Option<String> {
    let filename = path_str.rsplit(['\\', '/']).next()?;
    let lower = filename.to_ascii_lowercase();
    let mid = lower
        .strip_prefix("sora_taskbar_tap.")?
        .strip_suffix(".dll")?;
    (mid.len() == 12 && mid.bytes().all(|b| b.is_ascii_hexdigit())).then(|| mid.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_win11_26h2_wrapped_primary_and_secondary_taskbars() {
        let mut tracker = VisualTreeTracker::new();

        // Primary Shell_TrayWnd (Win11 26H2 Build 26300: Border -> ScrollContentPresenter -> ScrollViewer wrappers!)
        assert!(tracker.on_add(0, 1, "Windows.UI.Xaml.Controls.Border".into(), "".into()).is_empty());
        assert!(tracker.on_add(1, 2, "Windows.UI.Xaml.Controls.ScrollContentPresenter".into(), "".into()).is_empty());
        assert!(tracker.on_add(2, 3, "Windows.UI.Xaml.Controls.ScrollViewer".into(), "".into()).is_empty());
        assert!(tracker.on_add(3, 4, "Taskbar.TaskbarFrame".into(), "TaskbarFrame".into()).is_empty());
        assert!(tracker.on_add(4, 5, "Windows.UI.Xaml.Controls.Grid".into(), "RootGrid".into()).is_empty());
        assert!(tracker.on_add(5, 6, "Taskbar.TaskbarBackground".into(), "".into()).is_empty());
        assert!(tracker.on_add(6, 7, "Windows.UI.Xaml.Controls.Grid".into(), "".into()).is_empty());

        let m_fill = tracker.on_add(7, 8, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into());
        assert_eq!(m_fill, vec![(8, TargetElementKind::BackgroundFill)]);

        let m_stroke = tracker.on_add(7, 9, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundStroke".into());
        assert_eq!(m_stroke, vec![(9, TargetElementKind::BackgroundStroke)]);

        // Secondary Shell_SecondaryTrayWnd with even deeper wrappers (still well under 12 hops)
        assert!(tracker.on_add(0, 100, "Windows.UI.Xaml.Controls.Border".into(), "".into()).is_empty());
        assert!(tracker.on_add(100, 101, "Windows.UI.Xaml.Controls.ScrollContentPresenter".into(), "".into()).is_empty());
        assert!(tracker.on_add(101, 102, "Windows.UI.Xaml.Controls.ScrollViewer".into(), "".into()).is_empty());
        assert!(tracker.on_add(102, 103, "Taskbar.TaskbarFrame".into(), "".into()).is_empty());
        assert!(tracker.on_add(103, 104, "Windows.UI.Xaml.Controls.Grid".into(), "RootGrid".into()).is_empty());
        assert!(tracker.on_add(104, 105, "Windows.UI.Xaml.Controls.Grid".into(), "BackgroundContainer".into()).is_empty());
        let sec_fill = tracker.on_add(105, 106, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into());
        assert_eq!(sec_fill, vec![(106, TargetElementKind::BackgroundFill)]);

        // Unrelated popup with a BackgroundFill rectangle MUST NOT match!
        assert!(tracker.on_add(0, 200, "Windows.UI.Xaml.Controls.Popup".into(), "".into()).is_empty());
        assert!(tracker.on_add(200, 201, "Windows.UI.Xaml.Controls.Grid".into(), "".into()).is_empty());
        assert!(tracker.on_add(201, 202, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into()).is_empty());

        let (fills, strokes) = tracker.tracked_handles();
        assert_eq!(fills.len(), 2);
        assert!(fills.contains(&8));
        assert!(fills.contains(&106));
        assert_eq!(strokes, vec![9]);

        // Removing a tracked handle cleans it out cleanly
        assert!(tracker.on_remove(8));
        assert!(!tracker.on_remove(202));
        let (fills_after, _) = tracker.tracked_handles();
        assert_eq!(fills_after, vec![106]);
    }

    #[test]
    fn promotes_out_of_order_background_candidates_once_ancestor_arrives() {
        let mut tracker = VisualTreeTracker::new();

        // Child arrives before intermediate Grid and Taskbar.TaskbarFrame!
        assert!(
            tracker
                .on_add(50, 51, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into())
                .is_empty()
        );
        assert!(
            tracker
                .on_add(50, 52, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundStroke".into())
                .is_empty()
        );
        assert_eq!(tracker.tracked_count(), 0);

        // Parent TaskbarFrame links into parent chain -> both pending candidates promote immediately!
        assert!(tracker.on_add(48, 49, "Taskbar.TaskbarFrame".into(), "".into()).is_empty());
        let promoted = tracker.on_add(49, 50, "Windows.UI.Xaml.Controls.Grid".into(), "".into());
        assert_eq!(promoted.len(), 2);
        assert!(promoted.contains(&(51, TargetElementKind::BackgroundFill)));
        assert!(promoted.contains(&(52, TargetElementKind::BackgroundStroke)));
    }

    #[test]
    fn parses_tap_commands_and_clamps_opacity() {
        assert_eq!(
            parse_tap_command("APPLY 0.0 0.0\n"),
            Some(TapCommand::Apply {
                fill_opacity: 0.0,
                stroke_opacity: 0.0,
            })
        );
        assert_eq!(
            parse_tap_command("  apply 0.0 1.0 \r\n"),
            Some(TapCommand::Apply {
                fill_opacity: 0.0,
                stroke_opacity: 1.0,
            })
        );
        assert_eq!(
            parse_tap_command("APPLY -0.5 2.5"),
            Some(TapCommand::Apply {
                fill_opacity: 0.0,
                stroke_opacity: 1.0,
            })
        );
        assert_eq!(parse_tap_command("RESTORE\n"), Some(TapCommand::Restore));
        assert_eq!(parse_tap_command("detach"), Some(TapCommand::Detach));
        assert_eq!(parse_tap_command(""), None);
        assert_eq!(parse_tap_command("APPLY NaN 0.0"), None);
        assert_eq!(parse_tap_command("APPLY 0.0"), None);
        assert_eq!(parse_tap_command("UNKNOWN 1 2"), None);
    }

    #[test]
    fn resolve_target_opacity_handles_multi_monitor_and_fallback_safely() {
        let targets = [
            TapTargetEntry {
                hwnd: 0x1001,
                fill_opacity_milli: 0,
                stroke_opacity_milli: 0,
            },
            TapTargetEntry {
                hwnd: 0x2002,
                fill_opacity_milli: 0,
                stroke_opacity_milli: 1000,
            },
        ];

        // Exact HWND match selects that monitor's fill/stroke independently.
        assert_eq!(
            resolve_target_opacity(Some(0x1001), TargetElementKind::BackgroundFill, &targets, 2),
            Some(0.0)
        );
        assert_eq!(
            resolve_target_opacity(Some(0x2002), TargetElementKind::BackgroundStroke, &targets, 2),
            None
        );
        // Monitor not in target list stays native.
        assert_eq!(
            resolve_target_opacity(Some(0x3003), TargetElementKind::BackgroundFill, &targets, 3),
            None
        );
        // Empty target list restores everything.
        assert_eq!(
            resolve_target_opacity(Some(0x1001), TargetElementKind::BackgroundFill, &[], 2),
            None
        );
        // Unresolved HWND on single monitor falls back cleanly.
        assert_eq!(
            resolve_target_opacity(None, TargetElementKind::BackgroundFill, &targets[..1], 1),
            Some(0.0)
        );
        // Unresolved HWND on multi-monitor with uniform fill across all monitors applies.
        assert_eq!(
            resolve_target_opacity(None, TargetElementKind::BackgroundFill, &targets, 2),
            Some(0.0)
        );
        // Unresolved HWND on multi-monitor when stroke differs stays conservative (None).
        assert_eq!(
            resolve_target_opacity(None, TargetElementKind::BackgroundStroke, &targets, 2),
            None
        );
    }

    #[test]
    fn ignores_win11_26h2_hover_and_overflow_flyout_taskbar_backgrounds() {
        let mut tracker = VisualTreeTracker::new();

        // Win11 26H2 taskbar thumbnail hover preview uses `Taskbar.TaskbarBackground` inside `Taskbar.FlyoutFrame`!
        assert!(tracker.on_add(0, 300, "Taskbar.FlyoutFrame".into(), "".into()).is_empty());
        assert!(tracker.on_add(300, 301, "Windows.UI.Xaml.Controls.Border".into(), "HoverFlyoutBackground".into()).is_empty());
        assert!(tracker.on_add(301, 302, "Taskbar.TaskbarBackground".into(), "HoverFlyoutBackgroundControl".into()).is_empty());
        assert!(tracker.on_add(302, 303, "Windows.UI.Xaml.Controls.Grid".into(), "".into()).is_empty());
        assert!(tracker.on_add(303, 304, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into()).is_empty());
        assert!(tracker.on_add(303, 305, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundStroke".into()).is_empty());

        // Overflow flyout border must also never match.
        assert!(tracker.on_add(0, 310, "Windows.UI.Xaml.Controls.Border".into(), "OverflowFlyoutBackgroundBorder".into()).is_empty());
        assert!(tracker.on_add(310, 311, "Taskbar.TaskbarBackground".into(), "".into()).is_empty());
        assert!(tracker.on_add(311, 312, "Windows.UI.Xaml.Shapes.Rectangle".into(), "BackgroundFill".into()).is_empty());

        assert_eq!(tracker.tracked_count(), 0);
        assert_eq!(
            extract_tap_dll_build_tag(r"C:\Users\u\AppData\Local\SoraAura\cache\tap\sora_taskbar_tap.a69905dbcd54.dll"),
            Some("a69905dbcd54".to_string())
        );
        assert_eq!(extract_tap_dll_build_tag(r"D:\Save\SoraAura\ext\sora_taskbar_tap.dll"), None);
    }
}
