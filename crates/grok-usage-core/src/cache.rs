//! Lightweight on-disk cache for per-session usage snapshots.
//!
//! Keyed by absolute path of `updates.jsonl`. A hit requires matching
//! `mtime_ms` + `size` so we never serve stale totals after Grok appends.
//!
//! Cache stores **per-turn** rows (v2+). Time windows are applied at scan time.
//!
//! Same file also holds optional tray UI prefs (`uiLocale`) so we do not invent
//! a second storage path under `~/.grok`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::sessions::{SessionSnapshot, TurnUsage};

/// Bump when on-disk shape changes (invalidates session entries).
/// UI prefs (`uiLocale`) are preserved across version bumps when possible.
pub const CACHE_VERSION: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCacheFile {
    pub version: u32,
    /// Absolute path string → entry.
    #[serde(default)]
    pub sessions: BTreeMap<String, CachedSession>,
    /// Tray UI locale override: `"en"` | `"zh"` | `"ja"`.
    /// Absent / `None` → follow system language until the user switches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_locale: Option<String>,
}

impl Default for SessionCacheFile {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            sessions: BTreeMap::new(),
            ui_locale: None,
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
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        // Always try to keep uiLocale even when session payload is stale/invalid.
        let preserved_locale = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|v| {
                v.get("uiLocale")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            });

        match serde_json::from_str::<SessionCacheFile>(&raw) {
            Ok(mut c) if c.version == CACHE_VERSION => {
                if c.ui_locale.is_none() {
                    c.ui_locale = preserved_locale;
                }
                c
            }
            Ok(c) => {
                // Session entries obsolete; keep UI prefs.
                Self {
                    version: CACHE_VERSION,
                    sessions: BTreeMap::new(),
                    ui_locale: c.ui_locale.or(preserved_locale),
                }
            }
            Err(_) => Self {
                version: CACHE_VERSION,
                sessions: BTreeMap::new(),
                ui_locale: preserved_locale,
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

/// Read tray UI locale from the existing usage-cache file (no extra path).
pub fn load_ui_locale(cache_path: &Path) -> Option<String> {
    SessionCacheFile::load(cache_path).ui_locale
}

/// Persist tray UI locale into the same usage-cache file (preserves sessions).
pub fn save_ui_locale(cache_path: &Path, locale: &str) -> std::io::Result<()> {
    let mut cache = SessionCacheFile::load(cache_path);
    cache.ui_locale = Some(locale.to_string());
    cache.save(cache_path)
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn ui_locale_survives_version_mismatch() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        fs::write(
            &path,
            r#"{"version":1,"sessions":{},"uiLocale":"ja"}"#,
        )
        .unwrap();
        let c = SessionCacheFile::load(&path);
        assert_eq!(c.version, CACHE_VERSION);
        assert!(c.sessions.is_empty());
        assert_eq!(c.ui_locale.as_deref(), Some("ja"));
    }

    #[test]
    fn save_ui_locale_preserves_sessions() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sessions.json");
        let mut c = SessionCacheFile::default();
        c.sessions.insert(
            "/tmp/x".into(),
            CachedSession {
                mtime_ms: 1,
                size: 2,
                last_ts: None,
                turns: vec![],
            },
        );
        c.save(&path).unwrap();
        save_ui_locale(&path, "zh").unwrap();
        let again = SessionCacheFile::load(&path);
        assert_eq!(again.ui_locale.as_deref(), Some("zh"));
        assert!(again.sessions.contains_key("/tmp/x"));
    }
}
