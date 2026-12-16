PRAGMA foreign_keys = ON;

-- 1. Core wallpaper library items (S01, S03, S09)
CREATE TABLE IF NOT EXISTS wallpapers (
    id                  TEXT PRIMARY KEY NOT NULL, -- UUID v4
    title               TEXT NOT NULL CHECK (length(trim(title)) > 0),
    kind                TEXT NOT NULL CHECK (kind IN ('video', 'wgsl_shader', 'animated_image', 'static_image')),
    source_path         TEXT NOT NULL UNIQUE,      -- Canonicalized Windows path (folder or file)
    entry_file          TEXT NOT NULL,             -- Actual media/wgsl file path
    preview_path        TEXT,                      -- Source preview image if provided (e.g. project.json preview)
    thumbnail_cache_key TEXT,                      -- blake3 hex key into cache/thumbs/
    width               INTEGER NOT NULL DEFAULT 0 CHECK (width >= 0),
    height              INTEGER NOT NULL DEFAULT 0 CHECK (height >= 0),
    fps                 REAL CHECK (fps IS NULL OR fps > 0),
    duration_ms         INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
    file_size_bytes     INTEGER NOT NULL DEFAULT 0 CHECK (file_size_bytes >= 0),
    has_audio           INTEGER NOT NULL DEFAULT 0 CHECK (has_audio IN (0, 1)),
    supports_audio_fft  INTEGER NOT NULL DEFAULT 0 CHECK (supports_audio_fft IN (0, 1)),
    is_favorite         INTEGER NOT NULL DEFAULT 0 CHECK (is_favorite IN (0, 1)),
    import_source       TEXT NOT NULL CHECK (import_source IN ('local_file', 'we_project_json', 'bundled')),
    compat_status       TEXT NOT NULL DEFAULT 'supported'
                        CHECK (compat_status IN ('supported', 'partial', 'unsupported')),
    compat_note         TEXT,
    we_workshop_id      TEXT,
    is_missing          INTEGER NOT NULL DEFAULT 0 CHECK (is_missing IN (0, 1)),
    created_at          TEXT NOT NULL,             -- UTC RFC-3339
    updated_at          TEXT NOT NULL,             -- UTC RFC-3339
    last_used_at        TEXT                       -- UTC RFC-3339
);
CREATE INDEX IF NOT EXISTS idx_wallpapers_kind       ON wallpapers (kind);
CREATE INDEX IF NOT EXISTS idx_wallpapers_favorite   ON wallpapers (is_favorite, last_used_at DESC);
CREATE INDEX IF NOT EXISTS idx_wallpapers_created    ON wallpapers (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_wallpapers_last_used  ON wallpapers (last_used_at DESC);
CREATE INDEX IF NOT EXISTS idx_wallpapers_title      ON wallpapers (title COLLATE NOCASE);

-- 2. Normalized wallpaper tags for instant facet filtering (S01)
CREATE TABLE IF NOT EXISTS wallpaper_tags (
    wallpaper_id        TEXT NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
    tag                 TEXT NOT NULL CHECK (length(trim(tag)) > 0),
    PRIMARY KEY (wallpaper_id, tag)
);
CREATE INDEX IF NOT EXISTS idx_wallpaper_tags_tag ON wallpaper_tags (tag COLLATE NOCASE);

-- 3. Per-wallpaper dynamic properties from project.json or WGSL metadata (S03)
CREATE TABLE IF NOT EXISTS wallpaper_properties (
    wallpaper_id        TEXT NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
    prop_key            TEXT NOT NULL,
    prop_type           TEXT NOT NULL CHECK (prop_type IN ('color', 'slider', 'bool', 'combo', 'text', 'file')),
    label               TEXT NOT NULL,
    sort_order          INTEGER NOT NULL DEFAULT 0,
    default_value_json  TEXT NOT NULL,             -- e.g. [0.18, 0.83, 0.75] for WE 0..1 RGB color
    constraints_json    TEXT NOT NULL DEFAULT '{}',-- e.g. {"min":0.0,"max":2.0,"step":0.05,"options":[...]}
    current_value_json  TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    PRIMARY KEY (wallpaper_id, prop_key)
);
CREATE INDEX IF NOT EXISTS idx_wallpaper_props_order ON wallpaper_properties (wallpaper_id, sort_order);

-- 4. Per-wallpaper playback, alignment, audio & color grading overrides (S03)
CREATE TABLE IF NOT EXISTS playback_overrides (
    wallpaper_id          TEXT PRIMARY KEY NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
    alignment             TEXT NOT NULL DEFAULT 'cover'
                          CHECK (alignment IN ('cover', 'contain', 'stretch', 'center')),
    position_x            REAL NOT NULL DEFAULT 0.0 CHECK (position_x BETWEEN -1.0 AND 1.0),
    position_y            REAL NOT NULL DEFAULT 0.0 CHECK (position_y BETWEEN -1.0 AND 1.0),
    playback_rate         REAL NOT NULL DEFAULT 1.0 CHECK (playback_rate BETWEEN 0.25 AND 2.0),
    volume                INTEGER NOT NULL DEFAULT 50 CHECK (volume BETWEEN 0 AND 100),
    muted                 INTEGER NOT NULL DEFAULT 0 CHECK (muted IN (0, 1)),
    audio_reactivity_gain REAL NOT NULL DEFAULT 1.0 CHECK (audio_reactivity_gain BETWEEN 0.0 AND 4.0),
    scheme_color_r        REAL NOT NULL DEFAULT 0.176 CHECK (scheme_color_r BETWEEN 0.0 AND 1.0),
    scheme_color_g        REAL NOT NULL DEFAULT 0.831 CHECK (scheme_color_g BETWEEN 0.0 AND 1.0),
    scheme_color_b        REAL NOT NULL DEFAULT 0.749 CHECK (scheme_color_b BETWEEN 0.0 AND 1.0),
    brightness            REAL NOT NULL DEFAULT 1.0 CHECK (brightness BETWEEN 0.2 AND 2.0),
    contrast              REAL NOT NULL DEFAULT 1.0 CHECK (contrast BETWEEN 0.2 AND 2.0),
    saturation            REAL NOT NULL DEFAULT 1.0 CHECK (saturation BETWEEN 0.0 AND 2.0),
    hue_deg               REAL NOT NULL DEFAULT 0.0 CHECK (hue_deg BETWEEN -180.0 AND 180.0),
    updated_at            TEXT NOT NULL
);

-- 5. Named wallpaper playlists & scheduling rules (S07)
CREATE TABLE IF NOT EXISTS playlists (
    id                        TEXT PRIMARY KEY NOT NULL,
    name                      TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0),
    trigger_mode              TEXT NOT NULL DEFAULT 'timer'
                              CHECK (trigger_mode IN ('timer', 'time_of_day', 'login', 'on_pause')),
    interval_seconds          INTEGER NOT NULL DEFAULT 900 CHECK (interval_seconds >= 10),
    order_mode                TEXT NOT NULL DEFAULT 'sequential'
                              CHECK (order_mode IN ('sequential', 'random')),
    transition_mode           TEXT NOT NULL DEFAULT 'fade'
                              CHECK (transition_mode IN ('none', 'fade')),
    transition_ms             INTEGER NOT NULL DEFAULT 600 CHECK (transition_ms BETWEEN 0 AND 5000),
    pause_timer_on_fullscreen INTEGER NOT NULL DEFAULT 1 CHECK (pause_timer_on_fullscreen IN (0, 1)),
    update_windows_accent     INTEGER NOT NULL DEFAULT 0 CHECK (update_windows_accent IN (0, 1)),
    created_at                TEXT NOT NULL,
    updated_at                TEXT NOT NULL
);

-- 6. Ordered entries inside a playlist (S07)
CREATE TABLE IF NOT EXISTS playlist_entries (
    playlist_id          TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    sort_index           INTEGER NOT NULL CHECK (sort_index >= 0),
    wallpaper_id         TEXT NOT NULL REFERENCES wallpapers(id) ON DELETE CASCADE,
    schedule_time_hhmm   TEXT CHECK (schedule_time_hhmm IS NULL OR schedule_time_hhmm GLOB '[0-2][0-9]:[0-5][0-9]'),
    PRIMARY KEY (playlist_id, sort_index)
);
CREATE INDEX IF NOT EXISTS idx_playlist_entries_wp ON playlist_entries (wallpaper_id);

-- 7. Saved multi-monitor Display Profiles (S02, S08)
CREATE TABLE IF NOT EXISTS display_profiles (
    id                   TEXT PRIMARY KEY NOT NULL,
    name                 TEXT NOT NULL UNIQUE CHECK (length(trim(name)) > 0),
    layout_mode          TEXT NOT NULL CHECK (layout_mode IN ('per_display', 'span', 'clone')),
    assignments_json     TEXT NOT NULL,            -- JSON map: monitor_key -> {wallpaper_id, playlist_id, muted}
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL
);

-- 8. Per-application override rules (S05, v1.1)
CREATE TABLE IF NOT EXISTS app_rules (
    id                   TEXT PRIMARY KEY NOT NULL,
    process_name         TEXT NOT NULL CHECK (length(trim(process_name)) > 0), -- normalized lowercase e.g. "cs2.exe"
    condition            TEXT NOT NULL CHECK (condition IN ('running', 'focused', 'maximized', 'fullscreen', 'playing_audio')),
    action               TEXT NOT NULL CHECK (action IN ('keep_running', 'mute', 'pause', 'stop_free_memory', 'load_profile')),
    target_profile_id    TEXT REFERENCES display_profiles(id) ON DELETE SET NULL,
    enabled              INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    UNIQUE (process_name, condition),
    CHECK (action != 'load_profile' OR target_profile_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_app_rules_enabled ON app_rules (enabled, process_name);

-- 9. Global Windows hotkey bindings (S06, v1.1)
CREATE TABLE IF NOT EXISTS hotkey_bindings (
    id                   TEXT PRIMARY KEY NOT NULL,
    action               TEXT NOT NULL CHECK (action IN ('toggle_pause', 'toggle_mute', 'next_wallpaper', 'toggle_desktop_icons', 'load_profile')),
    modifiers_mask       INTEGER NOT NULL CHECK (modifiers_mask >= 0), -- Win32 MOD_ALT/MOD_CONTROL/MOD_SHIFT/MOD_WIN
    virtual_key          INTEGER NOT NULL CHECK (virtual_key > 0),     -- Win32 VK_*
    target_id            TEXT,                                         -- profile_id when action='load_profile'
    enabled              INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    UNIQUE (modifiers_mask, virtual_key)
);
