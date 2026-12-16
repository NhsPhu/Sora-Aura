use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Row, params, types::Value as SqlValue};

use crate::{
    Alignment, AppRule, AppRuleCondition, BUNDLED_SHADERS, CompatStatus, CoreError, CoreResult,
    DisplayProfile, HotkeyAction, HotkeyBinding, ImportSource, LayoutMode, LibraryQuery,
    MonitorAssignment, PauseAction, PlaybackOverride, Playlist, PlaylistEntry, PlaylistOrderMode,
    PlaylistTriggerMode, PropertyType, TransitionMode, Wallpaper, WallpaperKind,
    WallpaperProperty, WallpaperSortBy, utc_now_rfc3339,
};

const MIGRATION_001: &str = include_str!("../migrations/001_initial.sql");

/// Current SQLite `PRAGMA user_version` for `library.db`.
pub const CURRENT_DB_SCHEMA_VERSION: i64 = 2;

/// Local SQLite 3 library repository (`WAL` mode, `foreign_keys = ON`, `busy_timeout = 5000`).
pub struct LibraryDb {
    conn: Connection,
}

impl LibraryDb {
    /// Opens (or creates) `library.db` at `path`, applying WAL pragmas and schema migrations.
    pub fn open(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self { conn };
        db.migrate_with_backup(Some(path))?;
        Ok(db)
    }

    /// Opens an isolated in-memory SQLite database with full schema & foreign keys enabled (for tests).
    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let db = Self { conn };
        db.migrate_with_backup(None)?;
        Ok(db)
    }

    fn migrate_with_backup(&self, db_path: Option<&Path>) -> CoreResult<()> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))?;
        if version >= CURRENT_DB_SCHEMA_VERSION {
            return Ok(());
        }

        // Back up any pre-existing non-empty database file before applying schema migrations.
        if let Some(path) = db_path
            && version > 0
            && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
        {
            let mut backup_os = path.as_os_str().to_os_string();
            backup_os.push(format!(".v{version}.bak"));
            let backup_path = std::path::PathBuf::from(backup_os);
            if !backup_path.exists() {
                if let Err(err) = fs::copy(path, &backup_path) {
                    tracing::warn!(
                        db = %path.display(),
                        backup = %backup_path.display(),
                        error = %err,
                        "failed to create pre-migration library.db backup"
                    );
                } else {
                    tracing::info!(
                        db = %path.display(),
                        backup = %backup_path.display(),
                        from_version = version,
                        to_version = CURRENT_DB_SCHEMA_VERSION,
                        "Created pre-migration library.db backup"
                    );
                }
            }
        }

        if version < 1 {
            tracing::debug!("applying rwe-core SQLite migration 001_initial");
            self.conn.execute_batch(MIGRATION_001)?;
            self.conn.execute_batch("PRAGMA user_version = 1;")?;
        }
        if version < 2 {
            // Schema v2: stamps upgraded database version after pre-migration backup guarantee.
            self.conn.execute_batch("PRAGMA user_version = 2;")?;
        }
        Ok(())
    }

    /// Resolves bundled WGSL shaders from `<exe_dir>/assets/shaders/` (or workspace fallback,
    /// materializing embedded copies into `shaders_dir` if absent) and idempotently inserts any
    /// missing bundled starter items, default properties, and playback overrides into the library.
    pub fn ensure_bundled_wallpapers(&mut self, shaders_dir: &Path) -> CoreResult<Vec<Wallpaper>> {
        let mut seeded = Vec::new();
        for spec in BUNDLED_SHADERS {
            let entry_path = spec.resolve_or_materialize(shaders_dir)?;
            if let Some(existing) = self.get_wallpaper(spec.id)? {
                // Keep entry_file refreshed if the install or app data directory moved.
                let expected_entry = entry_path.to_string_lossy().into_owned();
                if existing.entry_file != expected_entry || existing.is_missing {
                    let mut updated = existing;
                    updated.entry_file = expected_entry;
                    updated.is_missing = false;
                    updated.updated_at = utc_now_rfc3339();
                    self.upsert_wallpaper(&updated)?;
                    seeded.push(updated);
                } else {
                    seeded.push(existing);
                }
                continue;
            }

            let (wp, props, ov) = spec.build_records_with_entry(&entry_path);
            self.upsert_wallpaper(&wp)?;
            self.replace_wallpaper_properties(&wp.id, &props)?;
            self.upsert_playback_override(&ov)?;
            seeded.push(wp);
        }
        Ok(seeded)
    }

    // ========================================================================
    // Wallpapers & Tags CRUD
    // ========================================================================

    pub fn upsert_wallpaper(&mut self, wp: &Wallpaper) -> CoreResult<()> {
        if wp.title.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "wallpaper title cannot be empty".into(),
            ));
        }

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO wallpapers (
                id, title, kind, source_path, entry_file, preview_path, thumbnail_cache_key,
                width, height, fps, duration_ms, file_size_bytes,
                has_audio, supports_audio_fft, is_favorite, import_source,
                compat_status, compat_note, we_workshop_id, is_missing,
                created_at, updated_at, last_used_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20,
                ?21, ?22, ?23
             )
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                kind = excluded.kind,
                source_path = excluded.source_path,
                entry_file = excluded.entry_file,
                preview_path = excluded.preview_path,
                thumbnail_cache_key = excluded.thumbnail_cache_key,
                width = excluded.width,
                height = excluded.height,
                fps = excluded.fps,
                duration_ms = excluded.duration_ms,
                file_size_bytes = excluded.file_size_bytes,
                has_audio = excluded.has_audio,
                supports_audio_fft = excluded.supports_audio_fft,
                is_favorite = excluded.is_favorite,
                import_source = excluded.import_source,
                compat_status = excluded.compat_status,
                compat_note = excluded.compat_note,
                we_workshop_id = excluded.we_workshop_id,
                is_missing = excluded.is_missing,
                updated_at = excluded.updated_at,
                last_used_at = excluded.last_used_at",
            params![
                wp.id,
                wp.title.trim(),
                wp.kind.as_str(),
                wp.source_path,
                wp.entry_file,
                wp.preview_path,
                wp.thumbnail_cache_key,
                wp.width as i64,
                wp.height as i64,
                wp.fps.map(f64::from),
                wp.duration_ms.map(|v| v as i64),
                wp.file_size_bytes as i64,
                bool_to_int(wp.has_audio),
                bool_to_int(wp.supports_audio_fft),
                bool_to_int(wp.is_favorite),
                wp.import_source.as_str(),
                wp.compat_status.as_str(),
                wp.compat_note,
                wp.we_workshop_id,
                bool_to_int(wp.is_missing),
                wp.created_at,
                wp.updated_at,
                wp.last_used_at,
            ],
        )?;

        tx.execute(
            "DELETE FROM wallpaper_tags WHERE wallpaper_id = ?1",
            params![wp.id],
        )?;
        for tag in &wp.tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT OR IGNORE INTO wallpaper_tags (wallpaper_id, tag) VALUES (?1, ?2)",
                    params![wp.id, trimmed],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_wallpaper(&self, id: &str) -> CoreResult<Option<Wallpaper>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, kind, source_path, entry_file, preview_path, thumbnail_cache_key,
                    width, height, fps, duration_ms, file_size_bytes,
                    has_audio, supports_audio_fft, is_favorite, import_source,
                    compat_status, compat_note, we_workshop_id, is_missing,
                    created_at, updated_at, last_used_at
             FROM wallpapers
             WHERE id = ?1",
        )?;
        let wp_opt = stmt.query_row(params![id], row_to_wallpaper).optional()?;
        match wp_opt {
            Some(mut wp) => {
                wp.tags = self.get_wallpaper_tags(&wp.id)?;
                Ok(Some(wp))
            }
            None => Ok(None),
        }
    }

    pub fn get_wallpaper_by_source_path(&self, source_path: &str) -> CoreResult<Option<Wallpaper>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, kind, source_path, entry_file, preview_path, thumbnail_cache_key,
                    width, height, fps, duration_ms, file_size_bytes,
                    has_audio, supports_audio_fft, is_favorite, import_source,
                    compat_status, compat_note, we_workshop_id, is_missing,
                    created_at, updated_at, last_used_at
             FROM wallpapers
             WHERE source_path = ?1",
        )?;
        let wp_opt = stmt
            .query_row(params![source_path], row_to_wallpaper)
            .optional()?;
        match wp_opt {
            Some(mut wp) => {
                wp.tags = self.get_wallpaper_tags(&wp.id)?;
                Ok(Some(wp))
            }
            None => Ok(None),
        }
    }

    pub fn list_wallpapers(&self, query: &LibraryQuery) -> CoreResult<Vec<Wallpaper>> {
        let mut sql = String::from(
            "SELECT w.id, w.title, w.kind, w.source_path, w.entry_file, w.preview_path, w.thumbnail_cache_key,
                    w.width, w.height, w.fps, w.duration_ms, w.file_size_bytes,
                    w.has_audio, w.supports_audio_fft, w.is_favorite, w.import_source,
                    w.compat_status, w.compat_note, w.we_workshop_id, w.is_missing,
                    w.created_at, w.updated_at, w.last_used_at
             FROM wallpapers w",
        );

        let mut conditions: Vec<String> = Vec::new();
        let mut bind_values: Vec<SqlValue> = Vec::new();

        if let Some(tag) = query.tag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" INNER JOIN wallpaper_tags wt ON wt.wallpaper_id = w.id");
            bind_values.push(SqlValue::Text(tag.to_string()));
            conditions.push(format!("wt.tag = ?{} COLLATE NOCASE", bind_values.len()));
        }

        if let Some(kind) = query.kind {
            bind_values.push(SqlValue::Text(kind.as_str().to_string()));
            conditions.push(format!("w.kind = ?{}", bind_values.len()));
        }

        if query.favorites_only {
            conditions.push("w.is_favorite = 1".to_string());
        }

        if !query.include_unsupported {
            conditions.push("w.compat_status != 'unsupported'".to_string());
        }

        if let Some(search) = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let pattern = format!("%{}%", escape_like(search));
            bind_values.push(SqlValue::Text(pattern));
            let idx = bind_values.len();
            conditions.push(format!(
                "(w.title LIKE ?{idx} ESCAPE '\\' COLLATE NOCASE
                  OR EXISTS (
                    SELECT 1 FROM wallpaper_tags t2
                    WHERE t2.wallpaper_id = w.id
                      AND t2.tag LIKE ?{idx} ESCAPE '\\' COLLATE NOCASE
                  ))"
            ));
        }

        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }

        let order_clause = match query.sort_by {
            WallpaperSortBy::TitleAsc => " ORDER BY w.title COLLATE NOCASE ASC, w.id ASC",
            WallpaperSortBy::TitleDesc => " ORDER BY w.title COLLATE NOCASE DESC, w.id ASC",
            WallpaperSortBy::Newest => " ORDER BY w.created_at DESC, w.id ASC",
            WallpaperSortBy::Oldest => " ORDER BY w.created_at ASC, w.id ASC",
            WallpaperSortBy::RecentlyUsed => {
                " ORDER BY (w.last_used_at IS NULL) ASC, w.last_used_at DESC, w.created_at DESC, w.id ASC"
            }
            WallpaperSortBy::FileSizeDesc => " ORDER BY w.file_size_bytes DESC, w.title COLLATE NOCASE ASC",
        };
        sql.push_str(order_clause);

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_values), row_to_wallpaper)?;
        let mut results = Vec::new();
        for row in rows {
            let mut wp = row?;
            wp.tags = self.get_wallpaper_tags(&wp.id)?;
            results.push(wp);
        }
        Ok(results)
    }

    pub fn set_favorite(&self, id: &str, is_favorite: bool) -> CoreResult<bool> {
        let updated = self.conn.execute(
            "UPDATE wallpapers SET is_favorite = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, bool_to_int(is_favorite), utc_now_rfc3339()],
        )?;
        Ok(updated > 0)
    }

    pub fn mark_last_used(&self, id: &str, timestamp_rfc3339: &str) -> CoreResult<bool> {
        let updated = self.conn.execute(
            "UPDATE wallpapers SET last_used_at = ?2, updated_at = ?2 WHERE id = ?1",
            params![id, timestamp_rfc3339],
        )?;
        Ok(updated > 0)
    }

    pub fn set_missing(&self, id: &str, is_missing: bool) -> CoreResult<bool> {
        let updated = self.conn.execute(
            "UPDATE wallpapers SET is_missing = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, bool_to_int(is_missing), utc_now_rfc3339()],
        )?;
        Ok(updated > 0)
    }

    pub fn update_thumbnail_key(&self, id: &str, cache_key: Option<&str>) -> CoreResult<bool> {
        let updated = self.conn.execute(
            "UPDATE wallpapers SET thumbnail_cache_key = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, cache_key, utc_now_rfc3339()],
        )?;
        Ok(updated > 0)
    }

    pub fn delete_wallpaper(&self, id: &str) -> CoreResult<bool> {
        let deleted = self
            .conn
            .execute("DELETE FROM wallpapers WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    pub fn set_wallpaper_tags(&mut self, wallpaper_id: &str, tags: &[String]) -> CoreResult<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM wallpaper_tags WHERE wallpaper_id = ?1",
            params![wallpaper_id],
        )?;
        for tag in tags {
            let trimmed = tag.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT OR IGNORE INTO wallpaper_tags (wallpaper_id, tag) VALUES (?1, ?2)",
                    params![wallpaper_id, trimmed],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_wallpaper_tags(&self, wallpaper_id: &str) -> CoreResult<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT tag FROM wallpaper_tags WHERE wallpaper_id = ?1 ORDER BY tag COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![wallpaper_id], |row| row.get::<_, String>(0))?;
        let mut tags = Vec::new();
        for row in rows {
            tags.push(row?);
        }
        Ok(tags)
    }

    pub fn list_all_tags(&self) -> CoreResult<Vec<(String, usize)>> {
        let mut stmt = self.conn.prepare(
            "SELECT tag, COUNT(*) AS cnt
             FROM wallpaper_tags
             GROUP BY tag COLLATE NOCASE
             ORDER BY cnt DESC, tag COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let tag: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            Ok((tag, count.max(0) as usize))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ========================================================================
    // Wallpaper Properties CRUD
    // ========================================================================

    pub fn replace_wallpaper_properties(
        &mut self,
        wallpaper_id: &str,
        props: &[WallpaperProperty],
    ) -> CoreResult<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM wallpaper_properties WHERE wallpaper_id = ?1",
            params![wallpaper_id],
        )?;
        for prop in props {
            tx.execute(
                "INSERT INTO wallpaper_properties (
                    wallpaper_id, prop_key, prop_type, label, sort_order,
                    default_value_json, constraints_json, current_value_json, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    wallpaper_id,
                    prop.prop_key,
                    prop.prop_type.as_str(),
                    prop.label,
                    prop.sort_order,
                    serde_json::to_string(&prop.default_value)?,
                    serde_json::to_string(&prop.constraints)?,
                    serde_json::to_string(&prop.current_value)?,
                    prop.updated_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_wallpaper_properties(&self, wallpaper_id: &str) -> CoreResult<Vec<WallpaperProperty>> {
        let mut stmt = self.conn.prepare(
            "SELECT wallpaper_id, prop_key, prop_type, label, sort_order,
                    default_value_json, constraints_json, current_value_json, updated_at
             FROM wallpaper_properties
             WHERE wallpaper_id = ?1
             ORDER BY sort_order ASC, prop_key ASC",
        )?;
        let rows = stmt.query_map(params![wallpaper_id], row_to_property)?;
        let mut props = Vec::new();
        for row in rows {
            props.push(row?);
        }
        Ok(props)
    }

    pub fn update_property_value(
        &self,
        wallpaper_id: &str,
        prop_key: &str,
        value: &serde_json::Value,
    ) -> CoreResult<bool> {
        let updated = self.conn.execute(
            "UPDATE wallpaper_properties
             SET current_value_json = ?3, updated_at = ?4
             WHERE wallpaper_id = ?1 AND prop_key = ?2",
            params![
                wallpaper_id,
                prop_key,
                serde_json::to_string(value)?,
                utc_now_rfc3339()
            ],
        )?;
        Ok(updated > 0)
    }

    pub fn reset_wallpaper_properties(&self, wallpaper_id: &str) -> CoreResult<usize> {
        let count = self.conn.execute(
            "UPDATE wallpaper_properties
             SET current_value_json = default_value_json, updated_at = ?2
             WHERE wallpaper_id = ?1",
            params![wallpaper_id, utc_now_rfc3339()],
        )?;
        Ok(count)
    }

    // ========================================================================
    // Playback Overrides CRUD
    // ========================================================================

    pub fn upsert_playback_override(&self, ov: &PlaybackOverride) -> CoreResult<()> {
        let c = ov.clone().clamped();
        self.conn.execute(
            "INSERT INTO playback_overrides (
                wallpaper_id, alignment, position_x, position_y, playback_rate,
                volume, muted, audio_reactivity_gain,
                scheme_color_r, scheme_color_g, scheme_color_b,
                brightness, contrast, saturation, hue_deg, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8,
                ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16
             )
             ON CONFLICT(wallpaper_id) DO UPDATE SET
                alignment = excluded.alignment,
                position_x = excluded.position_x,
                position_y = excluded.position_y,
                playback_rate = excluded.playback_rate,
                volume = excluded.volume,
                muted = excluded.muted,
                audio_reactivity_gain = excluded.audio_reactivity_gain,
                scheme_color_r = excluded.scheme_color_r,
                scheme_color_g = excluded.scheme_color_g,
                scheme_color_b = excluded.scheme_color_b,
                brightness = excluded.brightness,
                contrast = excluded.contrast,
                saturation = excluded.saturation,
                hue_deg = excluded.hue_deg,
                updated_at = excluded.updated_at",
            params![
                c.wallpaper_id,
                c.alignment.as_str(),
                f64::from(c.position_x),
                f64::from(c.position_y),
                f64::from(c.playback_rate),
                i64::from(c.volume),
                bool_to_int(c.muted),
                f64::from(c.audio_reactivity_gain),
                f64::from(c.scheme_color_rgb[0]),
                f64::from(c.scheme_color_rgb[1]),
                f64::from(c.scheme_color_rgb[2]),
                f64::from(c.brightness),
                f64::from(c.contrast),
                f64::from(c.saturation),
                f64::from(c.hue_deg),
                c.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_playback_override(&self, wallpaper_id: &str) -> CoreResult<Option<PlaybackOverride>> {
        let mut stmt = self.conn.prepare(
            "SELECT wallpaper_id, alignment, position_x, position_y, playback_rate,
                    volume, muted, audio_reactivity_gain,
                    scheme_color_r, scheme_color_g, scheme_color_b,
                    brightness, contrast, saturation, hue_deg, updated_at
             FROM playback_overrides
             WHERE wallpaper_id = ?1",
        )?;
        let res = stmt
            .query_row(params![wallpaper_id], row_to_playback_override)
            .optional()?;
        Ok(res)
    }

    pub fn get_or_default_playback_override(
        &self,
        wallpaper_id: &str,
    ) -> CoreResult<PlaybackOverride> {
        Ok(self
            .get_playback_override(wallpaper_id)?
            .unwrap_or_else(|| PlaybackOverride::default_for(wallpaper_id)))
    }

    pub fn delete_playback_override(&self, wallpaper_id: &str) -> CoreResult<bool> {
        let deleted = self.conn.execute(
            "DELETE FROM playback_overrides WHERE wallpaper_id = ?1",
            params![wallpaper_id],
        )?;
        Ok(deleted > 0)
    }

    // ========================================================================
    // Playlists & Playlist Entries CRUD
    // ========================================================================

    pub fn upsert_playlist(&mut self, playlist: &Playlist) -> CoreResult<()> {
        if playlist.name.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "playlist name cannot be empty".into(),
            ));
        }
        let interval = playlist.interval_seconds.max(10);
        let transition_ms = playlist.transition_ms.min(5000);

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO playlists (
                id, name, trigger_mode, interval_seconds, order_mode,
                transition_mode, transition_ms, pause_timer_on_fullscreen,
                update_windows_accent, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                trigger_mode = excluded.trigger_mode,
                interval_seconds = excluded.interval_seconds,
                order_mode = excluded.order_mode,
                transition_mode = excluded.transition_mode,
                transition_ms = excluded.transition_ms,
                pause_timer_on_fullscreen = excluded.pause_timer_on_fullscreen,
                update_windows_accent = excluded.update_windows_accent,
                updated_at = excluded.updated_at",
            params![
                playlist.id,
                playlist.name.trim(),
                playlist.trigger_mode.as_str(),
                i64::from(interval),
                playlist.order_mode.as_str(),
                playlist.transition_mode.as_str(),
                i64::from(transition_ms),
                bool_to_int(playlist.pause_timer_on_fullscreen),
                bool_to_int(playlist.update_windows_accent),
                playlist.created_at,
                playlist.updated_at,
            ],
        )?;

        tx.execute(
            "DELETE FROM playlist_entries WHERE playlist_id = ?1",
            params![playlist.id],
        )?;
        for (idx, entry) in playlist.entries.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_entries (
                    playlist_id, sort_index, wallpaper_id, schedule_time_hhmm
                 ) VALUES (?1, ?2, ?3, ?4)",
                params![
                    playlist.id,
                    idx as i64,
                    entry.wallpaper_id,
                    entry.schedule_time_hhmm,
                ],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn set_playlist_entries(
        &mut self,
        playlist_id: &str,
        entries: &[PlaylistEntry],
    ) -> CoreResult<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM playlist_entries WHERE playlist_id = ?1",
            params![playlist_id],
        )?;
        for (idx, entry) in entries.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_entries (
                    playlist_id, sort_index, wallpaper_id, schedule_time_hhmm
                 ) VALUES (?1, ?2, ?3, ?4)",
                params![
                    playlist_id,
                    idx as i64,
                    entry.wallpaper_id,
                    entry.schedule_time_hhmm,
                ],
            )?;
        }
        tx.execute(
            "UPDATE playlists SET updated_at = ?2 WHERE id = ?1",
            params![playlist_id, utc_now_rfc3339()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_playlist(&self, id: &str) -> CoreResult<Option<Playlist>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, trigger_mode, interval_seconds, order_mode,
                    transition_mode, transition_ms, pause_timer_on_fullscreen,
                    update_windows_accent, created_at, updated_at
             FROM playlists
             WHERE id = ?1",
        )?;
        let opt = stmt.query_row(params![id], row_to_playlist).optional()?;
        match opt {
            Some(mut pl) => {
                pl.entries = self.get_playlist_entries(&pl.id)?;
                Ok(Some(pl))
            }
            None => Ok(None),
        }
    }

    pub fn get_playlist_by_name(&self, name: &str) -> CoreResult<Option<Playlist>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, trigger_mode, interval_seconds, order_mode,
                    transition_mode, transition_ms, pause_timer_on_fullscreen,
                    update_windows_accent, created_at, updated_at
             FROM playlists
             WHERE name = ?1 COLLATE NOCASE",
        )?;
        let opt = stmt.query_row(params![name], row_to_playlist).optional()?;
        match opt {
            Some(mut pl) => {
                pl.entries = self.get_playlist_entries(&pl.id)?;
                Ok(Some(pl))
            }
            None => Ok(None),
        }
    }

    pub fn list_playlists(&self) -> CoreResult<Vec<Playlist>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, trigger_mode, interval_seconds, order_mode,
                    transition_mode, transition_ms, pause_timer_on_fullscreen,
                    update_windows_accent, created_at, updated_at
             FROM playlists
             ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], row_to_playlist)?;
        let mut out = Vec::new();
        for row in rows {
            let mut pl = row?;
            pl.entries = self.get_playlist_entries(&pl.id)?;
            out.push(pl);
        }
        Ok(out)
    }

    pub fn delete_playlist(&self, id: &str) -> CoreResult<bool> {
        let deleted = self
            .conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    fn get_playlist_entries(&self, playlist_id: &str) -> CoreResult<Vec<PlaylistEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT playlist_id, sort_index, wallpaper_id, schedule_time_hhmm
             FROM playlist_entries
             WHERE playlist_id = ?1
             ORDER BY sort_index ASC",
        )?;
        let rows = stmt.query_map(params![playlist_id], |row| {
            Ok(PlaylistEntry {
                playlist_id: row.get(0)?,
                sort_index: row.get::<_, i64>(1)? as u32,
                wallpaper_id: row.get(2)?,
                schedule_time_hhmm: row.get(3)?,
            })
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    // ========================================================================
    // Display Profiles CRUD
    // ========================================================================

    pub fn upsert_display_profile(&self, profile: &DisplayProfile) -> CoreResult<()> {
        if profile.name.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "display profile name cannot be empty".into(),
            ));
        }
        let assignments_json = serde_json::to_string(&profile.assignments)?;
        self.conn.execute(
            "INSERT INTO display_profiles (
                id, name, layout_mode, assignments_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                layout_mode = excluded.layout_mode,
                assignments_json = excluded.assignments_json,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.name.trim(),
                profile.layout_mode.as_str(),
                assignments_json,
                profile.created_at,
                profile.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_display_profile(&self, id: &str) -> CoreResult<Option<DisplayProfile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, layout_mode, assignments_json, created_at, updated_at
             FROM display_profiles
             WHERE id = ?1",
        )?;
        Ok(stmt
            .query_row(params![id], row_to_display_profile)
            .optional()?)
    }

    pub fn get_display_profile_by_name(&self, name: &str) -> CoreResult<Option<DisplayProfile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, layout_mode, assignments_json, created_at, updated_at
             FROM display_profiles
             WHERE name = ?1 COLLATE NOCASE",
        )?;
        Ok(stmt
            .query_row(params![name], row_to_display_profile)
            .optional()?)
    }

    pub fn list_display_profiles(&self) -> CoreResult<Vec<DisplayProfile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, layout_mode, assignments_json, created_at, updated_at
             FROM display_profiles
             ORDER BY name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], row_to_display_profile)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_display_profile(&self, id: &str) -> CoreResult<bool> {
        let deleted = self
            .conn
            .execute("DELETE FROM display_profiles WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    // ========================================================================
    // Per-App Rules CRUD
    // ========================================================================

    pub fn upsert_app_rule(&self, rule: &AppRule) -> CoreResult<()> {
        let normalized = rule.process_name.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Err(CoreError::InvalidInput(
                "app rule process_name cannot be empty".into(),
            ));
        }
        if rule.action == PauseAction::LoadProfile && rule.target_profile_id.is_none() {
            return Err(CoreError::InvalidInput(
                "load_profile app rule requires target_profile_id".into(),
            ));
        }
        self.conn.execute(
            "INSERT INTO app_rules (
                id, process_name, condition, action, target_profile_id,
                enabled, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                process_name = excluded.process_name,
                condition = excluded.condition,
                action = excluded.action,
                target_profile_id = excluded.target_profile_id,
                enabled = excluded.enabled,
                updated_at = excluded.updated_at",
            params![
                rule.id,
                normalized,
                rule.condition.as_str(),
                rule.action.as_str(),
                rule.target_profile_id,
                bool_to_int(rule.enabled),
                rule.created_at,
                rule.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_app_rule(&self, id: &str) -> CoreResult<Option<AppRule>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, process_name, condition, action, target_profile_id,
                    enabled, created_at, updated_at
             FROM app_rules
             WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], row_to_app_rule).optional()?)
    }

    pub fn list_app_rules(&self) -> CoreResult<Vec<AppRule>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, process_name, condition, action, target_profile_id,
                    enabled, created_at, updated_at
             FROM app_rules
             ORDER BY process_name ASC, condition ASC",
        )?;
        let rows = stmt.query_map([], row_to_app_rule)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_enabled_app_rules(&self) -> CoreResult<Vec<AppRule>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, process_name, condition, action, target_profile_id,
                    enabled, created_at, updated_at
             FROM app_rules
             WHERE enabled = 1
             ORDER BY process_name ASC, condition ASC",
        )?;
        let rows = stmt.query_map([], row_to_app_rule)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_app_rule(&self, id: &str) -> CoreResult<bool> {
        let deleted = self
            .conn
            .execute("DELETE FROM app_rules WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }

    // ========================================================================
    // Global Hotkey Bindings CRUD
    // ========================================================================

    pub fn upsert_hotkey(&self, binding: &HotkeyBinding) -> CoreResult<()> {
        if binding.virtual_key == 0 {
            return Err(CoreError::InvalidInput(
                "hotkey virtual_key must be non-zero".into(),
            ));
        }
        self.conn.execute(
            "INSERT INTO hotkey_bindings (
                id, action, modifiers_mask, virtual_key, target_id,
                enabled, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                action = excluded.action,
                modifiers_mask = excluded.modifiers_mask,
                virtual_key = excluded.virtual_key,
                target_id = excluded.target_id,
                enabled = excluded.enabled,
                updated_at = excluded.updated_at",
            params![
                binding.id,
                binding.action.as_str(),
                i64::from(binding.modifiers_mask),
                i64::from(binding.virtual_key),
                binding.target_id,
                bool_to_int(binding.enabled),
                binding.created_at,
                binding.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_hotkeys(&self) -> CoreResult<Vec<HotkeyBinding>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, action, modifiers_mask, virtual_key, target_id,
                    enabled, created_at, updated_at
             FROM hotkey_bindings
             ORDER BY action ASC, id ASC",
        )?;
        let rows = stmt.query_map([], row_to_hotkey)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_hotkey(&self, id: &str) -> CoreResult<bool> {
        let deleted = self
            .conn
            .execute("DELETE FROM hotkey_bindings WHERE id = ?1", params![id])?;
        Ok(deleted > 0)
    }
}

// ============================================================================
// Row Mappers & Helpers
// ============================================================================

fn bool_to_int(b: bool) -> i64 {
    if b { 1 } else { 0 }
}

fn int_to_bool(v: i64) -> bool {
    v != 0
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn parse_col_err(col: usize, err: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        col,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            err.to_string(),
        )),
    )
}

fn row_to_wallpaper(row: &Row<'_>) -> rusqlite::Result<Wallpaper> {
    let kind_s: String = row.get(2)?;
    let source_s: String = row.get(15)?;
    let compat_s: String = row.get(16)?;

    Ok(Wallpaper {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: WallpaperKind::from_str(&kind_s).map_err(|e| parse_col_err(2, e))?,
        source_path: row.get(3)?,
        entry_file: row.get(4)?,
        preview_path: row.get(5)?,
        thumbnail_cache_key: row.get(6)?,
        width: row.get::<_, i64>(7)?.max(0) as u32,
        height: row.get::<_, i64>(8)?.max(0) as u32,
        fps: row.get::<_, Option<f64>>(9)?.map(|v| v as f32),
        duration_ms: row.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
        file_size_bytes: row.get::<_, i64>(11)?.max(0) as u64,
        has_audio: int_to_bool(row.get(12)?),
        supports_audio_fft: int_to_bool(row.get(13)?),
        is_favorite: int_to_bool(row.get(14)?),
        import_source: ImportSource::from_str(&source_s).map_err(|e| parse_col_err(15, e))?,
        compat_status: CompatStatus::from_str(&compat_s).map_err(|e| parse_col_err(16, e))?,
        compat_note: row.get(17)?,
        we_workshop_id: row.get(18)?,
        is_missing: int_to_bool(row.get(19)?),
        tags: Vec::new(),
        created_at: row.get(20)?,
        updated_at: row.get(21)?,
        last_used_at: row.get(22)?,
    })
}

fn row_to_property(row: &Row<'_>) -> rusqlite::Result<WallpaperProperty> {
    let prop_type_s: String = row.get(2)?;
    let default_json: String = row.get(5)?;
    let constraints_json: String = row.get(6)?;
    let current_json: String = row.get(7)?;

    Ok(WallpaperProperty {
        wallpaper_id: row.get(0)?,
        prop_key: row.get(1)?,
        prop_type: PropertyType::from_str(&prop_type_s).map_err(|e| parse_col_err(2, e))?,
        label: row.get(3)?,
        sort_order: row.get(4)?,
        default_value: serde_json::from_str(&default_json).map_err(|e| parse_col_err(5, e))?,
        constraints: serde_json::from_str(&constraints_json).map_err(|e| parse_col_err(6, e))?,
        current_value: serde_json::from_str(&current_json).map_err(|e| parse_col_err(7, e))?,
        updated_at: row.get(8)?,
    })
}

fn row_to_playback_override(row: &Row<'_>) -> rusqlite::Result<PlaybackOverride> {
    let alignment_s: String = row.get(1)?;
    Ok(PlaybackOverride {
        wallpaper_id: row.get(0)?,
        alignment: Alignment::from_str(&alignment_s).map_err(|e| parse_col_err(1, e))?,
        position_x: row.get::<_, f64>(2)? as f32,
        position_y: row.get::<_, f64>(3)? as f32,
        playback_rate: row.get::<_, f64>(4)? as f32,
        volume: row.get::<_, i64>(5)?.clamp(0, 100) as u8,
        muted: int_to_bool(row.get(6)?),
        audio_reactivity_gain: row.get::<_, f64>(7)? as f32,
        scheme_color_rgb: [
            row.get::<_, f64>(8)? as f32,
            row.get::<_, f64>(9)? as f32,
            row.get::<_, f64>(10)? as f32,
        ],
        brightness: row.get::<_, f64>(11)? as f32,
        contrast: row.get::<_, f64>(12)? as f32,
        saturation: row.get::<_, f64>(13)? as f32,
        hue_deg: row.get::<_, f64>(14)? as f32,
        updated_at: row.get(15)?,
    })
}

fn row_to_playlist(row: &Row<'_>) -> rusqlite::Result<Playlist> {
    let trigger_s: String = row.get(2)?;
    let order_s: String = row.get(4)?;
    let transition_s: String = row.get(5)?;
    Ok(Playlist {
        id: row.get(0)?,
        name: row.get(1)?,
        trigger_mode: PlaylistTriggerMode::from_str(&trigger_s)
            .map_err(|e| parse_col_err(2, e))?,
        interval_seconds: row.get::<_, i64>(3)?.max(10) as u32,
        order_mode: PlaylistOrderMode::from_str(&order_s).map_err(|e| parse_col_err(4, e))?,
        transition_mode: TransitionMode::from_str(&transition_s)
            .map_err(|e| parse_col_err(5, e))?,
        transition_ms: row.get::<_, i64>(6)?.clamp(0, 5000) as u32,
        pause_timer_on_fullscreen: int_to_bool(row.get(7)?),
        update_windows_accent: int_to_bool(row.get(8)?),
        entries: Vec::new(),
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn row_to_display_profile(row: &Row<'_>) -> rusqlite::Result<DisplayProfile> {
    let layout_s: String = row.get(2)?;
    let assignments_json: String = row.get(3)?;
    let assignments: BTreeMap<String, MonitorAssignment> =
        serde_json::from_str(&assignments_json).map_err(|e| parse_col_err(3, e))?;
    Ok(DisplayProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        layout_mode: LayoutMode::from_str(&layout_s).map_err(|e| parse_col_err(2, e))?,
        assignments,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

fn row_to_app_rule(row: &Row<'_>) -> rusqlite::Result<AppRule> {
    let cond_s: String = row.get(2)?;
    let action_s: String = row.get(3)?;
    Ok(AppRule {
        id: row.get(0)?,
        process_name: row.get(1)?,
        condition: AppRuleCondition::from_str(&cond_s).map_err(|e| parse_col_err(2, e))?,
        action: PauseAction::from_str(&action_s).map_err(|e| parse_col_err(3, e))?,
        target_profile_id: row.get(4)?,
        enabled: int_to_bool(row.get(5)?),
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn row_to_hotkey(row: &Row<'_>) -> rusqlite::Result<HotkeyBinding> {
    let action_s: String = row.get(1)?;
    Ok(HotkeyBinding {
        id: row.get(0)?,
        action: HotkeyAction::from_str(&action_s).map_err(|e| parse_col_err(1, e))?,
        modifiers_mask: row.get::<_, i64>(2)?.max(0) as u32,
        virtual_key: row.get::<_, i64>(3)?.max(0) as u32,
        target_id: row.get(4)?,
        enabled: int_to_bool(row.get(5)?),
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}
