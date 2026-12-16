use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use rwe_core::widget_pkg::{
    LayerKind, LayerNode, MAX_ARCHIVE_UNCOMPRESSED_BYTES, MAX_LAYER_DEPTH, WidgetBinding,
    WidgetPkgError, install_package, load_package_from_archive, load_package_from_files,
    pack_package_dir, read_zip_archive, scan_installed_packages, validate_package,
    validate_package_path,
};
use rwe_core::{
    AudioVisualizerMode, ClockTemplate, DesktopWidgetKind, MusicTemplate, NetworkBatteryTemplate,
    SystemMonitorTemplate, TimerTemplate, WeatherTemplate,
};

fn assets_widgets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("widgets")
}

fn expected_legacy_pairs() -> HashSet<(String, String)> {
    let mut pairs = HashSet::new();
    for tpl in ClockTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::ClockCalendar.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for tpl in MusicTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::Music.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for tpl in SystemMonitorTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::SystemMonitor.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for tpl in WeatherTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::Weather.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for tpl in NetworkBatteryTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::NetworkBattery.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for tpl in TimerTemplate::ALL {
        pairs.insert((
            DesktopWidgetKind::CountdownTimer.as_str().to_string(),
            tpl.as_str().to_string(),
        ));
    }
    for mode in AudioVisualizerMode::ALL {
        pairs.insert((
            DesktopWidgetKind::AudioVisualizer.as_str().to_string(),
            mode.as_str().to_string(),
        ));
    }
    assert_eq!(pairs.len(), 31, "expected exactly 31 built-in template pairs");
    pairs
}

/// Builds a raw PKZIP buffer with arbitrary entry names/payloads (bypassing `write_zip_archive`
/// path validation) so adversarial zip-slip and zip-bomb tests exercise the parser directly.
fn build_raw_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central_dir = Vec::new();
    let mut count = 0u16;

    for &(name, data, use_deflate) in entries {
        let crc = crc32fast::hash(data);
        let (method, payload): (u16, Vec<u8>) = if use_deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
            enc.write_all(data).expect("deflate write");
            (8, enc.finish().expect("deflate finish"))
        } else {
            (0, data.to_vec())
        };

        let local_offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let comp_len = payload.len() as u32;
        let uncomp_len = data.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        // Central directory header
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&method.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&comp_len.to_le_bytes());
        central_dir.extend_from_slice(&uncomp_len.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);

        count += 1;
    }

    let cd_offset = out.len() as u32;
    let cd_size = central_dir.len() as u32;
    out.extend_from_slice(&central_dir);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk num
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    out
}

fn collect_package_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(root)
        .expect("assets/widgets directory must exist")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

#[test]
fn validates_all_31_builtin_widget_packages_and_pack_install_round_trip() {
    let widgets_root = assets_widgets_dir();
    let pkg_dirs = collect_package_dirs(&widgets_root);
    assert_eq!(
        pkg_dirs.len(),
        31,
        "expected exactly 31 built-in widget package directories in {}",
        widgets_root.display()
    );

    let expected_pairs = expected_legacy_pairs();
    let mut seen_ids = HashSet::new();
    let mut seen_pairs = HashSet::new();

    let tmp_root = std::env::temp_dir().join(format!(
        "sora-builtin-widgets-test-{}",
        uuid::Uuid::new_v4()
    ));
    let archives_dir = tmp_root.join("archives");
    let install_dir = tmp_root.join("installed");
    fs::create_dir_all(&archives_dir).unwrap();
    fs::create_dir_all(&install_dir).unwrap();

    for dir in &pkg_dirs {
        let dir_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("UTF-8 dir name");

        let pkg = validate_package_path(dir)
            .unwrap_or_else(|err| panic!("package `{dir_name}` failed validation: {err}"));

        assert_eq!(
            pkg.manifest.id, dir_name,
            "directory name must match manifest.id"
        );
        assert!(
            seen_ids.insert(pkg.manifest.id.clone()),
            "duplicate package id `{}`",
            pkg.manifest.id
        );
        assert_eq!(pkg.manifest.author, "Sora Aura");
        assert_eq!(pkg.manifest.version, "1.0.0");

        let preview = pkg
            .preview_png
            .as_ref()
            .unwrap_or_else(|| panic!("package `{dir_name}` is missing preview.png"));
        assert!(
            preview.len() > 64 && preview.starts_with(b"\x89PNG\r\n\x1a\n"),
            "package `{dir_name}` preview.png must be a valid non-empty PNG"
        );

        let kind = pkg
            .manifest
            .legacy_kind
            .clone()
            .unwrap_or_else(|| panic!("package `{dir_name}` missing legacy_kind"));
        let tpl = pkg
            .manifest
            .legacy_template
            .clone()
            .unwrap_or_else(|| panic!("package `{dir_name}` missing legacy_template"));
        assert!(
            seen_pairs.insert((kind.clone(), tpl.clone())),
            "duplicate (legacy_kind, legacy_template) pair ({kind}, {tpl})"
        );

        // Pack to .soraw, validate archive, and install cleanly
        let archive_path = archives_dir.join(format!("{dir_name}.soraw"));
        let summary = pack_package_dir(dir, &archive_path)
            .unwrap_or_else(|err| panic!("failed to pack `{dir_name}`: {err}"));
        assert_eq!(summary.id, pkg.manifest.id);
        assert_eq!(summary.blake3_hex, pkg.blake3_hex);

        let from_archive = validate_package_path(&archive_path)
            .unwrap_or_else(|err| panic!("packed archive `{dir_name}.soraw` failed validation: {err}"));
        assert_eq!(from_archive.blake3_hex, pkg.blake3_hex);

        let installed = install_package(&archive_path, &install_dir, false)
            .unwrap_or_else(|err| panic!("failed to install `{dir_name}.soraw`: {err}"));
        assert_eq!(installed.package.id, pkg.manifest.id);
        assert!(!installed.replaced_existing);
    }

    assert_eq!(
        seen_pairs, expected_pairs,
        "built-in packages must cover every single one of the 31 legacy (kind, template) pairs uniquely"
    );

    let scanned = scan_installed_packages(&install_dir);
    assert_eq!(scanned.len(), 31);

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn adversarial_rejects_zip_slip_archive() {
    let raw_zip = build_raw_zip(&[
        ("../evil.txt", b"pwned", false),
        ("manifest.toml", b"[package]\nid = \"evil\"\n", false),
    ]);

    let err = read_zip_archive(&raw_zip).expect_err("zip-slip path must be rejected");
    assert!(
        matches!(err, WidgetPkgError::SecurityViolation(_)),
        "expected SecurityViolation for zip-slip, got: {err:?}"
    );

    let tmp_path = std::env::temp_dir().join(format!("zip-slip-{}.soraw", uuid::Uuid::new_v4()));
    fs::write(&tmp_path, &raw_zip).unwrap();
    let load_err = load_package_from_archive(&tmp_path).expect_err("archive loader must reject zip-slip");
    assert!(matches!(load_err, WidgetPkgError::SecurityViolation(_)));
    let _ = fs::remove_file(&tmp_path);
}

#[test]
fn adversarial_rejects_undeclared_permission() {
    let mut pkg = validate_package_path(&assets_widgets_dir().join("clock-modern-card")).unwrap();
    assert!(pkg.manifest.permissions.is_empty());

    pkg.bindings.push(WidgetBinding {
        target_layer: "time_hm".into(),
        property: "opacity".into(),
        expr: "clamp(audio.energy, 0.2, 1.0)".into(),
    });

    let err = validate_package(&pkg).expect_err("undeclared audio.energy binding must fail");
    let msg = err.to_string();
    assert!(
        matches!(err, WidgetPkgError::ValidationFailed(_)) && msg.contains("audio"),
        "expected ValidationFailed mentioning audio permission, got: {msg}"
    );
}

#[test]
fn adversarial_rejects_excessive_layer_tree_depth() {
    let mut pkg = validate_package_path(&assets_widgets_dir().join("clock-modern-card")).unwrap();

    // Build a chain whose leaf sits at depth MAX_LAYER_DEPTH + 1 (depth 9)
    let mut chain = LayerNode {
        id: "deep_leaf".into(),
        kind: LayerKind::Group,
        ..Default::default()
    };
    for level in (2..=MAX_LAYER_DEPTH).rev() {
        chain = LayerNode {
            id: format!("deep_node_{level}"),
            kind: LayerKind::Group,
            children: vec![chain],
            ..Default::default()
        };
    }
    pkg.layout.children.push(chain);

    let err = validate_package(&pkg).expect_err("layer depth > 8 must fail");
    let msg = err.to_string();
    assert!(
        matches!(err, WidgetPkgError::ValidationFailed(_)) && msg.contains("maximum nesting depth"),
        "expected maximum nesting depth error, got: {msg}"
    );
}

#[test]
fn adversarial_rejects_invalid_expression_syntax_and_disallowed_calls() {
    let mut pkg = validate_package_path(&assets_widgets_dir().join("clock-modern-card")).unwrap();
    pkg.bindings.push(WidgetBinding {
        target_layer: "time_hm".into(),
        property: "text".into(),
        expr: "eval('rm -rf /') + (((".into(),
    });

    let err = validate_package(&pkg).expect_err("invalid expression syntax must fail");
    let msg = err.to_string();
    assert!(
        matches!(err, WidgetPkgError::ValidationFailed(_)) && msg.contains("invalid expression"),
        "expected invalid expression error, got: {msg}"
    );
}

#[test]
fn adversarial_rejects_corrupt_json_and_corrupt_toml() {
    let good_dir = assets_widgets_dir().join("clock-modern-card");
    let read_file = |name: &str| fs::read(good_dir.join(name)).unwrap();

    let mut base_files = BTreeMap::new();
    for name in [
        "manifest.toml",
        "style.toml",
        "layout.json",
        "properties.json",
        "bindings.json",
        "animations.json",
    ] {
        base_files.insert(name.to_string(), read_file(name));
    }

    // Corrupt layout.json
    let mut bad_json = base_files.clone();
    bad_json.insert("layout.json".into(), b"{ not valid json".to_vec());
    let json_err = load_package_from_files(&bad_json, None, false)
        .expect_err("corrupt layout.json must fail");
    assert!(
        matches!(json_err, WidgetPkgError::Json { ref file, .. } if file == "layout.json"),
        "expected Json error for layout.json, got: {json_err:?}"
    );

    // Corrupt manifest.toml
    let mut bad_toml = base_files;
    bad_toml.insert("manifest.toml".into(), b"[package\nid = \"unclosed".to_vec());
    let toml_err = load_package_from_files(&bad_toml, None, false)
        .expect_err("corrupt manifest.toml must fail");
    assert!(
        matches!(toml_err, WidgetPkgError::Toml { ref file, .. } if file == "manifest.toml"),
        "expected Toml error for manifest.toml, got: {toml_err:?}"
    );
}

#[test]
fn adversarial_rejects_oversized_uncompressed_zip_bomb() {
    // 9 MiB of zeros compresses to ~9 KiB with Deflate, easily under the 4 MiB compressed cap
    // while exceeding MAX_ARCHIVE_UNCOMPRESSED_BYTES (8 MiB).
    let bomb_payload = vec![0u8; MAX_ARCHIVE_UNCOMPRESSED_BYTES + 1024 * 1024];
    let raw_zip = build_raw_zip(&[("bomb.bin", &bomb_payload, true)]);
    assert!(
        raw_zip.len() < 64 * 1024,
        "zip bomb should compress to a tiny archive"
    );

    let err = read_zip_archive(&raw_zip).expect_err("zip bomb must be rejected");
    assert!(
        matches!(err, WidgetPkgError::SecurityViolation(_)),
        "expected SecurityViolation for zip bomb, got: {err:?}"
    );
}
