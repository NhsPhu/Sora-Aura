//! Hot-reloading filesystem watcher and last-known-good registry for `.soraw` / `.auraw`
//! declarative desktop widget packages.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use rwe_core::widget_pkg::{
    WidgetPackage, WidgetPackageInstallResult, WidgetPackageSummary, install_package,
    load_package_from_dir, uninstall_package,
};
use tracing::{debug, info, warn};

/// Default debounce window for hot-reload filesystem events.
pub const HOT_RELOAD_DEBOUNCE: Duration = Duration::from_millis(200);

/// Non-blocking debounced filesystem watcher for widget package directories.
pub struct WidgetPackageHotReloader {
    _watcher: Option<RecommendedWatcher>,
    rx: mpsc::Receiver<PathBuf>,
    watched_roots: Vec<PathBuf>,
    pending: HashMap<PathBuf, Instant>,
    debounce: Duration,
}

impl WidgetPackageHotReloader {
    /// Creates a hot-reloader watching the provided root directories (creating none; missing
    /// directories are skipped gracefully without failing).
    pub fn watch_dirs(roots: Vec<PathBuf>) -> Self {
        Self::watch_dirs_with_debounce(roots, HOT_RELOAD_DEBOUNCE)
    }

    pub fn watch_dirs_with_debounce(roots: Vec<PathBuf>, debounce: Duration) -> Self {
        let (tx, rx) = mpsc::channel::<PathBuf>();
        let mut watched_roots = Vec::new();

        let watcher_res = RecommendedWatcher::new(
            move |res: notify::Result<Event>| {
                if let Ok(event) = res
                    && matches!(
                        event.kind,
                        notify::EventKind::Create(_)
                            | notify::EventKind::Modify(_)
                            | notify::EventKind::Remove(_)
                    )
                {
                    for p in event.paths {
                        let _ = tx.send(p);
                    }
                }
            },
            Config::default(),
        );

        let watcher = match watcher_res {
            Ok(mut w) => {
                for root in roots {
                    if !root.is_dir() {
                        continue;
                    }
                    let canonical = fs::canonicalize(&root).unwrap_or(root);
                    if watched_roots.contains(&canonical) {
                        continue;
                    }
                    match w.watch(&canonical, RecursiveMode::Recursive) {
                        Ok(()) => {
                            debug!(dir = %canonical.display(), "watching widget package directory for hot-reload");
                            watched_roots.push(canonical);
                        }
                        Err(err) => {
                            warn!(dir = %canonical.display(), error = %err, "failed to watch widget package directory");
                        }
                    }
                }
                Some(w)
            }
            Err(err) => {
                warn!(error = %err, "failed to create notify RecommendedWatcher for widget packages");
                None
            }
        };

        Self {
            _watcher: watcher,
            rx,
            watched_roots,
            pending: HashMap::new(),
            debounce,
        }
    }

    /// Returns the canonicalized directories currently being watched.
    #[allow(dead_code)]
    pub fn watched_roots(&self) -> &[PathBuf] {
        &self.watched_roots
    }

    /// Non-blocking drain of debounced changed file paths.
    pub fn poll_changed_paths(&mut self) -> Vec<PathBuf> {
        let now = Instant::now();
        while let Ok(path) = self.rx.try_recv() {
            self.pending.insert(path, now);
        }

        if self.pending.is_empty() {
            return Vec::new();
        }

        let mut ready = Vec::new();
        self.pending.retain(|path, last_seen| {
            if now.saturating_duration_since(*last_seen) >= self.debounce {
                ready.push(path.clone());
                false
            } else {
                true
            }
        });
        ready.sort();
        ready.dedup();
        ready
    }
}

/// Discovers candidate built-in `assets/widgets/` directories (installed next to exe,
/// parent of exe, or dev workspace root).
pub fn discover_builtin_widgets_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut candidates = Vec::new();

    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("assets").join("widgets"));
        if let Some(parent) = exe_dir.parent() {
            candidates.push(parent.join("assets").join("widgets"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("assets").join("widgets"));
    }

    for cand in candidates {
        if cand.is_dir() {
            let canon = fs::canonicalize(&cand).unwrap_or(cand);
            if !dirs.contains(&canon) {
                dirs.push(canon);
            }
        }
    }
    dirs
}

/// In-memory registry of loaded, validated `.soraw` / `.auraw` declarative widget packages
/// with last-known-good hot-reload protection.
pub struct WidgetPackageRegistry {
    builtin_dirs: Vec<PathBuf>,
    user_widgets_dir: PathBuf,
    packages: BTreeMap<String, WidgetPackage>,
    legacy_index: HashMap<(String, String), String>,
}

impl WidgetPackageRegistry {
    pub fn new(user_widgets_dir: PathBuf, builtin_dirs: Vec<PathBuf>) -> Self {
        let mut reg = Self {
            builtin_dirs,
            user_widgets_dir,
            packages: BTreeMap::new(),
            legacy_index: HashMap::new(),
        };
        reg.reload_all();
        reg
    }

    /// Returns all directories that should be watched by `WidgetPackageHotReloader`.
    pub fn watch_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.builtin_dirs.clone();
        roots.push(self.user_widgets_dir.clone());
        roots
    }

    /// Performs a full scan of built-in and user widget package directories.
    /// User-installed packages override built-in packages with the same ID.
    pub fn reload_all(&mut self) {
        let mut next: BTreeMap<String, WidgetPackage> = BTreeMap::new();

        for dir in &self.builtin_dirs {
            for pkg in scan_dir_with_builtin_flag(dir, true) {
                next.insert(pkg.manifest.id.clone(), pkg);
            }
        }
        for pkg in scan_dir_with_builtin_flag(&self.user_widgets_dir, false) {
            next.insert(pkg.manifest.id.clone(), pkg);
        }

        self.packages = next;
        self.rebuild_legacy_index();
    }

    /// Applies hot-reload updates for the given changed file paths.
    /// Broken edits are rejected safely, preserving the last-known-good `WidgetPackage`.
    /// Returns `true` if at least one package was added, updated, or removed.
    pub fn apply_changed_paths(&mut self, changed: &[PathBuf]) -> bool {
        if changed.is_empty() {
            return false;
        }

        let mut pkg_dirs: HashSet<(PathBuf, bool)> = HashSet::new();
        let canon_user = fs::canonicalize(&self.user_widgets_dir)
            .unwrap_or_else(|_| self.user_widgets_dir.clone());
        let canon_builtins: Vec<PathBuf> = self
            .builtin_dirs
            .iter()
            .map(|d| fs::canonicalize(d).unwrap_or_else(|_| d.clone()))
            .collect();

        for path in changed {
            let norm = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            if let Some(pkg_dir) = immediate_child_dir(&canon_user, &norm) {
                pkg_dirs.insert((pkg_dir, false));
                continue;
            }
            for bdir in &canon_builtins {
                if let Some(pkg_dir) = immediate_child_dir(bdir, &norm) {
                    pkg_dirs.insert((pkg_dir, true));
                    break;
                }
            }
        }

        let mut any_applied = false;
        for (pkg_dir, is_builtin) in pkg_dirs {
            if !pkg_dir.is_dir() {
                // Directory deleted: remove any package whose source_dir matched.
                let removed_ids: Vec<String> = self
                    .packages
                    .iter()
                    .filter(|(_, p)| p.source_dir.as_deref() == Some(pkg_dir.as_path()))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in removed_ids {
                    self.packages.remove(&id);
                    any_applied = true;
                }
                continue;
            }

            match load_package_from_dir(&pkg_dir, is_builtin) {
                Ok(pkg) => {
                    info!(
                        package_id = %pkg.manifest.id,
                        dir = %pkg_dir.display(),
                        "hot-reloaded declarative widget package"
                    );
                    self.packages.insert(pkg.manifest.id.clone(), pkg);
                    any_applied = true;
                }
                Err(err) => {
                    warn!(
                        dir = %pkg_dir.display(),
                        error = %err,
                        "hot-reload rejected invalid widget package edit; keeping last-known-good version"
                    );
                }
            }
        }

        if any_applied {
            self.rebuild_legacy_index();
        }
        any_applied
    }

    #[allow(dead_code)]
    pub fn get(&self, id: &str) -> Option<&WidgetPackage> {
        self.packages.get(id)
    }

    pub fn get_by_legacy(&self, legacy_kind: &str, legacy_template: &str) -> Option<&WidgetPackage> {
        let id = self
            .legacy_index
            .get(&(legacy_kind.to_string(), legacy_template.to_string()))?;
        self.packages.get(id)
    }

    pub fn summaries(&self) -> Vec<WidgetPackageSummary> {
        self.packages.values().map(WidgetPackage::summary).collect()
    }

    pub fn install(&mut self, path: &Path, force: bool) -> Result<WidgetPackageInstallResult, String> {
        let res = install_package(path, &self.user_widgets_dir, force).map_err(|e| e.to_string())?;
        self.reload_all();
        Ok(res)
    }

    pub fn uninstall(&mut self, package_id: &str) -> Result<(), String> {
        uninstall_package(&self.user_widgets_dir, package_id).map_err(|e| e.to_string())?;
        self.reload_all();
        Ok(())
    }

    fn rebuild_legacy_index(&mut self) {
        self.legacy_index.clear();
        for (id, pkg) in &self.packages {
            if let (Some(k), Some(t)) = (
                pkg.manifest.legacy_kind.as_deref(),
                pkg.manifest.legacy_template.as_deref(),
            ) {
                self.legacy_index
                    .insert((k.to_string(), t.to_string()), id.clone());
            }
        }
    }
}

fn scan_dir_with_builtin_flag(dir: &Path, is_builtin: bool) -> Vec<WidgetPackage> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        match load_package_from_dir(&path, is_builtin) {
            Ok(pkg) => out.push(pkg),
            Err(err) => {
                warn!(
                    dir = %path.display(),
                    error = %err,
                    "skipping invalid widget package directory"
                );
            }
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

fn immediate_child_dir(root: &Path, path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(root).ok()?;
    let first = rel.components().next()?;
    let child = root.join(first.as_os_str());
    Some(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rwe_core::widget_pkg::{
        LayerKind, LayerNode, WidgetCategory, WidgetManifest, WidgetStyleTokens,
    };

    fn write_test_package(pkg_dir: &Path, accent: &str) {
        fs::create_dir_all(pkg_dir).unwrap();
        let manifest = WidgetManifest {
            id: "test-hot-clock".into(),
            name_vi: "Đồng hồ Hot Reload".into(),
            name_en: "Hot Reload Clock".into(),
            description_vi: "Test".into(),
            description_en: "Test".into(),
            category: WidgetCategory::Clock,
            author: "Sora Aura".into(),
            version: "1.0.0".into(),
            license: "MIT".into(),
            default_width: 240,
            default_height: 100,
            min_width: 140,
            min_height: 80,
            legacy_kind: Some("clock_calendar".into()),
            legacy_template: Some("modern_card".into()),
            permissions: Vec::new(),
        };
        let style = WidgetStyleTokens {
            accent: accent.into(),
            ..Default::default()
        };
        let layout = LayerNode {
            id: "root".into(),
            kind: LayerKind::Group,
            width: 240.0,
            height: 100.0,
            children: vec![LayerNode {
                id: "clock_text".into(),
                kind: LayerKind::Text,
                x: 16.0,
                y: 24.0,
                width: 208.0,
                height: 48.0,
                text: Some("12:00".into()),
                font_size: Some(36.0),
                fill: Some("$accent".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        fs::write(pkg_dir.join("manifest.toml"), manifest.to_toml_string()).unwrap();
        fs::write(pkg_dir.join("style.toml"), style.to_toml_string()).unwrap();
        fs::write(
            pkg_dir.join("layout.json"),
            serde_json::to_string_pretty(&layout).unwrap(),
        )
        .unwrap();
        fs::write(pkg_dir.join("properties.json"), "[]").unwrap();
        fs::write(pkg_dir.join("bindings.json"), "[]").unwrap();
        fs::write(pkg_dir.join("animations.json"), "[]").unwrap();
    }

    #[test]
    fn hot_reload_applies_valid_style_edit_and_rejects_corrupt_layout_safely() {
        let root = std::env::temp_dir().join(format!(
            "sora-hot-reload-test-{}",
            uuid::Uuid::new_v4()
        ));
        let widgets_dir = root.join("widgets");
        let pkg_dir = widgets_dir.join("test-hot-clock");
        write_test_package(&pkg_dir, "#5BC0FF");

        let mut registry = WidgetPackageRegistry::new(widgets_dir.clone(), Vec::new());
        assert_eq!(
            registry.get("test-hot-clock").unwrap().style.accent,
            "#5BC0FF"
        );

        let mut reloader = WidgetPackageHotReloader::watch_dirs(vec![widgets_dir.clone()]);

        // 1. Modify style.toml and verify hot-reload applies within 1.5s
        let updated_style = WidgetStyleTokens {
            accent: "#FF44AA".into(),
            ..Default::default()
        };
        fs::write(pkg_dir.join("style.toml"), updated_style.to_toml_string()).unwrap();

        let deadline = Instant::now() + Duration::from_millis(1500);
        let mut reloaded = false;
        while Instant::now() < deadline {
            let changed = reloader.poll_changed_paths();
            if !changed.is_empty() && registry.apply_changed_paths(&changed) {
                reloaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(reloaded, "expected style.toml edit to hot-reload within 1.5s");
        assert_eq!(
            registry.get("test-hot-clock").unwrap().style.accent,
            "#FF44AA"
        );

        // 2. Corrupt layout.json and verify reload rejects broken edit and keeps last-known-good
        fs::write(pkg_dir.join("layout.json"), "{ invalid json").unwrap();

        let deadline2 = Instant::now() + Duration::from_millis(1500);
        let mut saw_event = false;
        while Instant::now() < deadline2 {
            let changed = reloader.poll_changed_paths();
            if !changed.is_empty() {
                saw_event = true;
                let applied = registry.apply_changed_paths(&changed);
                assert!(
                    !applied,
                    "corrupted layout.json must be rejected by hot-reload"
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(saw_event, "expected hot-reloader to detect layout.json edit");
        assert_eq!(
            registry.get("test-hot-clock").unwrap().style.accent,
            "#FF44AA",
            "last-known-good WidgetPackage must remain intact after broken edit"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
