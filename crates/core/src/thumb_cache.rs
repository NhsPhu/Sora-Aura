use std::fs::{self, FileTimes, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{CoreError, CoreResult, atomic_write_bytes};

/// Default disk thumbnail LRU budget: 256 MiB (`architecture.md` §5.1).
pub const DEFAULT_MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EvictionStats {
    pub files_removed: usize,
    pub bytes_freed: u64,
    pub bytes_remaining: u64,
}

/// Content-addressed `blake3` disk LRU cache for pre-scaled wallpaper thumbnails.
#[derive(Debug, Clone)]
pub struct ThumbCache {
    dir: PathBuf,
    max_bytes: u64,
}

impl ThumbCache {
    pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            dir: dir.into(),
            max_bytes,
        }
    }

    pub fn with_default_budget(dir: impl Into<PathBuf>) -> Self {
        Self::new(dir, DEFAULT_MAX_CACHE_BYTES)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn set_max_bytes(&mut self, max_bytes: u64) {
        self.max_bytes = max_bytes;
    }

    /// Computes deterministic 64-char hex `blake3` key from canonical path, mtime (seconds), and size.
    pub fn compute_key(canonical_path: &str, mtime_secs: i64, file_size: u64) -> String {
        let mut hasher = blake3::Hasher::new();
        let path_bytes = canonical_path.as_bytes();
        hasher.update(&(path_bytes.len() as u64).to_le_bytes());
        hasher.update(path_bytes);
        hasher.update(&mtime_secs.to_le_bytes());
        hasher.update(&file_size.to_le_bytes());
        hasher.finalize().to_hex().to_string()
    }

    /// Computes a cache key directly from an existing file's canonical path, mtime, and byte size.
    pub fn compute_key_for_file(path: &Path) -> CoreResult<String> {
        let meta = fs::metadata(path)?;
        let canonical = fs::canonicalize(path)
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .into_owned();
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Ok(Self::compute_key(&canonical, mtime_secs, meta.len()))
    }

    /// Resolves the cache file path for a validated hex key and extension (e.g. `"webp"` or `"jpg"`).
    pub fn path_for_key(&self, key: &str, ext: &str) -> CoreResult<PathBuf> {
        validate_hex_key(key)?;
        let clean_ext = ext.trim_start_matches('.');
        if clean_ext.is_empty()
            || !clean_ext
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() && b.is_ascii_lowercase())
        {
            return Err(CoreError::InvalidInput(format!(
                "invalid thumbnail extension: {ext}"
            )));
        }
        Ok(self.dir.join(format!("{key}.{clean_ext}")))
    }

    /// Looks up a cached thumbnail and touches its modification timestamp for LRU freshness.
    pub fn get(&self, key: &str, ext: &str) -> CoreResult<Option<PathBuf>> {
        let path = self.path_for_key(key, ext)?;
        if !path.is_file() {
            return Ok(None);
        }
        // Best-effort LRU touch via mtime (reliable on Windows even when NTFS atime is disabled).
        if let Ok(file) = OpenOptions::new().write(true).open(&path) {
            let _ = file.set_times(FileTimes::new().set_modified(SystemTime::now()));
        }
        Ok(Some(path))
    }

    /// Atomically writes thumbnail bytes into the cache.
    pub fn put_atomic(&self, key: &str, ext: &str, bytes: &[u8]) -> CoreResult<PathBuf> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path_for_key(key, ext)?;
        atomic_write_bytes(&path, bytes)?;
        Ok(path)
    }

    /// Returns total disk bytes currently occupied by cached thumbnail files (ignoring `.tmp` files).
    pub fn total_bytes(&self) -> CoreResult<u64> {
        let entries = self.collect_entries()?;
        Ok(entries.iter().map(|e| e.size).sum())
    }

    /// Evicts oldest thumbnails (by LRU mtime) down to `<= 90%` of `max_bytes` whenever budget is exceeded.
    pub fn evict_to_budget(&self) -> CoreResult<EvictionStats> {
        let mut entries = self.collect_entries()?;
        let mut total: u64 = entries.iter().map(|e| e.size).sum();
        if total <= self.max_bytes {
            return Ok(EvictionStats {
                files_removed: 0,
                bytes_freed: 0,
                bytes_remaining: total,
            });
        }

        let target_bytes = (self.max_bytes.saturating_mul(9)) / 10;
        // Oldest first; tie-break deterministically by path.
        entries.sort_by(|a, b| a.mtime.cmp(&b.mtime).then_with(|| a.path.cmp(&b.path)));

        let mut files_removed = 0usize;
        let mut bytes_freed = 0u64;

        for entry in entries {
            if total <= target_bytes {
                break;
            }
            if fs::remove_file(&entry.path).is_ok() {
                total = total.saturating_sub(entry.size);
                bytes_freed = bytes_freed.saturating_add(entry.size);
                files_removed += 1;
            }
        }

        if files_removed > 0 {
            tracing::debug!(
                files_removed,
                bytes_freed,
                bytes_remaining = total,
                "evicted LRU thumbnails to budget"
            );
        }

        Ok(EvictionStats {
            files_removed,
            bytes_freed,
            bytes_remaining: total,
        })
    }

    /// Removes all cached thumbnail files (S06 "Clear Cache" action).
    pub fn clear(&self) -> CoreResult<EvictionStats> {
        let entries = self.collect_entries()?;
        let mut files_removed = 0usize;
        let mut bytes_freed = 0u64;
        let mut bytes_remaining = 0u64;

        for entry in entries {
            if fs::remove_file(&entry.path).is_ok() {
                files_removed += 1;
                bytes_freed = bytes_freed.saturating_add(entry.size);
            } else {
                bytes_remaining = bytes_remaining.saturating_add(entry.size);
            }
        }

        Ok(EvictionStats {
            files_removed,
            bytes_freed,
            bytes_remaining,
        })
    }

    fn collect_entries(&self) -> CoreResult<Vec<CacheEntry>> {
        if !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for item in fs::read_dir(&self.dir)? {
            let item = item?;
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("tmp"))
            {
                continue;
            }
            if let Ok(meta) = item.metadata() {
                let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                out.push(CacheEntry {
                    path,
                    size: meta.len(),
                    mtime,
                });
            }
        }
        Ok(out)
    }
}

struct CacheEntry {
    path: PathBuf,
    size: u64,
    mtime: SystemTime,
}

fn validate_hex_key(key: &str) -> CoreResult<()> {
    if key.is_empty()
        || key.len() > 128
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(CoreError::InvalidInput(format!(
            "invalid thumbnail cache key: {key}"
        )));
    }
    Ok(())
}
