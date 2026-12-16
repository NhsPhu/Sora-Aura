//! Strict security and structural validator for declarative `.soraw` / `.auraw` widget packages.

use std::collections::HashSet;

use super::expr::CompiledExpr;
use super::schema::{LayerNode, WidgetPackage, WidgetPermission};
use super::zip_mini::validate_entry_path;
use super::{WidgetPkgError, WidgetPkgResult};

/// Required files that must be present at the root of every valid widget package.
pub const REQUIRED_PACKAGE_FILES: &[&str] = &[
    "manifest.toml",
    "layout.json",
    "style.toml",
    "properties.json",
    "bindings.json",
    "animations.json",
];

/// Minimum allowed widget width or height in logical pixels.
pub const MIN_WIDGET_DIM: u32 = 32;

/// Maximum allowed widget width or height in logical pixels.
pub const MAX_WIDGET_DIM: u32 = 2400;

/// Maximum allowed scene-graph nesting depth (root = depth 1).
pub const MAX_LAYER_DEPTH: usize = 8;

/// Maximum total number of layers across the entire `layout.json` tree.
pub const MAX_TOTAL_LAYERS: usize = 128;

/// Maximum allowed size of optional `preview.png` (1 MiB).
pub const MAX_PREVIEW_PNG_BYTES: usize = 1024 * 1024;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Checks whether `id` matches `^[a-z0-9][a-z0-9_-]{1,63}$`.
pub fn is_valid_package_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 2 || bytes.len() > 64 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Maps an expression data root (e.g. `"audio"`, `"system"`, `"time"`) to its required
/// [`WidgetPermission`], or `Ok(None)` if no special permission is required, or `Err` if unknown.
pub fn required_permission_for_root(root: &str) -> Result<Option<WidgetPermission>, String> {
    match root {
        "time" | "date" | "timer" | "prop" => Ok(None),
        "audio" => Ok(Some(WidgetPermission::Audio)),
        "media" => Ok(Some(WidgetPermission::Media)),
        "weather" => Ok(Some(WidgetPermission::Network)),
        "system" | "network" | "battery" => Ok(Some(WidgetPermission::SystemStats)),
        other => Err(format!("unknown expression data root `{other}`")),
    }
}

/// Validates a parsed [`WidgetPackage`], returning non-fatal warnings on success or
/// [`WidgetPkgError::ValidationFailed`] with every detected error.
pub fn validate_package(pkg: &WidgetPackage) -> WidgetPkgResult<Vec<String>> {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    // 1. Manifest metadata & dimensions
    let m = &pkg.manifest;
    if !is_valid_package_id(&m.id) {
        errors.push(format!(
            "invalid package id `{}` (must match ^[a-z0-9][a-z0-9_-]{{1,63}}$)",
            m.id
        ));
    }
    if m.name_vi.trim().is_empty() {
        errors.push("manifest.name_vi cannot be empty".into());
    }
    if m.name_en.trim().is_empty() {
        errors.push("manifest.name_en cannot be empty".into());
    }
    if m.author.trim().is_empty() {
        errors.push("manifest.author cannot be empty".into());
    }
    if m.version.trim().is_empty() {
        errors.push("manifest.version cannot be empty".into());
    }

    for (label, dim) in [
        ("default_width", m.default_width),
        ("default_height", m.default_height),
        ("min_width", m.min_width),
        ("min_height", m.min_height),
    ] {
        if !(MIN_WIDGET_DIM..=MAX_WIDGET_DIM).contains(&dim) {
            errors.push(format!(
                "manifest.{label} ({dim}) must be within {MIN_WIDGET_DIM}..={MAX_WIDGET_DIM}"
            ));
        }
    }
    if m.min_width > m.default_width {
        errors.push(format!(
            "manifest.min_width ({}) cannot exceed default_width ({})",
            m.min_width, m.default_width
        ));
    }
    if m.min_height > m.default_height {
        errors.push(format!(
            "manifest.min_height ({}) cannot exceed default_height ({})",
            m.min_height, m.default_height
        ));
    }

    // 2. Layer tree: depth <= 8, total <= 128, unique IDs, safe image paths
    let mut layer_ids = HashSet::new();
    let mut total_layers = 0usize;
    validate_layer_tree(
        &pkg.layout,
        1,
        &mut total_layers,
        &mut layer_ids,
        &mut errors,
    );
    if total_layers > MAX_TOTAL_LAYERS {
        errors.push(format!(
            "layout.json contains {total_layers} layers, exceeding maximum {MAX_TOTAL_LAYERS}"
        ));
    }

    // 3. Properties: non-empty unique keys
    let mut prop_keys = HashSet::new();
    for (idx, prop) in pkg.properties.iter().enumerate() {
        if prop.key.trim().is_empty() {
            errors.push(format!("properties[{idx}].key cannot be empty"));
        } else if !prop_keys.insert(prop.key.clone()) {
            errors.push(format!("duplicate property key `{}`", prop.key));
        }
    }

    // 4. Bindings: existing target_layer, valid expression, permission enforcement
    let declared_perms: HashSet<WidgetPermission> = m.permissions.iter().copied().collect();
    for (idx, binding) in pkg.bindings.iter().enumerate() {
        if !layer_ids.contains(&binding.target_layer) {
            errors.push(format!(
                "bindings[{idx}] targets unknown layer `{}`",
                binding.target_layer
            ));
        }
        if binding.property.trim().is_empty() {
            errors.push(format!("bindings[{idx}].property cannot be empty"));
        }
        match CompiledExpr::parse(&binding.expr) {
            Ok(compiled) => {
                for root in compiled.referenced_roots() {
                    match required_permission_for_root(&root) {
                        Ok(Some(req_perm)) => {
                            if !declared_perms.contains(&req_perm) {
                                errors.push(format!(
                                    "bindings[{idx}] accesses `{root}.*` which requires permission `{}` in manifest.toml",
                                    req_perm.as_str()
                                ));
                            }
                        }
                        Ok(None) => {}
                        Err(msg) => errors.push(format!("bindings[{idx}]: {msg}")),
                    }
                }
            }
            Err(err) => {
                errors.push(format!("bindings[{idx}] invalid expression: {err}"));
            }
        }
    }

    // 5. Animations: existing target_layer, duration_ms > 0
    for (idx, anim) in pkg.animations.iter().enumerate() {
        if !layer_ids.contains(&anim.target_layer) {
            errors.push(format!(
                "animations[{idx}] targets unknown layer `{}`",
                anim.target_layer
            ));
        }
        if anim.property.trim().is_empty() {
            errors.push(format!("animations[{idx}].property cannot be empty"));
        }
        if anim.duration_ms == 0 {
            errors.push(format!("animations[{idx}].duration_ms must be > 0"));
        }
    }

    // 6. Optional preview.png: PNG magic header & <= 1 MiB
    if let Some(ref png) = pkg.preview_png {
        if png.len() > MAX_PREVIEW_PNG_BYTES {
            errors.push(format!(
                "preview.png size {} bytes exceeds maximum {MAX_PREVIEW_PNG_BYTES} bytes",
                png.len()
            ));
        }
        if png.len() < PNG_MAGIC.len() || &png[..PNG_MAGIC.len()] != PNG_MAGIC {
            errors.push("preview.png does not start with a valid PNG magic header".into());
        }
    }

    // 7. Signature status (warning only when unsigned)
    if !pkg.signed {
        warnings.push("Package is unsigned (signature.minisig not present)".into());
    }

    if errors.is_empty() {
        Ok(warnings)
    } else {
        Err(WidgetPkgError::ValidationFailed(errors))
    }
}

fn validate_layer_tree(
    node: &LayerNode,
    depth: usize,
    total: &mut usize,
    seen_ids: &mut HashSet<String>,
    errors: &mut Vec<String>,
) {
    *total += 1;
    if depth > MAX_LAYER_DEPTH {
        errors.push(format!(
            "layer `{}` exceeds maximum nesting depth ({MAX_LAYER_DEPTH})",
            node.id
        ));
        return;
    }

    if node.id.trim().is_empty() {
        errors.push("layer node has an empty `id`".into());
    } else if !seen_ids.insert(node.id.clone()) {
        errors.push(format!("duplicate layer id `{}` in layout.json", node.id));
    }

    if let Some(ref img_src) = node.image_source
        && !img_src.trim().is_empty()
        && let Err(err) = validate_entry_path(img_src)
    {
        errors.push(format!(
            "layer `{}` has unsafe image_source `{img_src}`: {err}",
            node.id
        ));
    }

    for child in &node.children {
        validate_layer_tree(child, depth + 1, total, seen_ids, errors);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::widget_pkg::schema::*;

    pub(crate) fn sample_valid_package() -> WidgetPackage {
        WidgetPackage {
            manifest: WidgetManifest {
                id: "sora-clock-mini".into(),
                name_vi: "Đồng hồ Mini".into(),
                name_en: "Mini Clock".into(),
                description_vi: "Đồng hồ gọn nhẹ".into(),
                description_en: "Compact digital clock".into(),
                category: WidgetCategory::Clock,
                author: "Sora Aura".into(),
                version: "1.0.0".into(),
                license: "MIT".into(),
                default_width: 280,
                default_height: 120,
                min_width: 160,
                min_height: 80,
                legacy_kind: Some("clock".into()),
                legacy_template: Some("minimal".into()),
                permissions: vec![WidgetPermission::SystemStats],
            },
            style: WidgetStyleTokens::default(),
            layout: LayerNode {
                id: "root".into(),
                kind: LayerKind::Group,
                width: 280.0,
                height: 120.0,
                children: vec![
                    LayerNode {
                        id: "time_label".into(),
                        kind: LayerKind::Text,
                        text: Some("00:00".into()),
                        ..Default::default()
                    },
                    LayerNode {
                        id: "cpu_bar".into(),
                        kind: LayerKind::Progress,
                        progress_style: Some(ProgressStyle::Bar),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            properties: vec![WidgetPropertyDef {
                key: "show_seconds".into(),
                label_vi: "Hiện giây".into(),
                label_en: "Show Seconds".into(),
                kind: WidgetPropertyKind::Checkbox,
                default: serde_json::json!(false),
                min: None,
                max: None,
                step: None,
                options: Vec::new(),
            }],
            bindings: vec![
                WidgetBinding {
                    target_layer: "time_label".into(),
                    property: "text".into(),
                    expr: "pad2(time.hour) + ':' + pad2(time.minute)".into(),
                },
                WidgetBinding {
                    target_layer: "cpu_bar".into(),
                    property: "progress_value".into(),
                    expr: "clamp(system.cpu_pct / 100, 0, 1)".into(),
                },
            ],
            animations: vec![WidgetAnimation {
                target_layer: "time_label".into(),
                property: "opacity".into(),
                trigger: AnimationTrigger::Time,
                duration_ms: 1000,
                easing: AnimationEasing::Pulse,
                from: serde_json::json!(0.85),
                to: serde_json::json!(1.0),
                repeat: true,
            }],
            source_dir: None,
            assets: BTreeMap::new(),
            preview_png: Some(b"\x89PNG\r\n\x1a\n0000".to_vec()),
            blake3_hex: "0".repeat(64),
            signed: false,
            warnings: Vec::new(),
            is_builtin: false,
        }
    }

    #[test]
    fn validates_good_package_and_emits_unsigned_warning() {
        let pkg = sample_valid_package();
        let warnings = validate_package(&pkg).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("unsigned"));
    }

    #[test]
    fn rejects_missing_permission_for_audio_binding() {
        let mut pkg = sample_valid_package();
        pkg.bindings.push(WidgetBinding {
            target_layer: "cpu_bar".into(),
            property: "progress_value".into(),
            expr: "clamp(audio.rms, 0, 1)".into(),
        });
        let err = validate_package(&pkg).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("audio"), "unexpected error: {msg}");
    }

    #[test]
    fn rejects_invalid_id_bad_preview_and_excessive_depth() {
        let mut pkg = sample_valid_package();
        pkg.manifest.id = "Bad ID!".into();
        pkg.preview_png = Some(b"NOT_A_PNG".to_vec());
        pkg.animations[0].duration_ms = 0;

        // Build depth 9 chain
        let mut leaf = LayerNode {
            id: "d9".into(),
            ..Default::default()
        };
        for d in (2..=8).rev() {
            leaf = LayerNode {
                id: format!("d{d}"),
                children: vec![leaf],
                ..Default::default()
            };
        }
        pkg.layout.children.push(leaf);

        let err = validate_package(&pkg).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("invalid package id"));
        assert!(msg.contains("PNG magic"));
        assert!(msg.contains("duration_ms"));
        assert!(msg.contains("maximum nesting depth"));
    }
}
