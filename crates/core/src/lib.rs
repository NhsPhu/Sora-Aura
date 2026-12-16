//! Core domain model, SQLite library store, atomic config, Wallpaper Engine `project.json`
//! clean-room importer, bounded `blake3` thumbnail LRU cache, bundled starter shaders,
//! and versioned Named Pipe IPC protocol for Sora Aura.

pub mod bundled;
pub mod config;
pub mod db;
pub mod ipc;
pub mod model;
pub mod project_json;
pub mod thumb_cache;
pub mod widget_pkg;

pub use bundled::{BUNDLED_SHADERS, BundledShaderSpec};
pub use config::{
    AppPaths, atomic_write_bytes, load_config, migrate_legacy_data_dir, save_config_atomic,
};
pub use db::LibraryDb;
pub use ipc::{
    ImportMode, IpcEnvelope, IpcRequest, IpcResponse, MAX_IPC_PAYLOAD, MonitorTarget, PIPE_NAME,
    PROTOCOL_VERSION, PlaybackCommand, PlaylistAction, read_frame, write_frame,
};
pub use model::*;
pub use project_json::{
    ImportedItem, MAX_PROJECT_JSON_BYTES, classify_media_extension, import_local_file,
    import_project_folder, parse_scheme_color, scan_import_path,
};
pub use thumb_cache::{DEFAULT_MAX_CACHE_BYTES, EvictionStats, ThumbCache};
pub use widget_pkg::{
    WidgetCategory, WidgetPackageInstallResult, WidgetPackageSummary, WidgetPermission,
    WidgetPkgError, WidgetPkgResult,
};

/// Workspace application version (`Cargo.toml` `[workspace.package].version`).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

use thiserror::Error;

/// Unified error type for `rwe-core` operations.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("IPC payload size {size} bytes exceeds maximum {max} bytes")]
    PayloadTooLarge { size: usize, max: usize },

    #[error("IPC payload cannot be empty")]
    EmptyPayload,

    #[error("IPC protocol version mismatch: expected {expected}, got {actual}")]
    ProtocolMismatch { expected: u16, actual: u16 },

    #[error("project.json size {size} bytes exceeds maximum {max} bytes")]
    ProjectJsonTooLarge { size: u64, max: u64 },

    #[error("Unsupported media: {0}")]
    UnsupportedMedia(String),

    #[error("Path resolution error: {0}")]
    PathError(String),
}

pub type CoreResult<T> = Result<T, CoreError>;

/// Returns the current UTC timestamp formatted as RFC-3339.
pub fn utc_now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}
