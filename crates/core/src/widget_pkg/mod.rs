//! Declarative `.soraw` / `.auraw` widget package engine for Sora Aura.
//!
//! Provides pure-Rust, zero-telemetry parsing, archiving, sandboxed expression evaluation,
//! strict security validation, and atomic installation for declarative desktop widget packages.

pub mod expr;
pub mod installer;
pub mod schema;
pub mod toml_mini;
pub mod validator;
pub mod zip_mini;

use thiserror::Error;

/// Unified error type for widget package operations.
#[derive(Debug, Error)]
pub enum WidgetPkgError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON parse error in `{file}`: {source}")]
    Json {
        file: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("TOML parse error in `{file}`: {message}")]
    Toml { file: String, message: String },

    #[error("Archive error: {0}")]
    Archive(String),

    #[error("Security violation: {0}")]
    SecurityViolation(String),

    #[error("Invalid package: {0}")]
    InvalidPackage(String),

    #[error("Package validation failed: {}", .0.join("; "))]
    ValidationFailed(Vec<String>),

    #[error("Expression error: {0}")]
    Expr(String),

    #[error("Widget package `{package_id}` is already installed (use force to overwrite)")]
    AlreadyInstalled { package_id: String },

    #[error("Widget package `{package_id}` is not installed")]
    NotInstalled { package_id: String },

    #[error("Unsupported archive extension: {0}")]
    UnsupportedExtension(String),
}

pub type WidgetPkgResult<T> = Result<T, WidgetPkgError>;

pub use expr::{
    CompiledExpr, ExprEnv, ExprValue, MAX_EXPR_DEPTH, MAX_EXPR_NODES, MAX_STRING_LEN,
};
pub use installer::{
    compute_package_blake3, install_package, load_package_from_archive, load_package_from_dir,
    load_package_from_files, pack_package_dir, scan_installed_packages, uninstall_package,
    validate_package_path,
};
pub use schema::{
    AnimationEasing, AnimationTrigger, ChartStyle, LayerKind, LayerNode, ProgressStyle, ShapeKind,
    WidgetAnimation, WidgetBinding, WidgetCategory, WidgetManifest, WidgetPackage,
    WidgetPackageInstallResult, WidgetPackageSummary, WidgetPermission, WidgetPropertyDef,
    WidgetPropertyKind, WidgetStyleTokens,
};
pub use toml_mini::{TomlDocument, TomlValue};
pub use validator::{
    MAX_LAYER_DEPTH, MAX_PREVIEW_PNG_BYTES, MAX_TOTAL_LAYERS, MAX_WIDGET_DIM, MIN_WIDGET_DIM,
    REQUIRED_PACKAGE_FILES, is_valid_package_id, required_permission_for_root, validate_package,
};
pub use zip_mini::{
    MAX_ARCHIVE_COMPRESSED_BYTES, MAX_ARCHIVE_ENTRIES, MAX_ARCHIVE_UNCOMPRESSED_BYTES,
    SUPPORTED_ARCHIVE_EXTENSIONS, is_supported_archive_path, read_zip_archive, validate_entry_path,
    write_zip_archive,
};
