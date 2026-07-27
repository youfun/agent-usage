use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cache::{CacheStats, SessionCacheFile, file_fingerprint};
use crate::pricing::{PriceTable, ticks_to_usd};

#[derive(Debug, Error)]
pub enum SessionScanError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenBucket {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cached_read_tokens: u64,
    pub reasoning_tokens: u64,
    pub model_calls: u64,
    /// Server-reported cost in USD ticks (1e10 ticks = $1), if any.
    pub cost_usd_ticks: Option<i64>,
    /// Estimated USD when ticks missing (from price table).
    pub estimated_cost_usd: Option<f64>,
    /// Preferred display cost: ticks if present, else estimate.
    pub cost_usd: Option<f64>,
    pub cost_source: Option<String>,
}

impl TokenBucket {
    fn from_usage(u: &WireUsage) -> Self {
        let mut b = Self {
            input_tokens: u.input_tokens.unwrap_or(0),
            output_tokens: u.output_tokens.unwrap_or(0),
            total_tokens: u.total_tokens.unwrap_or(0),
            cached_read_tokens: u.cached_read_tokens.unwrap_or(0),
            reasoning_tokens: u.reasoning_tokens.unwrap_or(0),
            model_calls: u.model_calls.unwrap_or(0),
            cost_usd_ticks: u.cost_usd_ticks,
            estimated_cost_usd: None,
            cost_usd: None,
            cost_source: None,
        };
        if b.total_tokens == 0 {
            b.total_tokens = b.input_tokens.saturating_add(b.output_tokens);
        }
        if let Some(ticks) = b.cost_usd_ticks {
            b.cost_usd = Some(ticks_to_usd(ticks));
            b.cost_source = Some("server_ticks".into());
        }
        b
    }

    fn apply_estimate(&mut self, prices: &PriceTable, model_id: &str) {
        if self.cost_usd.is_some() {
            return;
        }
        if let Some(est) = prices.estimate(
            model_id,
            self.input_tokens,
            self.cached_read_tokens,
            self.output_tokens,
        ) {
            self.estimated_cost_usd = Some(est.usd);
            self.cost_usd = Some(est.usd);
            self.cost_source = Some("price_table".into());
        }
    }

    fn merge_add(&mut self, other: &TokenBucket) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        self.cached_read_tokens = self
            .cached_read_tokens
            .saturating_add(other.cached_read_tokens);
        self.reasoning_tokens = self
            .reasoning_tokens
            .saturating_add(other.reasoning_tokens);
        self.model_calls = self.model_calls.saturating_add(other.model_calls);
        self.cost_usd_ticks = match (self.cost_usd_ticks, other.cost_usd_ticks) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        self.estimated_cost_usd = sum_opt_f64(self.estimated_cost_usd, other.estimated_cost_usd);
        self.cost_usd = sum_opt_f64(self.cost_usd, other.cost_usd);
        if self.cost_usd_ticks.is_some() {
            self.cost_source = Some("server_ticks".into());
            if let Some(t) = self.cost_usd_ticks {
                self.cost_usd = Some(ticks_to_usd(t));
            }
        } else if self.cost_usd.is_some() {
            self.cost_source = Some("mixed_or_price_table".into());
        }
    }
}

fn sum_opt_f64(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenTotals {
    pub totals: TokenBucket,
    pub by_model: BTreeMap<String, TokenBucket>,
    pub sessions: u64,
    pub turns: u64,
    /// Session files served from disk cache (mtime+size match).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_hits: u64,
    /// Session files re-parsed from `updates.jsonl`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_misses: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    cached_read_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
    model_calls: Option<u64>,
    cost_usd_ticks: Option<i64>,
    #[serde(default)]
    model_usage: BTreeMap<String, WireUsageModel>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireUsageModel {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    cached_read_tokens: Option<u64>,
    reasoning_tokens: Option<u64>,
    model_calls: Option<u64>,
    cost_usd_ticks: Option<i64>,
}

impl From<&WireUsageModel> for WireUsage {
    fn from(m: &WireUsageModel) -> Self {
        Self {
            input_tokens: m.input_tokens,
            output_tokens: m.output_tokens,
            total_tokens: m.total_tokens,
            cached_read_tokens: m.cached_read_tokens,
            reasoning_tokens: m.reasoning_tokens,
            model_calls: m.model_calls,
            cost_usd_ticks: m.cost_usd_ticks,
            model_usage: BTreeMap::new(),
        }
    }
}

/// Last cumulative usage snapshot for one session file.
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub last_ts: Option<DateTime<Utc>>,
    pub totals: TokenBucket,
    pub by_model: BTreeMap<String, TokenBucket>,
    pub turns: u64,
}

/// Options for [`scan_sessions`].
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Only include sessions whose last activity is >= this time (UTC).
    pub since: Option<DateTime<Utc>>,
    /// Path to session cache JSON. `None` disables cache.
    pub cache_path: Option<PathBuf>,
}

/// Scan sessions directory. For each session, keep the **last** `turn_completed`
/// usage snapshot (cumulative), then sum sessions that fall in the filter window.
///
/// When `cache_path` is set, entries with unchanged `(mtime, size)` are reused
/// without re-reading the full `updates.jsonl`.
pub fn scan_sessions(
    sessions_dir: &Path,
    prices: &PriceTable,
    opts: &ScanOptions,
) -> Result<TokenTotals, SessionScanError> {
    let mut out = TokenTotals::default();
    if !sessions_dir.is_dir() {
        return Ok(out);
    }

    let mut updates_files = Vec::new();
    collect_updates_jsonl(sessions_dir, &mut updates_files)?;

    let mut cache = opts
        .cache_path
        .as_ref()
        .map(|p| SessionCacheFile::load(p))
        .unwrap_or_default();
    let mut stats = CacheStats::default();
    let mut dirty = false;

    for path in &updates_files {
        let snap = match load_session_snapshot(path, &mut cache, &mut stats, &mut dirty)? {
            Some(s) => s,
            None => continue,
        };

        if let Some(since) = opts.since {
            match snap.last_ts {
                Some(ts) if ts >= since => {}
                _ => continue,
            }
        }

        out.sessions += 1;
        out.turns = out.turns.saturating_add(snap.turns);

        let mut session_totals = snap.totals;
        let mut session_models = snap.by_model;

        if session_models.is_empty() {
            session_totals.apply_estimate(prices, "grok-4.5");
        } else {
            let mut est_sum = 0.0;
            let mut any_est = false;
            for (model, bucket) in session_models.iter_mut() {
                bucket.apply_estimate(prices, model);
                if let Some(c) = bucket.cost_usd {
                    est_sum += c;
                    any_est = true;
                }
                out.by_model
                    .entry(model.clone())
                    .or_default()
                    .merge_add(bucket);
            }
            if session_totals.cost_usd.is_none() && any_est {
                session_totals.estimated_cost_usd = Some(est_sum);
                session_totals.cost_usd = Some(est_sum);
                session_totals.cost_source = Some("price_table".into());
            }
        }

        out.totals.merge_add(&session_totals);
    }

    if out.totals.cost_usd_ticks.is_some() {
        out.totals.cost_source = Some("server_ticks".into());
        if let Some(t) = out.totals.cost_usd_ticks {
            out.totals.cost_usd = Some(ticks_to_usd(t));
        }
    }

    out.cache_hits = stats.hits;
    out.cache_misses = stats.misses;

    if let Some(cache_path) = &opts.cache_path {
        if dirty || !updates_files.is_empty() {
            cache.retain_paths(&updates_files);
            // Always save after a scan that used cache path so prune sticks.
            if let Err(e) = cache.save(cache_path) {
                tracing::warn!(error = %e, path = %cache_path.display(), "failed to write usage cache");
            }
        }
    }

    Ok(out)
}

fn load_session_snapshot(
    path: &Path,
    cache: &mut SessionCacheFile,
    stats: &mut CacheStats,
    dirty: &mut bool,
) -> Result<Option<SessionSnapshot>, SessionScanError> {
    let (mtime_ms, size) = match file_fingerprint(path) {
        Ok(fp) => fp,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    if let Some(hit) = cache.lookup(path, mtime_ms, size) {
        stats.hits += 1;
        return Ok(Some(hit));
    }

    stats.misses += 1;
    let Some(snap) = read_session_last_usage(path)? else {
        return Ok(None);
    };
    cache.store(path, mtime_ms, size, &snap);
    *dirty = true;
    Ok(Some(snap))
}

fn collect_updates_jsonl(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), SessionScanError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_updates_jsonl(&path, out)?;
        } else if path.file_name().and_then(|s| s.to_str()) == Some("updates.jsonl") {
            out.push(path);
        }
    }
    Ok(())
}

fn read_session_last_usage(path: &Path) -> Result<Option<SessionSnapshot>, SessionScanError> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut last: Option<SessionSnapshot> = None;

    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let update = v
            .pointer("/params/update")
            .cloned()
            .or_else(|| v.get("update").cloned());
        let Some(update) = update else { continue };
        let session_update = update.get("sessionUpdate").and_then(|x| x.as_str());
        if session_update != Some("turn_completed") {
            continue;
        }
        let Some(usage_val) = update.get("usage") else {
            continue;
        };
        let Ok(usage) = serde_json::from_value::<WireUsage>(usage_val.clone()) else {
            continue;
        };

        let ts = v.get("timestamp").and_then(parse_timestamp);

        let mut by_model = BTreeMap::new();
        for (model, m) in &usage.model_usage {
            let wu = WireUsage::from(m);
            by_model.insert(model.clone(), TokenBucket::from_usage(&wu));
        }
        let totals = TokenBucket::from_usage(&usage);
        let turns = usage.model_calls.unwrap_or(1);

        last = Some(SessionSnapshot {
            last_ts: ts.or_else(|| last.as_ref().and_then(|s| s.last_ts)),
            totals,
            by_model,
            turns,
        });
    }

    Ok(last)
}

fn parse_timestamp(v: &serde_json::Value) -> Option<DateTime<Utc>> {
    if let Some(n) = v.as_i64() {
        if n > 1_000_000_000_000 {
            return Utc.timestamp_millis_opt(n).single();
        }
        return Utc.timestamp_opt(n, 0).single();
    }
    if let Some(s) = v.as_str() {
        return DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&Utc));
    }
    None
}

/// Start of local calendar day as UTC.
pub fn start_of_local_day() -> DateTime<Utc> {
    let local = Local::now().date_naive();
    local
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

/// Start of local calendar month as UTC.
pub fn start_of_local_month() -> DateTime<Utc> {
    let local = Local::now().date_naive();
    let first = chrono::NaiveDate::from_ymd_opt(local.year(), local.month(), 1)
        .unwrap_or(local);
    first
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(Local)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

/// Parse RFC3339 / ISO timestamps from billing or session logs.
pub fn parse_rfc3339_utc(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|| {
            // Some servers omit offset; try appending Z.
            DateTime::parse_from_rfc3339(&format!("{s}Z"))
                .ok()
                .map(|dt| dt.with_timezone(&Utc))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use tempfile::tempdir;

    fn write_sample(path: &Path) {
        let mut f = File::create(path).unwrap();
        f.write_all(
            br#"{"timestamp":1700000000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":10000000000,"modelUsage":{"grok-4.5":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":10000000000}}}}}}
"#,
        )
        .unwrap();
        f.write_all(
            br#"{"timestamp":1700001000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":250,"outputTokens":30,"cachedReadTokens":50,"modelCalls":2,"costUsdTicks":25000000000,"modelUsage":{"grok-4.5":{"inputTokens":250,"outputTokens":30,"cachedReadTokens":50,"modelCalls":2,"costUsdTicks":25000000000}}}}}}
"#,
        )
        .unwrap();
    }

    #[test]
    fn reads_last_turn_completed() {
        let dir = tempdir().unwrap();
        let sess = dir.path().join("s1");
        fs::create_dir_all(&sess).unwrap();
        write_sample(&sess.join("updates.jsonl"));

        let prices = PriceTable::embedded();
        let totals = scan_sessions(
            dir.path(),
            &prices,
            &ScanOptions {
                since: None,
                cache_path: None,
            },
        )
        .unwrap();
        assert_eq!(totals.sessions, 1);
        assert_eq!(totals.totals.input_tokens, 250);
        assert_eq!(totals.totals.output_tokens, 30);
        assert!((totals.totals.cost_usd.unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(totals.cache_hits, 0);
        assert_eq!(totals.cache_misses, 1);
    }

    #[test]
    fn cache_hit_on_second_scan() {
        let dir = tempdir().unwrap();
        let sess = dir.path().join("s1");
        fs::create_dir_all(&sess).unwrap();
        write_sample(&sess.join("updates.jsonl"));
        let cache_path = dir.path().join("cache.json");
        let prices = PriceTable::embedded();
        let opts = ScanOptions {
            since: None,
            cache_path: Some(cache_path.clone()),
        };

        let first = scan_sessions(dir.path(), &prices, &opts).unwrap();
        assert_eq!(first.cache_misses, 1);
        assert_eq!(first.cache_hits, 0);
        assert!(cache_path.is_file());

        let second = scan_sessions(dir.path(), &prices, &opts).unwrap();
        assert_eq!(second.cache_hits, 1);
        assert_eq!(second.cache_misses, 0);
        assert_eq!(second.totals.input_tokens, first.totals.input_tokens);
    }
}
