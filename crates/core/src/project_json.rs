use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::{
    CompatStatus, CoreError, CoreResult, ImportSource, PlaybackOverride, PropertyType, Wallpaper,
    WallpaperKind, WallpaperProperty, utc_now_rfc3339,
};

/// Maximum allowed size for a `project.json` file (2 MiB, `architecture.md` §5.3).
pub const MAX_PROJECT_JSON_BYTES: u64 = 2 * 1024 * 1024;

pub const NOTE_UNSUPPORTED_PKG: &str =
    "Proprietary compiled .pkg scene archives are not supported by the Pure-Rust engine";
pub const NOTE_UNSUPPORTED_WEB: &str =
    "HTML/Chromium web wallpapers are excluded to guarantee <20 MB RAM and zero browser runtime";
pub const NOTE_BLOCKED_APPLICATION: &str =
    "Executable (.exe) wallpapers are blocked for security";

/// Complete parsed import bundle ready to persist into `LibraryDb`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedItem {
    pub wallpaper: Wallpaper,
    pub properties: Vec<WallpaperProperty>,
    pub playback_override: PlaybackOverride,
}

/// Classifies a local media or WGSL shader path strictly by file extension.
pub fn classify_media_extension(path: &Path) -> Option<WallpaperKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "webm" | "mkv" | "mov" | "avi" | "wmv" | "m4v" => Some(WallpaperKind::Video),
        "gif" | "webp" => Some(WallpaperKind::AnimatedImage),
        "png" | "jpg" | "jpeg" | "bmp" => Some(WallpaperKind::StaticImage),
        "wgsl" => Some(WallpaperKind::WgslShader),
        _ => None,
    }
}

/// Returns `true` if the path looks like an executable/script blocked for security.
pub fn is_blocked_executable(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe" | "bat" | "cmd" | "ps1" | "scr" | "msi" | "com" | "vbs"
    )
}

/// Parses a Wallpaper Engine space-separated normalized RGB string (`"0.18 0.83 0.75"`) into `[f32; 3]`.
pub fn parse_scheme_color(raw: &str) -> Option<[f32; 3]> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let r: f32 = parts[0].parse().ok()?;
    let g: f32 = parts[1].parse().ok()?;
    let b: f32 = parts[2].parse().ok()?;
    if !r.is_finite() || !g.is_finite() || !b.is_finite() {
        return None;
    }
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
}

/// Imports a standalone local video, animated image, static image, or WGSL shader file.
pub fn import_local_file(path: &Path) -> CoreResult<ImportedItem> {
    if !path.is_file() {
        return Err(CoreError::NotFound(format!(
            "media file does not exist: {}",
            path.display()
        )));
    }
    if is_blocked_executable(path) {
        return Err(CoreError::UnsupportedMedia(
            NOTE_BLOCKED_APPLICATION.to_string(),
        ));
    }

    let kind = classify_media_extension(path).ok_or_else(|| {
        CoreError::UnsupportedMedia(format!(
            "unsupported media extension: {}",
            path.display()
        ))
    })?;

    let canonical = canonical_string(path);
    let file_size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled Wallpaper")
        .to_string();

    let now = utc_now_rfc3339();
    let id = uuid::Uuid::new_v4().to_string();

    let preview_path = match kind {
        WallpaperKind::StaticImage | WallpaperKind::AnimatedImage => Some(canonical.clone()),
        WallpaperKind::Video | WallpaperKind::WgslShader => None,
    };

    let wallpaper = Wallpaper {
        id: id.clone(),
        title,
        kind,
        source_path: canonical.clone(),
        entry_file: canonical,
        preview_path,
        thumbnail_cache_key: None,
        width: 0,
        height: 0,
        fps: None,
        duration_ms: None,
        file_size_bytes,
        has_audio: kind == WallpaperKind::Video,
        supports_audio_fft: kind == WallpaperKind::WgslShader,
        is_favorite: false,
        import_source: ImportSource::LocalFile,
        compat_status: CompatStatus::Supported,
        compat_note: None,
        we_workshop_id: None,
        is_missing: false,
        tags: Vec::new(),
        created_at: now.clone(),
        updated_at: now.clone(),
        last_used_at: None,
    };

    let mut playback_override = PlaybackOverride::default_for(&id);
    playback_override.updated_at = now;

    Ok(ImportedItem {
        wallpaper,
        properties: Vec::new(),
        playback_override,
    })
}

/// Clean-room importer for a Wallpaper Engine folder containing `project.json` (`architecture.md` §5.3).
pub fn import_project_folder(folder: &Path) -> CoreResult<ImportedItem> {
    if !folder.is_dir() {
        return Err(CoreError::NotFound(format!(
            "project folder does not exist: {}",
            folder.display()
        )));
    }

    let project_file = folder.join("project.json");
    if !project_file.is_file() {
        return Err(CoreError::NotFound(format!(
            "project.json not found in {}",
            folder.display()
        )));
    }

    let meta = fs::metadata(&project_file)?;
    if meta.len() > MAX_PROJECT_JSON_BYTES {
        return Err(CoreError::ProjectJsonTooLarge {
            size: meta.len(),
            max: MAX_PROJECT_JSON_BYTES,
        });
    }

    let raw = fs::read_to_string(&project_file)?;
    let trimmed = raw.trim_start_matches('\u{feff}');
    let root: Value = serde_json::from_str(trimmed)?;
    let obj = root.as_object().ok_or_else(|| {
        CoreError::InvalidInput("project.json root must be a JSON object".into())
    })?;

    let fallback_title = folder
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported Wallpaper")
        .to_string();

    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_title);

    let raw_type = obj
        .get("type")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    let rel_file = obj
        .get("file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let entry_path = match rel_file {
        Some(rel) => resolve_safe_child(folder, rel)?,
        None => folder.join("scene.pkg"),
    };

    let preview_path = obj
        .get("preview")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|rel| resolve_safe_child(folder, rel).ok())
        .filter(|p| p.is_file())
        .map(|p| canonical_string(&p));

    let we_workshop_id = obj.get("workshopid").and_then(|v| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });

    let mut tag_set = BTreeSet::new();
    if let Some(arr) = obj.get("tags").and_then(Value::as_array) {
        for t in arr {
            if let Some(s) = t.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                tag_set.insert(s.to_string());
            }
        }
    }

    let entry_ext = entry_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (kind, compat_status, compat_note) = if raw_type == "application"
        || is_blocked_executable(&entry_path)
    {
        (
            WallpaperKind::StaticImage,
            CompatStatus::Unsupported,
            Some(NOTE_BLOCKED_APPLICATION.to_string()),
        )
    } else if raw_type == "web" {
        (
            WallpaperKind::StaticImage,
            CompatStatus::Unsupported,
            Some(NOTE_UNSUPPORTED_WEB.to_string()),
        )
    } else if raw_type == "scene" {
        if entry_ext == "wgsl" {
            (WallpaperKind::WgslShader, CompatStatus::Supported, None)
        } else {
            (
                WallpaperKind::WgslShader,
                CompatStatus::Unsupported,
                Some(NOTE_UNSUPPORTED_PKG.to_string()),
            )
        }
    } else if raw_type == "video" {
        let refined = classify_media_extension(&entry_path).unwrap_or(WallpaperKind::Video);
        (refined, CompatStatus::Supported, None)
    } else if let Some(ext_kind) = classify_media_extension(&entry_path) {
        (ext_kind, CompatStatus::Supported, None)
    } else {
        (
            WallpaperKind::StaticImage,
            CompatStatus::Unsupported,
            Some(format!(
                "Unsupported Wallpaper Engine project type '{raw_type}' / entry '{}'",
                entry_path.display()
            )),
        )
    };

    let now = utc_now_rfc3339();
    let id = uuid::Uuid::new_v4().to_string();

    let mut playback_override = PlaybackOverride::default_for(&id);
    playback_override.updated_at = now.clone();

    let mut properties = Vec::new();
    let mut supports_audio_fft = kind == WallpaperKind::WgslShader;

    if let Some(general) = obj.get("general").and_then(Value::as_object) {
        if general
            .get("supportsaudioprocessing")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            supports_audio_fft = true;
        }

        if let Some(props_map) = general.get("properties").and_then(Value::as_object) {
            parse_we_properties(
                &id,
                props_map,
                &now,
                &mut playback_override,
                &mut properties,
            );
        }
    }

    let entry_exists = entry_path.is_file();
    let file_size_bytes = fs::metadata(&entry_path).map(|m| m.len()).unwrap_or(0);
    let source_path = canonical_string(folder);
    let entry_file = if entry_exists {
        canonical_string(&entry_path)
    } else {
        entry_path.to_string_lossy().into_owned()
    };

    let wallpaper = Wallpaper {
        id,
        title,
        kind,
        source_path,
        entry_file,
        preview_path,
        thumbnail_cache_key: None,
        width: 0,
        height: 0,
        fps: None,
        duration_ms: None,
        file_size_bytes,
        has_audio: kind == WallpaperKind::Video,
        supports_audio_fft,
        is_favorite: false,
        import_source: ImportSource::WeProjectJson,
        compat_status,
        compat_note,
        we_workshop_id,
        is_missing: compat_status == CompatStatus::Supported && !entry_exists,
        tags: tag_set.into_iter().collect(),
        created_at: now.clone(),
        updated_at: now,
        last_used_at: None,
    };

    Ok(ImportedItem {
        wallpaper,
        properties,
        playback_override: playback_override.clamped(),
    })
}

/// Scans a single file, a single `project.json` folder, or a directory containing media/projects.
pub fn scan_import_path(path: &Path) -> CoreResult<Vec<ImportedItem>> {
    if path.is_file() {
        return Ok(vec![import_local_file(path)?]);
    }
    if !path.is_dir() {
        return Err(CoreError::NotFound(format!(
            "import path does not exist: {}",
            path.display()
        )));
    }

    if path.join("project.json").is_file() {
        return Ok(vec![import_project_folder(path)?]);
    }

    let mut items = Vec::new();
    let mut children: Vec<PathBuf> = fs::read_dir(path)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .collect();
    children.sort();

    for child in children {
        if child.is_dir() {
            if child.join("project.json").is_file()
                && let Ok(item) = import_project_folder(&child)
            {
                items.push(item);
            }
        } else if child.is_file()
            && classify_media_extension(&child).is_some()
            && let Ok(item) = import_local_file(&child)
        {
            items.push(item);
        }
    }

    Ok(items)
}

fn parse_we_properties(
    wallpaper_id: &str,
    props_map: &Map<String, Value>,
    now: &str,
    playback_override: &mut PlaybackOverride,
    out: &mut Vec<WallpaperProperty>,
) {
    for (key, raw_val) in props_map {
        let Some(prop_obj) = raw_val.as_object() else {
            continue;
        };

        // Special handling for Wallpaper Engine `schemecolor` ("r g b" normalized 0..1)
        if key.eq_ignore_ascii_case("schemecolor") {
            if let Some(rgb) = prop_obj.get("value").and_then(parse_color_value) {
                playback_override.scheme_color_rgb = rgb;
            }
            continue;
        }

        let raw_type = prop_obj
            .get("type")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();

        let prop_type = match raw_type.as_str() {
            "color" => PropertyType::Color,
            "slider" => PropertyType::Slider,
            "bool" => PropertyType::Bool,
            "combo" => PropertyType::Combo,
            "textinput" => PropertyType::Text,
            // WE uses `type: "text"` without a `value` field for static UI labels/separators.
            "text" if prop_obj.get("value").is_some() => PropertyType::Text,
            "file" | "directory" => PropertyType::File,
            _ => continue,
        };

        let raw_label = prop_obj
            .get("text")
            .and_then(Value::as_str)
            .map(strip_simple_html)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| key.clone());

        let sort_order = prop_obj
            .get("order")
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;

        let default_value = normalize_property_value(prop_type, prop_obj.get("value"));
        let constraints = extract_property_constraints(prop_type, prop_obj);

        out.push(WallpaperProperty {
            wallpaper_id: wallpaper_id.to_string(),
            prop_key: key.clone(),
            prop_type,
            label: raw_label,
            sort_order,
            default_value: default_value.clone(),
            constraints,
            current_value: default_value,
            updated_at: now.to_string(),
        });
    }

    out.sort_by(|a, b| {
        a.sort_order
            .cmp(&b.sort_order)
            .then_with(|| a.prop_key.cmp(&b.prop_key))
    });
}

fn parse_color_value(val: &Value) -> Option<[f32; 3]> {
    match val {
        Value::String(s) => parse_scheme_color(s),
        Value::Array(arr) if arr.len() >= 3 => {
            let r = arr[0].as_f64()? as f32;
            let g = arr[1].as_f64()? as f32;
            let b = arr[2].as_f64()? as f32;
            if r.is_finite() && g.is_finite() && b.is_finite() {
                Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn normalize_property_value(prop_type: PropertyType, raw: Option<&Value>) -> Value {
    match prop_type {
        PropertyType::Color => {
            let rgb = raw
                .and_then(parse_color_value)
                .unwrap_or([0.176, 0.831, 0.749]);
            json!(rgb)
        }
        PropertyType::Slider => {
            let n = raw
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                })
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            json!(n)
        }
        PropertyType::Bool => {
            let b = raw
                .and_then(|v| {
                    v.as_bool().or_else(|| match v {
                        Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
                        Value::String(s) => Some(s.eq_ignore_ascii_case("true") || s == "1"),
                        _ => None,
                    })
                })
                .unwrap_or(false);
            json!(b)
        }
        PropertyType::Combo | PropertyType::Text | PropertyType::File => match raw {
            Some(Value::String(s)) => Value::String(s.clone()),
            Some(Value::Number(n)) => Value::String(n.to_string()),
            Some(Value::Bool(b)) => Value::String(b.to_string()),
            _ => Value::String(String::new()),
        },
    }
}

fn extract_property_constraints(prop_type: PropertyType, prop_obj: &Map<String, Value>) -> Value {
    let mut constraints = Map::new();
    match prop_type {
        PropertyType::Slider => {
            if let Some(min) = prop_obj.get("min").and_then(Value::as_f64) {
                constraints.insert("min".to_string(), json!(min));
            }
            if let Some(max) = prop_obj.get("max").and_then(Value::as_f64) {
                constraints.insert("max".to_string(), json!(max));
            }
            if let Some(step) = prop_obj.get("step").and_then(Value::as_f64) {
                constraints.insert("step".to_string(), json!(step));
            } else if let Some(precision) = prop_obj.get("precision").and_then(Value::as_u64) {
                let step = 10_f64.powi(-(precision.min(6) as i32));
                constraints.insert("step".to_string(), json!(step));
            }
            if let Some(editable) = prop_obj.get("editable").and_then(Value::as_bool) {
                constraints.insert("editable".to_string(), json!(editable));
            }
        }
        PropertyType::Combo => {
            if let Some(options) = prop_obj.get("options").and_then(Value::as_array) {
                let normalized: Vec<Value> = options
                    .iter()
                    .filter_map(|opt| {
                        let o = opt.as_object()?;
                        let label = o.get("label")?.as_str()?.to_string();
                        let value = match o.get("value")? {
                            Value::String(s) => s.clone(),
                            Value::Number(n) => n.to_string(),
                            Value::Bool(b) => b.to_string(),
                            _ => return None,
                        };
                        Some(json!({ "label": label, "value": value }))
                    })
                    .collect();
                constraints.insert("options".to_string(), Value::Array(normalized));
            }
        }
        _ => {}
    }
    Value::Object(constraints)
}

/// Resolves a relative child path inside `folder`, rejecting absolute or `..` traversal paths.
fn resolve_safe_child(folder: &Path, relative: &str) -> CoreResult<PathBuf> {
    let rel_path = Path::new(relative);
    if rel_path.is_absolute() {
        return Err(CoreError::InvalidInput(format!(
            "project.json path must be relative: {relative}"
        )));
    }
    let mut clean = PathBuf::new();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::InvalidInput(format!(
                    "project.json path escapes project directory: {relative}"
                )));
            }
        }
    }
    Ok(folder.join(clean))
}

fn strip_simple_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn canonical_string(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().into_owned();
    // Strip Windows extended-length verbatim prefix `\\?\` for cleaner UI display & portability.
    if let Some(stripped) = s.strip_prefix(r"\\?\")
        && !stripped.starts_with("UNC\\")
    {
        return stripped.to_string();
    }
    s
}
