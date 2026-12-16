use std::collections::BTreeMap;
use std::fs::{self, FileTimes, OpenOptions};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rwe_core::*;
use serde_json::json;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rwe-core-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_wallpaper(id: &str, title: &str, kind: WallpaperKind, created_at: &str) -> Wallpaper {
    Wallpaper {
        id: id.to_string(),
        title: title.to_string(),
        kind,
        source_path: format!(r"C:\Wallpapers\{id}"),
        entry_file: format!(r"C:\Wallpapers\{id}\entry.mp4"),
        preview_path: None,
        thumbnail_cache_key: None,
        width: 1920,
        height: 1080,
        fps: Some(60.0),
        duration_ms: Some(12_000),
        file_size_bytes: 1_024,
        has_audio: kind == WallpaperKind::Video,
        supports_audio_fft: kind == WallpaperKind::WgslShader,
        is_favorite: false,
        import_source: ImportSource::LocalFile,
        compat_status: CompatStatus::Supported,
        compat_note: None,
        we_workshop_id: None,
        is_missing: false,
        tags: Vec::new(),
        created_at: created_at.to_string(),
        updated_at: created_at.to_string(),
        last_used_at: None,
    }
}

// ============================================================================
// 1. SQLite CRUD, Foreign Key Cascades, Filters & Sorting
// ============================================================================

#[test]
fn db_full_crud_and_fk_cascades() {
    let mut db = LibraryDb::open_in_memory().expect("open in-memory db");

    let mut wp1 = make_wallpaper(
        "wp-1",
        "Obsidian Neon City",
        WallpaperKind::Video,
        "2026-12-01T10:00:00Z",
    );
    wp1.tags = vec!["Cyberpunk".into(), "Dark".into(), "Dark".into()];
    wp1.file_size_bytes = 5_000_000;
    db.upsert_wallpaper(&wp1).expect("insert wp1");

    let loaded = db.get_wallpaper("wp-1").unwrap().expect("wp1 exists");
    assert_eq!(loaded.title, "Obsidian Neon City");
    assert_eq!(loaded.tags, vec!["Cyberpunk", "Dark"]);
    assert!(db.get_wallpaper_by_source_path(&wp1.source_path).unwrap().is_some());

    // Properties CRUD & reset
    let props = vec![
        WallpaperProperty {
            wallpaper_id: "wp-1".into(),
            prop_key: "speed".into(),
            prop_type: PropertyType::Slider,
            label: "Speed".into(),
            sort_order: 2,
            default_value: json!(1.0),
            constraints: json!({"min": 0.1, "max": 3.0}),
            current_value: json!(1.0),
            updated_at: "2026-12-01T10:00:00Z".into(),
        },
        WallpaperProperty {
            wallpaper_id: "wp-1".into(),
            prop_key: "tint".into(),
            prop_type: PropertyType::Color,
            label: "Tint".into(),
            sort_order: 1,
            default_value: json!([0.1, 0.8, 0.7]),
            constraints: json!({}),
            current_value: json!([0.1, 0.8, 0.7]),
            updated_at: "2026-12-01T10:00:00Z".into(),
        },
    ];
    db.replace_wallpaper_properties("wp-1", &props).unwrap();
    let got_props = db.get_wallpaper_properties("wp-1").unwrap();
    assert_eq!(got_props.len(), 2);
    // Ordered by sort_order ASC
    assert_eq!(got_props[0].prop_key, "tint");
    assert_eq!(got_props[1].prop_key, "speed");

    assert!(db.update_property_value("wp-1", "speed", &json!(2.5)).unwrap());
    let updated_props = db.get_wallpaper_properties("wp-1").unwrap();
    assert_eq!(updated_props[1].current_value, json!(2.5));

    assert_eq!(db.reset_wallpaper_properties("wp-1").unwrap(), 2);
    let reset_props = db.get_wallpaper_properties("wp-1").unwrap();
    assert_eq!(reset_props[1].current_value, json!(1.0));

    // Playback overrides CRUD with clamping
    let mut ov = PlaybackOverride::default_for("wp-1");
    ov.alignment = Alignment::Contain;
    ov.playback_rate = 9.9; // clamped to 2.0
    ov.volume = 150; // clamped to 100
    ov.brightness = 0.01; // clamped to 0.2
    db.upsert_playback_override(&ov).unwrap();
    let loaded_ov = db.get_playback_override("wp-1").unwrap().unwrap();
    assert_eq!(loaded_ov.alignment, Alignment::Contain);
    assert!((loaded_ov.playback_rate - 2.0).abs() < 1e-6);
    assert_eq!(loaded_ov.volume, 100);
    assert!((loaded_ov.brightness - 0.2).abs() < 1e-6);

    // Playlists & entries
    let mut wp2 = make_wallpaper(
        "wp-2",
        "Quiet Forest",
        WallpaperKind::StaticImage,
        "2026-12-02T10:00:00Z",
    );
    wp2.tags = vec!["Nature".into(), "Dark".into()];
    db.upsert_wallpaper(&wp2).unwrap();

    let mut playlist = Playlist {
        id: "pl-1".into(),
        name: "Daily Rotation".into(),
        trigger_mode: PlaylistTriggerMode::TimeOfDay,
        interval_seconds: 600,
        order_mode: PlaylistOrderMode::Sequential,
        transition_mode: TransitionMode::Fade,
        transition_ms: 500,
        pause_timer_on_fullscreen: true,
        update_windows_accent: true,
        entries: vec![
            PlaylistEntry {
                playlist_id: "pl-1".into(),
                sort_index: 0,
                wallpaper_id: "wp-1".into(),
                schedule_time_hhmm: Some("08:30".into()),
            },
            PlaylistEntry {
                playlist_id: "pl-1".into(),
                sort_index: 1,
                wallpaper_id: "wp-2".into(),
                schedule_time_hhmm: Some("21:00".into()),
            },
        ],
        created_at: "2026-12-01T10:00:00Z".into(),
        updated_at: "2026-12-01T10:00:00Z".into(),
    };
    db.upsert_playlist(&playlist).unwrap();
    let loaded_pl = db.get_playlist_by_name("daily rotation").unwrap().unwrap();
    assert_eq!(loaded_pl.entries.len(), 2);
    assert_eq!(loaded_pl.entries[0].schedule_time_hhmm.as_deref(), Some("08:30"));

    // Display profile CRUD
    let mut assignments = BTreeMap::new();
    assignments.insert(
        "MON-1".into(),
        MonitorAssignment {
            monitor_key: "MON-1".into(),
            wallpaper_id: Some("wp-1".into()),
            playlist_id: None,
            muted: false,
        },
    );
    let profile = DisplayProfile {
        id: "prof-1".into(),
        name: "Dual Gaming".into(),
        layout_mode: LayoutMode::PerDisplay,
        assignments,
        created_at: "2026-12-01T10:00:00Z".into(),
        updated_at: "2026-12-01T10:00:00Z".into(),
    };
    db.upsert_display_profile(&profile).unwrap();
    assert_eq!(db.list_display_profiles().unwrap().len(), 1);

    // App rule CRUD (including normalization + validation)
    let bad_rule = AppRule {
        id: "rule-bad".into(),
        process_name: "obs64.exe".into(),
        condition: AppRuleCondition::Running,
        action: PauseAction::LoadProfile,
        target_profile_id: None,
        enabled: true,
        created_at: "2026-12-01T10:00:00Z".into(),
        updated_at: "2026-12-01T10:00:00Z".into(),
    };
    assert!(db.upsert_app_rule(&bad_rule).is_err());

    let rule = AppRule {
        id: "rule-1".into(),
        process_name: "  CS2.EXE  ".into(),
        condition: AppRuleCondition::Fullscreen,
        action: PauseAction::StopFreeMemory,
        target_profile_id: None,
        enabled: true,
        created_at: "2026-12-01T10:00:00Z".into(),
        updated_at: "2026-12-01T10:00:00Z".into(),
    };
    db.upsert_app_rule(&rule).unwrap();
    let loaded_rule = db.get_app_rule("rule-1").unwrap().unwrap();
    assert_eq!(loaded_rule.process_name, "cs2.exe");
    assert_eq!(db.list_enabled_app_rules().unwrap().len(), 1);

    // Hotkeys CRUD + duplicate combo constraint
    let hk1 = HotkeyBinding {
        id: "hk-1".into(),
        action: HotkeyAction::TogglePause,
        modifiers_mask: 0x0003,
        virtual_key: 0x50,
        target_id: None,
        enabled: true,
        created_at: "2026-12-01T10:00:00Z".into(),
        updated_at: "2026-12-01T10:00:00Z".into(),
    };
    db.upsert_hotkey(&hk1).unwrap();
    let hk_dup = HotkeyBinding {
        id: "hk-2".into(),
        action: HotkeyAction::ToggleMute,
        ..hk1.clone()
    };
    assert!(db.upsert_hotkey(&hk_dup).is_err());
    assert_eq!(db.list_hotkeys().unwrap().len(), 1);

    // Tag aggregation
    let all_tags = db.list_all_tags().unwrap();
    assert_eq!(all_tags[0], ("Dark".to_string(), 2));

    // FK CASCADE check: deleting wp-1 removes its tags, properties, overrides, and playlist entry!
    assert!(db.delete_wallpaper("wp-1").unwrap());
    assert!(db.get_wallpaper("wp-1").unwrap().is_none());
    assert!(db.get_wallpaper_tags("wp-1").unwrap().is_empty());
    assert!(db.get_wallpaper_properties("wp-1").unwrap().is_empty());
    assert!(db.get_playback_override("wp-1").unwrap().is_none());
    let pl_after = db.get_playlist("pl-1").unwrap().unwrap();
    assert_eq!(pl_after.entries.len(), 1);
    assert_eq!(pl_after.entries[0].wallpaper_id, "wp-2");

    // Reordering / clearing playlist entries
    playlist.entries = vec![];
    db.set_playlist_entries("pl-1", &playlist.entries).unwrap();
    assert!(db.get_playlist("pl-1").unwrap().unwrap().entries.is_empty());
    assert!(db.delete_playlist("pl-1").unwrap());
    assert!(db.delete_app_rule("rule-1").unwrap());
    assert!(db.delete_hotkey("hk-1").unwrap());
    assert!(db.delete_display_profile("prof-1").unwrap());
}

#[test]
fn db_library_filter_and_sort_queries() {
    let mut db = LibraryDb::open_in_memory().unwrap();

    let mut a = make_wallpaper("a", "Alpha Shader", WallpaperKind::WgslShader, "2026-12-01T00:00:00Z");
    a.tags = vec!["neon".into(), "100%_pure".into()];
    a.file_size_bytes = 500;
    a.is_favorite = true;
    a.last_used_at = Some("2026-12-10T00:00:00Z".into());

    let mut b = make_wallpaper("b", "Beta Video", WallpaperKind::Video, "2026-12-05T00:00:00Z");
    b.tags = vec!["cinema".into()];
    b.file_size_bytes = 9_000;
    b.last_used_at = Some("2026-12-11T00:00:00Z".into());

    let mut c = make_wallpaper("c", "Gamma Web", WallpaperKind::StaticImage, "2026-12-03T00:00:00Z");
    c.compat_status = CompatStatus::Unsupported;
    c.compat_note = Some("Web excluded".into());

    db.upsert_wallpaper(&a).unwrap();
    db.upsert_wallpaper(&b).unwrap();
    db.upsert_wallpaper(&c).unwrap();

    // Default excludes unsupported and sorts by RecentlyUsed
    let res = db.list_wallpapers(&LibraryQuery::default()).unwrap();
    assert_eq!(res.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), vec!["b", "a"]);

    // Include unsupported + TitleAsc
    let res_all = db
        .list_wallpapers(&LibraryQuery {
            include_unsupported: true,
            sort_by: WallpaperSortBy::TitleAsc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_all.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);

    // Favorites only
    let res_fav = db
        .list_wallpapers(&LibraryQuery {
            favorites_only: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_fav.len(), 1);
    assert_eq!(res_fav[0].id, "a");

    // Search matching tag with LIKE wildcard characters escaped
    let res_like = db
        .list_wallpapers(&LibraryQuery {
            search: Some("100%_pure".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_like.len(), 1);
    assert_eq!(res_like[0].id, "a");

    // Kind + FileSizeDesc
    let res_kind = db
        .list_wallpapers(&LibraryQuery {
            kind: Some(WallpaperKind::Video),
            sort_by: WallpaperSortBy::FileSizeDesc,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_kind.len(), 1);
    assert_eq!(res_kind[0].id, "b");

    // Tag facet filter (case-insensitive)
    let res_tag = db
        .list_wallpapers(&LibraryQuery {
            tag: Some("NEON".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(res_tag.len(), 1);
    assert_eq!(res_tag[0].id, "a");
}

// ============================================================================
// 2. Atomic Config & AppPaths
// ============================================================================

#[test]
fn config_atomic_save_reload_and_paths() {
    let tmp = TempDir::new("config");
    let paths = AppPaths::from_base_dir(tmp.path());
    paths.ensure_dirs().unwrap();
    assert!(paths.thumbs_dir().is_dir());
    assert!(paths.logs_dir().is_dir());
    assert!(paths.library_media_dir().is_dir());

    // Missing file returns default config
    let default_cfg = load_config(&paths.settings_path()).unwrap();
    assert_eq!(default_cfg.schema_version, 2);
    assert_eq!(default_cfg.performance.fps_cap, 30);
    assert_eq!(default_cfg.settings.thumbnail_cache_max_mb, 256);

    // Mutate and save atomically twice to test atomic replacement
    let mut cfg = default_cfg;
    cfg.settings.autostart_enabled = true;
    cfg.settings.ui_theme = ThemeMode::Light;
    cfg.settings.gpu_preference = GpuPreference::HighPerformance;
    for i in 0..12 {
        cfg.settings.record_recent_wallpaper(&format!("wp-{i}"));
    }
    assert_eq!(cfg.settings.recent_wallpaper_ids.len(), 8);
    assert_eq!(cfg.settings.recent_wallpaper_ids[0], "wp-11");

    cfg.performance.fps_cap = 999; // gets clamped to 144
    cfg.performance.msaa_samples = 8; // invalid -> clamped to 1
    cfg.layout_mode = LayoutMode::Span;
    cfg.assignments.insert(
        "DISPLAY1".into(),
        MonitorAssignment {
            monitor_key: "DISPLAY1".into(),
            wallpaper_id: Some("wp-11".into()),
            playlist_id: None,
            muted: true,
        },
    );

    save_config_atomic(&paths.settings_path(), &cfg).unwrap();
    cfg.performance.fps_cap = 60;
    save_config_atomic(&paths.settings_path(), &cfg).unwrap();

    let reloaded = load_config(&paths.settings_path()).unwrap();
    assert!(reloaded.settings.autostart_enabled);
    assert_eq!(reloaded.settings.ui_theme, ThemeMode::Light);
    assert_eq!(reloaded.performance.fps_cap, 60);
    assert_eq!(reloaded.performance.msaa_samples, 1);
    assert_eq!(reloaded.layout_mode, LayoutMode::Span);
    assert_eq!(
        reloaded.assignments["DISPLAY1"].wallpaper_id.as_deref(),
        Some("wp-11")
    );

    // Verify no stale .tmp files remain
    let leftover_tmps: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "tmp")
        })
        .collect();
    assert!(leftover_tmps.is_empty());
}

// ============================================================================
// 3. Clean-Room Wallpaper Engine project.json Importer & Media Classifier
// ============================================================================

#[test]
fn classify_media_extensions_and_local_import() {
    let tmp = TempDir::new("media");
    for (name, expected) in [
        ("clip.mp4", Some(WallpaperKind::Video)),
        ("clip.WEBM", Some(WallpaperKind::Video)),
        ("clip.mkv", Some(WallpaperKind::Video)),
        ("clip.mov", Some(WallpaperKind::Video)),
        ("clip.avi", Some(WallpaperKind::Video)),
        ("clip.wmv", Some(WallpaperKind::Video)),
        ("loop.gif", Some(WallpaperKind::AnimatedImage)),
        ("loop.webp", Some(WallpaperKind::AnimatedImage)),
        ("still.png", Some(WallpaperKind::StaticImage)),
        ("still.jpg", Some(WallpaperKind::StaticImage)),
        ("still.jpeg", Some(WallpaperKind::StaticImage)),
        ("still.bmp", Some(WallpaperKind::StaticImage)),
        ("custom.wgsl", Some(WallpaperKind::WgslShader)),
        ("malware.exe", None),
        ("notes.txt", None),
    ] {
        assert_eq!(classify_media_extension(Path::new(name)), expected, "case {name}");
    }

    let mp4_path = tmp.path().join("ocean_loop.mp4");
    fs::write(&mp4_path, b"fake-mp4-bytes").unwrap();
    let item = import_local_file(&mp4_path).unwrap();
    assert_eq!(item.wallpaper.title, "ocean_loop");
    assert_eq!(item.wallpaper.kind, WallpaperKind::Video);
    assert_eq!(item.wallpaper.compat_status, CompatStatus::Supported);
    assert_eq!(item.wallpaper.file_size_bytes, 14);
    assert!(item.wallpaper.has_audio);

    let exe_path = tmp.path().join("bad.exe");
    fs::write(&exe_path, b"MZ").unwrap();
    assert!(matches!(
        import_local_file(&exe_path),
        Err(CoreError::UnsupportedMedia(_))
    ));
}

#[test]
fn project_json_video_wgsl_pkg_web_exe_and_properties() {
    let tmp = TempDir::new("project-json");

    // 1. Video project.json with UTF-8 BOM, schemecolor, and full property types
    let vid_dir = tmp.path().join("video_proj");
    fs::create_dir_all(&vid_dir).unwrap();
    fs::write(vid_dir.join("loop.mp4"), b"video-data").unwrap();
    fs::write(vid_dir.join("preview.jpg"), b"jpg-data").unwrap();
    fs::write(
        vid_dir.join("project.json"),
        "\u{feff}{
            \"title\": \"Neon Rain\",
            \"type\": \"video\",
            \"file\": \"loop.mp4\",
            \"preview\": \"preview.jpg\",
            \"workshopid\": 2847192045,
            \"tags\": [\"Cyberpunk\", \"Rain\"],
            \"general\": {
                \"supportsaudioprocessing\": true,
                \"properties\": {
                    \"schemecolor\": { \"order\": 0, \"text\": \"Scheme\", \"type\": \"color\", \"value\": \"0.2 0.6 0.9\" },
                    \"glow_color\": { \"order\": 2, \"text\": \"<b>Glow</b> Color\", \"type\": \"color\", \"value\": \"0.1 0.9 0.8\" },
                    \"speed\": { \"order\": 1, \"text\": \"Playback Speed\", \"type\": \"slider\", \"value\": 1.25, \"min\": 0.25, \"max\": 2.0, \"precision\": 2 },
                    \"show_hud\": { \"order\": 3, \"text\": \"Show HUD\", \"type\": \"bool\", \"value\": true },
                    \"mode\": { \"order\": 4, \"text\": \"Mode\", \"type\": \"combo\", \"value\": \"night\", \"options\": [{\"label\":\"Night\",\"value\":\"night\"},{\"label\":\"Day\",\"value\":\"day\"}] },
                    \"caption\": { \"order\": 5, \"text\": \"Caption\", \"type\": \"textinput\", \"value\": \"Studio\" },
                    \"custom_img\": { \"order\": 6, \"text\": \"Overlay\", \"type\": \"file\", \"value\": \"\" },
                    \"header_only\": { \"order\": 7, \"text\": \"Decorative Divider\", \"type\": \"text\" }
                }
            }
        }",
    )
    .unwrap();

    let imported = import_project_folder(&vid_dir).unwrap();
    assert_eq!(imported.wallpaper.title, "Neon Rain");
    assert_eq!(imported.wallpaper.kind, WallpaperKind::Video);
    assert_eq!(imported.wallpaper.compat_status, CompatStatus::Supported);
    assert_eq!(imported.wallpaper.we_workshop_id.as_deref(), Some("2847192045"));
    assert!(imported.wallpaper.preview_path.is_some());
    assert!(imported.wallpaper.supports_audio_fft);
    assert_eq!(imported.wallpaper.tags, vec!["Cyberpunk", "Rain"]);
    assert!((imported.playback_override.scheme_color_rgb[0] - 0.2).abs() < 1e-5);
    assert!((imported.playback_override.scheme_color_rgb[1] - 0.6).abs() < 1e-5);
    assert!((imported.playback_override.scheme_color_rgb[2] - 0.9).abs() < 1e-5);

    // schemecolor mapped to playback_override, header_only skipped -> 6 interactive properties sorted by order
    assert_eq!(imported.properties.len(), 6);
    assert_eq!(imported.properties[0].prop_key, "speed");
    assert_eq!(imported.properties[0].prop_type, PropertyType::Slider);
    assert_eq!(imported.properties[0].constraints["step"], json!(0.01));
    assert_eq!(imported.properties[1].prop_key, "glow_color");
    assert_eq!(imported.properties[1].label, "Glow Color");
    assert_eq!(imported.properties[1].prop_type, PropertyType::Color);
    assert_eq!(imported.properties[2].prop_type, PropertyType::Bool);
    assert_eq!(imported.properties[3].prop_type, PropertyType::Combo);
    assert_eq!(imported.properties[3].constraints["options"].as_array().unwrap().len(), 2);
    assert_eq!(imported.properties[4].prop_type, PropertyType::Text);
    assert_eq!(imported.properties[5].prop_type, PropertyType::File);

    // 2. Scene with WGSL -> Supported
    let wgsl_dir = tmp.path().join("scene_wgsl");
    fs::create_dir_all(&wgsl_dir).unwrap();
    fs::write(wgsl_dir.join("shader.wgsl"), "// wgsl").unwrap();
    fs::write(
        wgsl_dir.join("project.json"),
        r#"{"title":"Open Shader","type":"scene","file":"shader.wgsl"}"#,
    )
    .unwrap();
    let wgsl_item = import_project_folder(&wgsl_dir).unwrap();
    assert_eq!(wgsl_item.wallpaper.kind, WallpaperKind::WgslShader);
    assert_eq!(wgsl_item.wallpaper.compat_status, CompatStatus::Supported);

    // 3. Scene with compiled .pkg -> Unsupported
    let pkg_dir = tmp.path().join("scene_pkg");
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(pkg_dir.join("scene.pkg"), b"PKGV").unwrap();
    fs::write(
        pkg_dir.join("project.json"),
        r#"{"title":"Compiled Scene","type":"scene","file":"scene.pkg"}"#,
    )
    .unwrap();
    let pkg_item = import_project_folder(&pkg_dir).unwrap();
    assert_eq!(pkg_item.wallpaper.compat_status, CompatStatus::Unsupported);
    assert!(pkg_item.wallpaper.compat_note.as_deref().unwrap().contains(".pkg"));

    // 4. Web wallpaper -> Unsupported
    let web_dir = tmp.path().join("web_proj");
    fs::create_dir_all(&web_dir).unwrap();
    fs::write(web_dir.join("index.html"), "<html></html>").unwrap();
    fs::write(
        web_dir.join("project.json"),
        r#"{"title":"Clock Web","type":"web","file":"index.html"}"#,
    )
    .unwrap();
    let web_item = import_project_folder(&web_dir).unwrap();
    assert_eq!(web_item.wallpaper.compat_status, CompatStatus::Unsupported);
    assert!(web_item.wallpaper.compat_note.as_deref().unwrap().contains("Chromium"));

    // 5. Application (.exe) -> Hard rejected Unsupported
    let exe_dir = tmp.path().join("app_proj");
    fs::create_dir_all(&exe_dir).unwrap();
    fs::write(exe_dir.join("app.exe"), b"MZ").unwrap();
    fs::write(
        exe_dir.join("project.json"),
        r#"{"title":"Untrusted App","type":"application","file":"app.exe"}"#,
    )
    .unwrap();
    let exe_item = import_project_folder(&exe_dir).unwrap();
    assert_eq!(exe_item.wallpaper.compat_status, CompatStatus::Unsupported);
    assert!(exe_item.wallpaper.compat_note.as_deref().unwrap().contains("blocked for security"));

    // 6. Path traversal rejection
    let bad_dir = tmp.path().join("escape_proj");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(
        bad_dir.join("project.json"),
        r#"{"title":"Escape","type":"video","file":"../secret.mp4"}"#,
    )
    .unwrap();
    assert!(matches!(
        import_project_folder(&bad_dir),
        Err(CoreError::InvalidInput(_))
    ));

    // 7. Oversized project.json (> 2 MiB) rejected before reading
    let big_dir = tmp.path().join("big_proj");
    fs::create_dir_all(&big_dir).unwrap();
    let big_bytes = vec![b' '; (MAX_PROJECT_JSON_BYTES as usize) + 128];
    fs::write(big_dir.join("project.json"), &big_bytes).unwrap();
    assert!(matches!(
        import_project_folder(&big_dir),
        Err(CoreError::ProjectJsonTooLarge { .. })
    ));

    // 8. Directory batch scan collects valid subprojects
    let scanned = scan_import_path(tmp.path()).unwrap();
    // video_proj, scene_wgsl, scene_pkg, web_proj, app_proj (bad_dir and big_dir fail cleanly and are skipped)
    assert_eq!(scanned.len(), 5);
}

// ============================================================================
// 4. blake3 Disk LRU Thumbnail Cache
// ============================================================================

#[test]
fn thumb_cache_keying_and_lru_eviction() {
    let k1 = ThumbCache::compute_key(r"C:\a.mp4", 1_700_000_000, 100);
    let k2 = ThumbCache::compute_key(r"C:\a.mp4", 1_700_000_001, 100);
    let k3 = ThumbCache::compute_key(r"C:\a.mp4", 1_700_000_000, 101);
    assert_eq!(k1.len(), 64);
    assert_ne!(k1, k2);
    assert_ne!(k1, k3);

    let tmp = TempDir::new("thumbs");
    // Budget = 1000 bytes -> eviction target is 90% = 900 bytes
    let cache = ThumbCache::new(tmp.path(), 1000);

    // Reject path-traversal keys
    assert!(cache.path_for_key("../escape", "webp").is_err());

    let keys: Vec<String> = (0..4)
        .map(|i| ThumbCache::compute_key(&format!("file-{i}"), i as i64, 400))
        .collect();

    let base_time = SystemTime::now() - Duration::from_secs(600);
    for (idx, key) in keys.iter().enumerate() {
        let p = cache.put_atomic(key, "webp", &vec![idx as u8; 400]).unwrap();
        let ts = base_time + Duration::from_secs((idx as u64) * 60);
        let f = OpenOptions::new().write(true).open(&p).unwrap();
        f.set_times(FileTimes::new().set_modified(ts)).unwrap();
    }
    assert_eq!(cache.total_bytes().unwrap(), 1600);

    // Touch key[0] so it becomes the MOST recently used; key[1] and key[2] are now oldest!
    assert!(cache.get(&keys[0], "webp").unwrap().is_some());

    let stats = cache.evict_to_budget().unwrap();
    assert_eq!(stats.files_removed, 2);
    assert_eq!(stats.bytes_freed, 800);
    assert_eq!(stats.bytes_remaining, 800);
    assert!(stats.bytes_remaining <= 900);

    // key[0] (touched) and key[3] (newest) survived; key[1] and key[2] were evicted!
    assert!(cache.get(&keys[0], "webp").unwrap().is_some());
    assert!(cache.get(&keys[3], "webp").unwrap().is_some());
    assert!(cache.get(&keys[1], "webp").unwrap().is_none());
    assert!(cache.get(&keys[2], "webp").unwrap().is_none());

    let cleared = cache.clear().unwrap();
    assert_eq!(cleared.files_removed, 2);
    assert_eq!(cleared.bytes_remaining, 0);
}

// ============================================================================
// 5. Named Pipe IPC Framing & Validation
// ============================================================================

#[test]
fn ipc_framing_round_trip_and_safety_guards() {
    assert_eq!(PIPE_NAME, r"\\.\pipe\sora-aura-v1");
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(MAX_IPC_PAYLOAD, 1_048_576);

    let req = IpcEnvelope::new(
        42,
        IpcRequest::ApplyWallpaper {
            target: MonitorTarget::Monitor("DISPLAY#DEL01".into()),
            wallpaper_id: "00000000-0000-4000-8000-000000000001".into(),
            layout_mode: Some(LayoutMode::PerDisplay),
        },
    );

    let mut wire = Vec::new();
    write_frame(&mut wire, &req).unwrap();

    let mut reader = Cursor::new(&wire);
    let decoded_req: IpcEnvelope<IpcRequest> = read_frame(&mut reader).unwrap();
    assert_eq!(decoded_req, req);

    // Response round-trip
    let resp = IpcEnvelope::new(
        42,
        IpcResponse::Telemetry(DaemonTelemetry {
            daemon_pid: 1234,
            uptime_secs: 600,
            private_ram_bytes: 16 * 1024 * 1024,
            vram_bytes: 20 * 1024 * 1024,
            gpu_percent: 1.5,
            cpu_percent: 0.4,
            global_paused: false,
            global_muted: false,
            attach_strategy: "win11_raised_desktop_progman_child".into(),
            monitors: vec![MonitorTelemetry {
                monitor_key: "DISPLAY#DEL01".into(),
                friendly_name: "Dell U2723QE".into(),
                wallpaper_id: Some("wp-1".into()),
                wallpaper_title: Some("Obsidian Waves".into()),
                backend_label: "wgpu DX12".into(),
                state: MonitorRuntimeState::Active,
                pause_reason: PauseReason::None,
                triggering_process: None,
                fps: 30.0,
                muted: false,
                last_error: None,
            }],
            ..Default::default()
        }),
    );
    let mut resp_wire = Vec::new();
    write_frame(&mut resp_wire, &resp).unwrap();
    let decoded_resp: IpcEnvelope<IpcResponse> = read_frame(&mut Cursor::new(&resp_wire)).unwrap();
    assert_eq!(decoded_resp, resp);

    // Oversized length header rejected immediately before allocating
    let oversized_len = ((MAX_IPC_PAYLOAD + 1) as u32).to_le_bytes();
    let mut bad_reader = Cursor::new(&oversized_len);
    let err = read_frame::<_, IpcRequest>(&mut bad_reader).unwrap_err();
    assert!(matches!(err, CoreError::PayloadTooLarge { .. }));

    // Oversized outbound payload rejected on write
    let giant = IpcEnvelope::new(
        99,
        IpcRequest::SaveDisplayProfile {
            name: "x".repeat(MAX_IPC_PAYLOAD + 64),
        },
    );
    assert!(matches!(
        write_frame(&mut Vec::new(), &giant),
        Err(CoreError::PayloadTooLarge { .. })
    ));

    // Zero-length frame rejected
    let zero_len = 0u32.to_le_bytes();
    assert!(matches!(
        read_frame::<_, IpcRequest>(&mut Cursor::new(&zero_len)),
        Err(CoreError::EmptyPayload)
    ));

    // Protocol version mismatch rejected
    let wrong_ver = IpcEnvelope {
        protocol_version: 99,
        request_id: 1,
        payload: IpcRequest::Ping,
    };
    let mut bad_ver_wire = Vec::new();
    write_frame(&mut bad_ver_wire, &wrong_ver).unwrap();
    assert!(matches!(
        read_frame::<_, IpcRequest>(&mut Cursor::new(&bad_ver_wire)),
        Err(CoreError::ProtocolMismatch {
            expected: 1,
            actual: 99
        })
    ));
}

// ============================================================================
// 6. Bundled WGSL Shaders & Idempotent Seeding
// ============================================================================

#[test]
fn bundled_shaders_metadata_and_idempotent_db_seed() {
    assert_eq!(BUNDLED_SHADERS.len(), 3);
    for shader in BUNDLED_SHADERS {
        assert!(shader.wgsl_source.contains("struct ShaderUniforms"));
        assert!(shader.wgsl_source.contains("fn vs_main"));
        assert!(shader.wgsl_source.contains("fn fs_main"));
        assert!(shader.wgsl_source.contains("audio_bands: array<vec4<f32>, 4>"));
        assert!(BundledShaderSpec::find(shader.slug).is_some());
    }

    let tmp = TempDir::new("bundled");
    let mut db = LibraryDb::open_in_memory().unwrap();
    let seeded = db.ensure_bundled_wallpapers(tmp.path()).unwrap();
    assert_eq!(seeded.len(), 3);

    for wp in &seeded {
        assert!(Path::new(&wp.entry_file).is_file());
        let props = db.get_wallpaper_properties(&wp.id).unwrap();
        assert_eq!(props.len(), 4);
        assert!(db.get_playback_override(&wp.id).unwrap().is_some());
    }

    // Customize a property and re-seed: user customization must NOT be overwritten
    let first_id = seeded[0].id.clone();
    db.update_property_value(&first_id, "speed", &json!(2.25))
        .unwrap();
    let seeded_again = db.ensure_bundled_wallpapers(tmp.path()).unwrap();
    assert_eq!(seeded_again.len(), 3);
    let props_after = db.get_wallpaper_properties(&first_id).unwrap();
    let speed = props_after.iter().find(|p| p.prop_key == "speed").unwrap();
    assert_eq!(speed.current_value, json!(2.25));
}
