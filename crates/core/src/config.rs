use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{
    CURRENT_CONFIG_SCHEMA_VERSION, CoreError, CoreResult, DEFAULT_UPDATE_REPO_SLUG,
    PersistedConfig,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Canonical application directory name under `%LOCALAPPDATA%`.
pub const APP_DATA_DIR_NAME: &str = "SoraAura";

/// Legacy application directory name under `%LOCALAPPDATA%` migrated on first launch.
pub const LEGACY_APP_DATA_DIR_NAME: &str = "RustWallpaperEngine";

/// Canonical application directory layout (`%LOCALAPPDATA%\SoraAura`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    base_dir: PathBuf,
    legacy_base_dir: Option<PathBuf>,
}

impl AppPaths {
    /// Resolves `%LOCALAPPDATA%\SoraAura` on Windows, honoring an explicit
    /// `RWE_DATA_DIR` environment override when set (useful for isolated tests & benchmarks).
    ///
    /// When using the default Windows data directory, performs a safe, non-destructive one-time
    /// copy migration from `%LOCALAPPDATA%\RustWallpaperEngine` if `SoraAura\settings.json` does
    /// not yet exist and legacy data is present.
    pub fn default_windows() -> CoreResult<Self> {
        if let Some(override_dir) = std::env::var_os("RWE_DATA_DIR")
            && !override_dir.is_empty()
        {
            return Ok(Self::from_base_dir(PathBuf::from(override_dir)));
        }
        let local_data = dirs::data_local_dir().ok_or_else(|| {
            CoreError::PathError("unable to resolve local app data directory".into())
        })?;
        let base_dir = local_data.join(APP_DATA_DIR_NAME);
        let legacy_dir = local_data.join(LEGACY_APP_DATA_DIR_NAME);
        if let Err(err) = migrate_legacy_data_dir(&legacy_dir, &base_dir) {
            tracing::warn!(
                legacy = %legacy_dir.display(),
                current = %base_dir.display(),
                error = %err,
                "legacy data directory migration failed; continuing with fresh Sora Aura directory"
            );
        }
        Ok(Self {
            base_dir,
            legacy_base_dir: Some(legacy_dir),
        })
    }

    /// Creates an isolated path layout rooted at `base_dir` (ideal for tests or portable mode).
    pub fn from_base_dir(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            legacy_base_dir: None,
        }
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn library_db_path(&self) -> PathBuf {
        self.base_dir.join("library.db")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.base_dir.join("settings.json")
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        self.base_dir.join("cache").join("thumbs")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.base_dir.join("logs")
    }

    pub fn library_media_dir(&self) -> PathBuf {
        self.base_dir.join("library")
    }

    pub fn bundled_shaders_dir(&self) -> PathBuf {
        self.base_dir.join("bundled_shaders")
    }

    pub fn widgets_dir(&self) -> PathBuf {
        self.base_dir.join("widgets")
    }

    /// Creates all required application directories if missing.
    ///
    /// When constructed via [`AppPaths::default_windows`], also ensures any one-time legacy
    /// migration from `%LOCALAPPDATA%\RustWallpaperEngine` has run before creating subdirs.
    pub fn ensure_dirs(&self) -> CoreResult<()> {
        if let Some(legacy_dir) = &self.legacy_base_dir
            && let Err(err) = migrate_legacy_data_dir(legacy_dir, &self.base_dir)
        {
            tracing::warn!(
                legacy = %legacy_dir.display(),
                current = %self.base_dir.display(),
                error = %err,
                "legacy data directory migration failed during ensure_dirs"
            );
        }
        fs::create_dir_all(&self.base_dir)?;
        fs::create_dir_all(self.thumbs_dir())?;
        fs::create_dir_all(self.logs_dir())?;
        fs::create_dir_all(self.library_media_dir())?;
        fs::create_dir_all(self.bundled_shaders_dir())?;
        fs::create_dir_all(self.widgets_dir())?;
        Ok(())
    }
}

/// Safely and non-destructively copies existing user data from a legacy `RustWallpaperEngine`
/// directory into the new `SoraAura` directory on first launch.
///
/// Runs ONLY when `current\settings.json` does NOT exist AND `legacy\settings.json` DOES exist.
/// Copies `settings.json`, `library.db` (plus `-wal` and `-shm` sidecars if present), and the
/// `library/` directory recursively without deleting or mutating any files in `legacy`.
///
/// Returns `Ok(true)` if migration was performed, or `Ok(false)` if skipped.
pub fn migrate_legacy_data_dir(legacy: &Path, current: &Path) -> CoreResult<bool> {
    if legacy == current {
        return Ok(false);
    }

    let current_settings = current.join("settings.json");
    let legacy_settings = legacy.join("settings.json");
    if current_settings.exists() || !legacy_settings.is_file() {
        return Ok(false);
    }

    fs::create_dir_all(current)?;

    // Copy library files & SQLite DB first so `settings.json` acts as the completion marker.
    for file_name in ["library.db", "library.db-wal", "library.db-shm"] {
        let src = legacy.join(file_name);
        let dst = current.join(file_name);
        if src.is_file() && !dst.exists() {
            fs::copy(&src, &dst)?;
        }
    }

    let legacy_library_dir = legacy.join("library");
    if legacy_library_dir.is_dir() {
        copy_dir_recursive(&legacy_library_dir, &current.join("library"))?;
    }

    fs::copy(&legacy_settings, &current_settings)?;
    tracing::info!(
        from = %legacy.display(),
        to = %current.display(),
        "Migrated legacy RustWallpaperEngine user data to SoraAura"
    );
    Ok(true)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> CoreResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Loads `settings.json` from `path`. Returns [`PersistedConfig::default`] if the file does not exist.
///
/// When an older `schema_version < CURRENT_CONFIG_SCHEMA_VERSION` is detected, creates a backup
/// (`settings.json.v{old}.bak`) before migrating and saving atomically.
pub fn load_config(path: &Path) -> CoreResult<PersistedConfig> {
    if !path.exists() {
        return Ok(PersistedConfig::default());
    }
    let raw = fs::read_to_string(path)?;
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut cfg: PersistedConfig = serde_json::from_str(trimmed)?;
    cfg.performance = cfg.performance.clamped();
    cfg.settings.taskbar = cfg.settings.taskbar.clamped();
    cfg.settings.taskbar_widget = cfg.settings.taskbar_widget.clamped();

    if cfg.schema_version < CURRENT_CONFIG_SCHEMA_VERSION {
        let old_ver = cfg.schema_version;
        let backup_path = backup_path_for_schema(path, old_ver);
        if !backup_path.exists() {
            let _ = fs::copy(path, &backup_path);
        }
        if cfg.settings.update_repo_slug.trim().is_empty() {
            cfg.settings.update_repo_slug = DEFAULT_UPDATE_REPO_SLUG.to_string();
        }
        cfg.schema_version = CURRENT_CONFIG_SCHEMA_VERSION;
        if let Err(err) = save_config_atomic(path, &cfg) {
            tracing::warn!(
                path = %path.display(),
                old_ver,
                error = %err,
                "failed to persist migrated settings.json; continuing with in-memory upgraded config"
            );
        } else {
            tracing::info!(
                path = %path.display(),
                backup = %backup_path.display(),
                from_version = old_ver,
                to_version = CURRENT_CONFIG_SCHEMA_VERSION,
                "Migrated settings.json schema with automatic backup"
            );
        }
    }

    Ok(cfg)
}

fn backup_path_for_schema(path: &Path, old_version: u32) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(format!(".v{old_version}.bak"));
    PathBuf::from(os)
}

/// Atomically writes `settings.json` via write-to-temp + `sync_all()` + OS atomic replace
/// (`MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on Windows).
pub fn save_config_atomic(path: &Path, config: &PersistedConfig) -> CoreResult<()> {
    let mut sanitized = config.clone();
    sanitized.performance = sanitized.performance.clamped();
    sanitized.settings.taskbar = sanitized.settings.taskbar.clamped();
    sanitized.settings.taskbar_widget = sanitized.settings.taskbar_widget.clamped();
    let json_bytes = serde_json::to_vec_pretty(&sanitized)?;
    atomic_write_bytes(path, &json_bytes)
}

/// Atomically writes arbitrary bytes to `path` by flushing a sibling temporary file and replacing `path`.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    let parent = path.parent().ok_or_else(|| {
        CoreError::PathError(format!(
            "target path has no parent directory: {}",
            path.display()
        ))
    })?;
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{seq}.tmp"));

    let write_result = (|| -> CoreResult<()> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file_atomic(&tmp_path, path)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}

#[cfg(windows)]
fn replace_file_atomic(src: &Path, dst: &Path) -> CoreResult<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let src_w: Vec<u16> = src
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: Both `src_w` and `dst_w` are valid null-terminated UTF-16 buffers that outlive the call.
    unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| CoreError::Io(std::io::Error::other(format!("MoveFileExW failed: {e}"))))
}

#[cfg(not(windows))]
fn replace_file_atomic(src: &Path, dst: &Path) -> CoreResult<()> {
    fs::rename(src, dst)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_legacy_data_dir_copies_settings_db_wal_shm_and_library_non_destructively() {
        let root = std::env::temp_dir().join(format!(
            "sora-aura-migrate-test-{}",
            uuid::Uuid::new_v4()
        ));
        let legacy = root.join("RustWallpaperEngine");
        let current = root.join("SoraAura");

        // 1. No legacy settings -> skipped.
        assert!(!migrate_legacy_data_dir(&legacy, &current).unwrap());
        assert!(!current.exists());

        // 2. Populate legacy directory with settings, SQLite DB + WAL/SHM, and nested library media.
        fs::create_dir_all(legacy.join("library").join("wp-01")).unwrap();
        let mut cfg = PersistedConfig::default();
        cfg.settings.autostart_enabled = true;
        save_config_atomic(&legacy.join("settings.json"), &cfg).unwrap();
        fs::write(legacy.join("library.db"), b"sqlite-main-bytes").unwrap();
        fs::write(legacy.join("library.db-wal"), b"sqlite-wal-bytes").unwrap();
        fs::write(legacy.join("library.db-shm"), b"sqlite-shm-bytes").unwrap();
        fs::write(
            legacy.join("library").join("wp-01").join("scene.mp4"),
            b"video-payload",
        )
        .unwrap();

        // 3. First migration copies everything and keeps legacy intact.
        assert!(migrate_legacy_data_dir(&legacy, &current).unwrap());
        let migrated_cfg = load_config(&current.join("settings.json")).unwrap();
        assert!(migrated_cfg.settings.autostart_enabled);
        assert_eq!(
            fs::read(current.join("library.db")).unwrap(),
            b"sqlite-main-bytes"
        );
        assert_eq!(
            fs::read(current.join("library.db-wal")).unwrap(),
            b"sqlite-wal-bytes"
        );
        assert_eq!(
            fs::read(current.join("library.db-shm")).unwrap(),
            b"sqlite-shm-bytes"
        );
        assert_eq!(
            fs::read(current.join("library").join("wp-01").join("scene.mp4")).unwrap(),
            b"video-payload"
        );
        // Non-destructive guarantee: legacy files remain untouched.
        assert!(legacy.join("settings.json").is_file());
        assert!(legacy.join("library.db").is_file());

        // 4. Subsequent runs do NOT overwrite current settings.
        let mut updated_cfg = migrated_cfg;
        updated_cfg.settings.autostart_enabled = false;
        save_config_atomic(&current.join("settings.json"), &updated_cfg).unwrap();
        assert!(!migrate_legacy_data_dir(&legacy, &current).unwrap());
        let after_second = load_config(&current.join("settings.json")).unwrap();
        assert!(!after_second.settings.autostart_enabled);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_config_migrates_v1_to_v2_with_backup_and_default_repo() {
        let root = std::env::temp_dir().join(format!(
            "sora-aura-schema-mig-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        let cfg_path = root.join("settings.json");
        let legacy_json = r#"{"schema_version":1,"settings":{"autostart_enabled":true,"update_repo_slug":""}}"#;
        fs::write(&cfg_path, legacy_json).unwrap();

        let loaded = load_config(&cfg_path).unwrap();
        assert_eq!(loaded.schema_version, CURRENT_CONFIG_SCHEMA_VERSION);
        assert!(loaded.settings.autostart_enabled);
        assert_eq!(loaded.settings.update_repo_slug, DEFAULT_UPDATE_REPO_SLUG);
        assert!(!loaded.settings.taskbar.experimental_tap_enabled);

        let backup = root.join("settings.json.v1.bak");
        assert!(backup.is_file(), "pre-migration backup must be created");
        assert_eq!(fs::read_to_string(&backup).unwrap(), legacy_json);

        let _ = fs::remove_dir_all(&root);
    }
}
