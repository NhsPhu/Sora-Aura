//! Loader, packer, atomic installer, uninstaller, and scanner for `.soraw` / `.auraw`
//! declarative widget packages.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::schema::{
    LayerNode, WidgetAnimation, WidgetBinding, WidgetManifest, WidgetPackage,
    WidgetPackageInstallResult, WidgetPackageSummary, WidgetPropertyDef, WidgetStyleTokens,
};
use super::validator::{REQUIRED_PACKAGE_FILES, is_valid_package_id, validate_package};
use super::zip_mini::{
    MAX_ARCHIVE_COMPRESSED_BYTES, MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_UNCOMPRESSED_BYTES,
    is_supported_archive_path, read_zip_archive, validate_entry_path, write_zip_archive,
};
use super::{WidgetPkgError, WidgetPkgResult};

/// Computes a deterministic BLAKE3 hex digest over all files in a widget package.
pub fn compute_package_blake3(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = blake3::Hasher::new();
    for (path, bytes) in files {
        hasher.update(&(path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hasher.finalize().to_hex().to_string()
}

/// Parses and validates a [`WidgetPackage`] from an in-memory map of relative paths to bytes.
pub fn load_package_from_files(
    files: &BTreeMap<String, Vec<u8>>,
    source_dir: Option<PathBuf>,
    is_builtin: bool,
) -> WidgetPkgResult<WidgetPackage> {
    let mut missing = Vec::new();
    for &req in REQUIRED_PACKAGE_FILES {
        if !files.contains_key(req) {
            missing.push(req);
        }
    }
    if !missing.is_empty() {
        return Err(WidgetPkgError::InvalidPackage(format!(
            "missing required package file(s): {}",
            missing.join(", ")
        )));
    }

    let read_utf8 = |name: &str| -> WidgetPkgResult<&str> {
        let bytes = files
            .get(name)
            .ok_or_else(|| WidgetPkgError::InvalidPackage(format!("missing `{name}`")))?;
        let s = std::str::from_utf8(bytes).map_err(|_| {
            WidgetPkgError::InvalidPackage(format!("`{name}` is not valid UTF-8"))
        })?;
        Ok(s.strip_prefix('\u{feff}').unwrap_or(s))
    };

    let manifest = WidgetManifest::from_toml_str(read_utf8("manifest.toml")?)?;
    let style = WidgetStyleTokens::from_toml_str(read_utf8("style.toml")?)?;
    let layout: LayerNode =
        serde_json::from_str(read_utf8("layout.json")?).map_err(|source| WidgetPkgError::Json {
            file: "layout.json".into(),
            source,
        })?;
    let properties: Vec<WidgetPropertyDef> = serde_json::from_str(read_utf8("properties.json")?)
        .map_err(|source| WidgetPkgError::Json {
            file: "properties.json".into(),
            source,
        })?;
    let bindings: Vec<WidgetBinding> = serde_json::from_str(read_utf8("bindings.json")?)
        .map_err(|source| WidgetPkgError::Json {
            file: "bindings.json".into(),
            source,
        })?;
    let animations: Vec<WidgetAnimation> = serde_json::from_str(read_utf8("animations.json")?)
        .map_err(|source| WidgetPkgError::Json {
            file: "animations.json".into(),
            source,
        })?;

    let preview_png = files.get("preview.png").cloned();
    let signed = files.contains_key("signature.minisig");

    let mut assets = BTreeMap::new();
    for (k, v) in files {
        if REQUIRED_PACKAGE_FILES.contains(&k.as_str())
            || k == "preview.png"
            || k == "signature.minisig"
        {
            continue;
        }
        assets.insert(k.clone(), v.clone());
    }

    let blake3_hex = compute_package_blake3(files);
    let mut pkg = WidgetPackage {
        manifest,
        style,
        layout,
        properties,
        bindings,
        animations,
        source_dir,
        assets,
        preview_png,
        blake3_hex,
        signed,
        warnings: Vec::new(),
        is_builtin,
    };

    pkg.warnings = validate_package(&pkg)?;
    Ok(pkg)
}

/// Loads and validates a widget package from an unpacked directory on disk.
pub fn load_package_from_dir(dir: &Path, is_builtin: bool) -> WidgetPkgResult<WidgetPackage> {
    let files = collect_dir_files(dir)?;
    load_package_from_files(&files, Some(dir.to_path_buf()), is_builtin)
}

/// Loads and validates a widget package from a `.soraw` or `.auraw` PKZIP archive.
pub fn load_package_from_archive(path: &Path) -> WidgetPkgResult<WidgetPackage> {
    if !is_supported_archive_path(path) {
        return Err(WidgetPkgError::UnsupportedExtension(
            path.display().to_string(),
        ));
    }
    let meta = fs::metadata(path)?;
    if meta.len() as usize > MAX_ARCHIVE_COMPRESSED_BYTES {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "archive `{}` size {} bytes exceeds maximum {MAX_ARCHIVE_COMPRESSED_BYTES} bytes",
            path.display(),
            meta.len()
        )));
    }
    let bytes = fs::read(path)?;
    let files = read_zip_archive(&bytes)?;
    load_package_from_files(&files, None, false)
}

/// Validates either a widget package directory or a `.soraw` / `.auraw` archive file.
pub fn validate_package_path(path: &Path) -> WidgetPkgResult<WidgetPackage> {
    if path.is_dir() {
        load_package_from_dir(path, false)
    } else if path.is_file() {
        load_package_from_archive(path)
    } else {
        Err(WidgetPkgError::InvalidPackage(format!(
            "package path does not exist: {}",
            path.display()
        )))
    }
}

/// Validates a widget directory and packs it deterministically into a `.soraw` / `.auraw` archive.
pub fn pack_package_dir(
    src_dir: &Path,
    out_archive: &Path,
) -> WidgetPkgResult<WidgetPackageSummary> {
    if !is_supported_archive_path(out_archive) {
        return Err(WidgetPkgError::UnsupportedExtension(
            out_archive.display().to_string(),
        ));
    }
    let files = collect_dir_files(src_dir)?;
    let pkg = load_package_from_files(&files, Some(src_dir.to_path_buf()), false)?;
    let archive_bytes = write_zip_archive(&files)?;
    crate::atomic_write_bytes(out_archive, &archive_bytes)
        .map_err(|e| WidgetPkgError::Io(std::io::Error::other(e.to_string())))?;
    Ok(pkg.summary())
}

/// Installs a widget package (from a `.soraw`/`.auraw` archive or directory) into `widgets_dir/<id>`.
pub fn install_package(
    source_path: &Path,
    widgets_dir: &Path,
    force: bool,
) -> WidgetPkgResult<WidgetPackageInstallResult> {
    let files = if source_path.is_dir() {
        collect_dir_files(source_path)?
    } else if source_path.is_file() {
        if !is_supported_archive_path(source_path) {
            return Err(WidgetPkgError::UnsupportedExtension(
                source_path.display().to_string(),
            ));
        }
        let meta = fs::metadata(source_path)?;
        if meta.len() as usize > MAX_ARCHIVE_COMPRESSED_BYTES {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "archive size {} bytes exceeds maximum {MAX_ARCHIVE_COMPRESSED_BYTES} bytes",
                meta.len()
            )));
        }
        let bytes = fs::read(source_path)?;
        read_zip_archive(&bytes)?
    } else {
        return Err(WidgetPkgError::InvalidPackage(format!(
            "source package path does not exist: {}",
            source_path.display()
        )));
    };

    let mut pkg = load_package_from_files(&files, None, false)?;
    let package_id = pkg.manifest.id.clone();

    fs::create_dir_all(widgets_dir)?;
    let target_dir = widgets_dir.join(&package_id);
    let replaced_existing = target_dir.exists();
    if replaced_existing && !force {
        return Err(WidgetPkgError::AlreadyInstalled { package_id });
    }

    let staging_dir = widgets_dir.join(format!(".staging-{package_id}-{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> WidgetPkgResult<()> {
        fs::create_dir_all(&staging_dir)?;
        for (rel_path, content) in &files {
            let safe_rel = validate_entry_path(rel_path)?;
            let dst = staging_dir.join(safe_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&dst, content)?;
        }
        if target_dir.exists() {
            fs::remove_dir_all(&target_dir)?;
        }
        fs::rename(&staging_dir, &target_dir)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    write_res?;

    pkg.source_dir = Some(target_dir.clone());
    let warnings = pkg.warnings.clone();
    Ok(WidgetPackageInstallResult {
        package: pkg.summary(),
        installed_dir: target_dir,
        replaced_existing,
        warnings,
    })
}

/// Uninstalls an installed widget package from `widgets_dir/<package_id>`.
pub fn uninstall_package(widgets_dir: &Path, package_id: &str) -> WidgetPkgResult<()> {
    if !is_valid_package_id(package_id) {
        return Err(WidgetPkgError::SecurityViolation(format!(
            "invalid package id `{package_id}`"
        )));
    }
    let target_dir = widgets_dir.join(package_id);
    if !target_dir.exists() {
        return Err(WidgetPkgError::NotInstalled {
            package_id: package_id.to_string(),
        });
    }
    fs::remove_dir_all(&target_dir)?;
    Ok(())
}

/// Scans `widgets_dir` for valid installed widget packages, sorted deterministically by ID.
/// Invalid or corrupt subdirectories are logged and skipped without failing the scan.
pub fn scan_installed_packages(widgets_dir: &Path) -> Vec<WidgetPackage> {
    let mut packages = Vec::new();
    let Ok(entries) = fs::read_dir(widgets_dir) else {
        return packages;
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
        match load_package_from_dir(&path, false) {
            Ok(pkg) => packages.push(pkg),
            Err(err) => {
                tracing::warn!(
                    dir = %path.display(),
                    error = %err,
                    "skipping invalid installed widget package directory"
                );
            }
        }
    }

    packages.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    packages
}

fn collect_dir_files(root: &Path) -> WidgetPkgResult<BTreeMap<String, Vec<u8>>> {
    if !root.is_dir() {
        return Err(WidgetPkgError::InvalidPackage(format!(
            "not a directory: {}",
            root.display()
        )));
    }
    let mut files = BTreeMap::new();
    let mut total_bytes = 0usize;
    walk_dir_recursive(root, root, &mut files, &mut total_bytes)?;
    Ok(files)
}

fn walk_dir_recursive(
    root: &Path,
    current: &Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    total_bytes: &mut usize,
) -> WidgetPkgResult<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(WidgetPkgError::SecurityViolation(format!(
                "symlinks are not allowed inside widget packages: {}",
                entry.path().display()
            )));
        }
        let path = entry.path();
        if file_type.is_dir() {
            walk_dir_recursive(root, &path, files, total_bytes)?;
        } else if file_type.is_file() {
            if files.len() >= MAX_ARCHIVE_ENTRIES {
                return Err(WidgetPkgError::SecurityViolation(format!(
                    "package exceeds maximum entry count ({MAX_ARCHIVE_ENTRIES})"
                )));
            }
            let rel = path.strip_prefix(root).map_err(|_| {
                WidgetPkgError::InvalidPackage("failed to compute relative path".into())
            })?;
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let safe_rel = validate_entry_path(&rel_posix)?;
            let meta = entry.metadata()?;
            let size = usize::try_from(meta.len()).unwrap_or(usize::MAX);
            *total_bytes = total_bytes.checked_add(size).ok_or_else(|| {
                WidgetPkgError::SecurityViolation("package size overflow".into())
            })?;
            if *total_bytes > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
                return Err(WidgetPkgError::SecurityViolation(format!(
                    "package uncompressed size exceeds maximum {MAX_ARCHIVE_UNCOMPRESSED_BYTES} bytes"
                )));
            }
            let data = fs::read(&path)?;
            files.insert(safe_rel, data);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget_pkg::validator::tests::sample_valid_package;

    fn write_sample_pkg_dir(dir: &Path) {
        let pkg = sample_valid_package();
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("manifest.toml"), pkg.manifest.to_toml_string()).unwrap();
        fs::write(dir.join("style.toml"), pkg.style.to_toml_string()).unwrap();
        fs::write(
            dir.join("layout.json"),
            serde_json::to_string_pretty(&pkg.layout).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("properties.json"),
            serde_json::to_string_pretty(&pkg.properties).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("bindings.json"),
            serde_json::to_string_pretty(&pkg.bindings).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("animations.json"),
            serde_json::to_string_pretty(&pkg.animations).unwrap(),
        )
        .unwrap();
        if let Some(ref png) = pkg.preview_png {
            fs::write(dir.join("preview.png"), png).unwrap();
        }
        fs::write(dir.join("assets").join("badge.txt"), b"sora").unwrap();
    }

    #[test]
    fn pack_validate_install_scan_and_uninstall_round_trip() {
        let root =
            std::env::temp_dir().join(format!("sora-widget-pkg-test-{}", uuid::Uuid::new_v4()));
        let src_dir = root.join("src_clock");
        let archive_path = root.join("sora-clock-mini.soraw");
        let widgets_dir = root.join("widgets");

        write_sample_pkg_dir(&src_dir);

        // 1. Pack directory -> .soraw
        let packed_summary = pack_package_dir(&src_dir, &archive_path).unwrap();
        assert_eq!(packed_summary.id, "sora-clock-mini");
        assert!(archive_path.is_file());

        // 2. Validate archive directly
        let validated = validate_package_path(&archive_path).unwrap();
        assert_eq!(validated.blake3_hex, packed_summary.blake3_hex);
        assert_eq!(validated.assets.get("assets/badge.txt").unwrap(), b"sora");

        // 3. Install into widgets_dir
        let installed = install_package(&archive_path, &widgets_dir, false).unwrap();
        assert!(!installed.replaced_existing);
        assert_eq!(installed.package.id, "sora-clock-mini");
        assert!(installed.installed_dir.is_dir());

        // 4. Duplicate install without force fails; with force succeeds
        assert!(matches!(
            install_package(&archive_path, &widgets_dir, false),
            Err(WidgetPkgError::AlreadyInstalled { .. })
        ));
        let reinstalled = install_package(&archive_path, &widgets_dir, true).unwrap();
        assert!(reinstalled.replaced_existing);

        // 5. Scan installed packages
        let scanned = scan_installed_packages(&widgets_dir);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].manifest.id, "sora-clock-mini");

        // 6. Uninstall
        uninstall_package(&widgets_dir, "sora-clock-mini").unwrap();
        assert!(scan_installed_packages(&widgets_dir).is_empty());
        assert!(matches!(
            uninstall_package(&widgets_dir, "sora-clock-mini"),
            Err(WidgetPkgError::NotInstalled { .. })
        ));

        // 7. Reject path traversal on uninstall
        assert!(matches!(
            uninstall_package(&widgets_dir, "../escape"),
            Err(WidgetPkgError::SecurityViolation(_))
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
