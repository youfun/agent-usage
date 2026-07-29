//! Lightweight on-disk cache for per-session usage snapshots.
//!
//! Keyed by absolute path of `updates.jsonl`. A hit requires matching
//! `mtime_ms` + `size` so we never serve stale totals after Grok appends.
//!
//! Cache stores **per-turn** rows (v2+). Time windows are applied at scan time.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::sessions::{SessionSnapshot, TurnUsage};

/// Bump when on-disk shape changes (invalidates old caches).
pub const CACHE_VERSION: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCacheFile {
    pub version: u32,
    /// Absolute path string → entry.
    #[serde(default)]
    pub sessions: BTreeMap<String, CachedSession>,
}

impl Default for SessionCacheFile {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            sessions: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedSession {
    pub mtime_ms: u64,
    pub size: u64,
    pub last_ts: Option<DateTime<Utc>>,
    /// Per-turn usage (v2). Empty when only legacy fields were present.
    #[serde(default)]
    pub turns: Vec<TurnUsage>,
}

#[derive(Debug, Clone, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
}

impl SessionCacheFile {
    pub fn load(path: &Path) -> Self {
        let Ok(file) = File::open(path) else {
            return Self {
                version: CACHE_VERSION,
                sessions: BTreeMap::new(),
            };
        };
        let reader = BufReader::new(file);
        match serde_json::from_reader::<_, SessionCacheFile>(reader) {
            Ok(c) if c.version == CACHE_VERSION => c,
            // v1 stored last-turn-only totals; force full reparse.
            _ => Self {
                version: CACHE_VERSION,
                sessions: BTreeMap::new(),
            },
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        {
            let file = File::create(&tmp)?;
            let writer = BufWriter::new(file);
            serde_json::to_writer(writer, self).map_err(std::io::Error::other)?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn lookup(&self, path: &Path, mtime_ms: u64, size: u64) -> Option<SessionSnapshot> {
        let key = path_key(path);
        let entry = self.sessions.get(&key)?;
        if entry.mtime_ms == mtime_ms && entry.size == size {
            Some(SessionSnapshot {
                last_ts: entry.last_ts,
                turns: entry.turns.clone(),
            })
        } else {
            None
        }
    }

    pub fn store(&mut self, path: &Path, mtime_ms: u64, size: u64, snap: &SessionSnapshot) {
        let key = path_key(path);
        self.sessions.insert(
            key,
            CachedSession {
                mtime_ms,
                size,
                last_ts: snap.last_ts,
                turns: snap.turns.clone(),
            },
        );
    }

    /// Drop entries whose files no longer exist among the scanned set.
    pub fn retain_paths(&mut self, live: &[PathBuf]) {
        let live_keys: std::collections::HashSet<String> =
            live.iter().map(|p| path_key(p)).collect();
        self.sessions.retain(|k, _| live_keys.contains(k));
    }
}

fn path_key(path: &Path) -> String {
    // Prefer canonical absolute path for stable keys across runs.
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// File fingerprint used for cache invalidation.
pub fn file_fingerprint(path: &Path) -> std::io::Result<(u64, u64)> {
    let meta = fs::metadata(path)?;
    let size = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok((mtime_ms, size))
}
