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
    /// Grok Build fail-closed: incomplete/partial bills must not show or invent $.
    /// Matches `PromptUsage::scrub_untrustworthy_costs`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cost_untrustworthy: bool,
    /// Wire `usageIsIncomplete` on this row (or folded from children).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub usage_is_incomplete: bool,
    /// Wire `costIsPartial` on this row (or folded from children).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cost_is_partial: bool,
}

impl TokenBucket {
    fn from_usage(u: &WireUsage) -> Self {
        // Official: ticks ≤ 0 are unreported, not free.
        let ticks = u.cost_usd_ticks.filter(|&t| t > 0);
        let mut b = Self {
            input_tokens: u.input_tokens.unwrap_or(0),
            output_tokens: u.output_tokens.unwrap_or(0),
            total_tokens: u.total_tokens.unwrap_or(0),
            cached_read_tokens: u.cached_read_tokens.unwrap_or(0),
            reasoning_tokens: u.reasoning_tokens.unwrap_or(0),
            model_calls: u.model_calls.unwrap_or(0),
            cost_usd_ticks: ticks,
            estimated_cost_usd: None,
            cost_usd: None,
            cost_source: None,
            cost_untrustworthy: false,
            usage_is_incomplete: u.usage_is_incomplete,
            cost_is_partial: u.cost_is_partial,
        };
        if b.total_tokens == 0 {
            b.total_tokens = b.input_tokens.saturating_add(b.output_tokens);
        }
        if let Some(t) = b.cost_usd_ticks {
            b.cost_usd = Some(ticks_to_usd(t));
            b.cost_source = Some("server_ticks".into());
        }
        b
    }

    fn is_empty(&self) -> bool {
        self.input_tokens == 0
            && self.output_tokens == 0
            && self.cached_read_tokens == 0
            && self.reasoning_tokens == 0
            && self.model_calls == 0
            && self.cost_usd_ticks.unwrap_or(0) == 0
    }

    /// Drop $ when incomplete or partial — tokens stay; never invent price_table $.
    fn scrub_untrustworthy_costs(&mut self) {
        if !(self.usage_is_incomplete || self.cost_is_partial) {
            return;
        }
        self.cost_usd_ticks = None;
        self.estimated_cost_usd = None;
        self.cost_usd = None;
        self.cost_source = Some("scrubbed_untrustworthy".into());
        self.cost_untrustworthy = true;
    }

    fn apply_estimate(&mut self, prices: &PriceTable, model_id: &str) {
        // Fail-closed: absence of cost after scrub means unknown, not free.
        if self.cost_usd.is_some() || self.cost_untrustworthy {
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
        self.usage_is_incomplete = self.usage_is_incomplete || other.usage_is_incomplete;
        self.cost_is_partial = self.cost_is_partial || other.cost_is_partial;
        self.cost_untrustworthy = self.cost_untrustworthy || other.cost_untrustworthy;

        // Scrubbed rows already have cost fields cleared; remaining ticks are trustworthy.
        self.cost_usd_ticks = match (self.cost_usd_ticks, other.cost_usd_ticks) {
            (Some(a), Some(b)) => Some(a.saturating_add(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        self.estimated_cost_usd = sum_opt_f64(self.estimated_cost_usd, other.estimated_cost_usd);

        if let Some(t) = self.cost_usd_ticks {
            self.cost_usd = Some(ticks_to_usd(t));
            self.cost_source = if self.cost_untrustworthy {
                // Window mixed trustworthy + scrubbed turns.
                Some("server_ticks_partial_window".into())
            } else {
                Some("server_ticks".into())
            };
        } else if let Some(c) = self.estimated_cost_usd {
            self.cost_usd = Some(c);
            self.cost_source = Some("mixed_or_price_table".into());
        } else if self.cost_untrustworthy {
            self.cost_usd = None;
            self.cost_source = Some("scrubbed_untrustworthy".into());
        } else {
            self.cost_usd = None;
            self.cost_source = None;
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
    /// Number of `turn_completed` events included (not model_calls).
    pub turns: u64,
    /// Turns where cost was scrubbed (`usageIsIncomplete` / `costIsPartial`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turns_cost_scrubbed: u64,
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
    cost_is_partial: bool,
    #[serde(default, rename = "usageIsIncomplete")]
    usage_is_incomplete: bool,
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
    #[serde(default)]
    cost_is_partial: bool,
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
            cost_is_partial: m.cost_is_partial,
            usage_is_incomplete: false,
            model_usage: BTreeMap::new(),
        }
    }
}

/// One `turn_completed` usage event (per-turn, **not** session-cumulative).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUsage {
    pub ts: Option<DateTime<Utc>>,
    pub totals: TokenBucket,
    #[serde(default)]
    pub by_model: BTreeMap<String, TokenBucket>,
}

/// Parsed session: every non-empty `turn_completed` usage row.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub last_ts: Option<DateTime<Utc>>,
    /// Per-turn usage rows (Grok Build reports **this turn**, not a running total).
    #[serde(default)]
    pub turns: Vec<TurnUsage>,
}

/// Options for [`scan_sessions`].
#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Include turns with `ts >= since` (UTC). Turns without a timestamp are skipped when set.
    pub since: Option<DateTime<Utc>>,
    /// Include turns with `ts < until` (UTC). `None` = no upper bound.
    pub until: Option<DateTime<Utc>>,
    /// Path to session cache JSON. `None` disables cache.
    pub cache_path: Option<PathBuf>,
}

fn turn_in_window(ts: Option<DateTime<Utc>>, opts: &ScanOptions) -> bool {
    let Some(ts) = ts else {
        // No timestamp: only include when no time filter is active.
        return opts.since.is_none() && opts.until.is_none();
    };
    if let Some(since) = opts.since {
        if ts < since {
            return false;
        }
    }
    if let Some(until) = opts.until {
        if ts >= until {
            return false;
        }
    }
    true
}

/// Scan sessions directory. For each session, **sum every** `turn_completed.usage`
/// (each event is that turn's usage, not a session cumulative total), keeping only
/// turns whose timestamp falls in `[since, until)`.
///
/// # Upstream (Grok Build)
///
/// Official CLI freezes **prompt** ledger usage onto each durable
/// `TurnCompleted` — not a running session total. Session lifetime billing lives
/// only in memory (`session_usage`) and is not written to `updates.jsonl`.
/// Reconstructing cost therefore requires summing all turns in the window.
///
/// Tracked against open-source [xai-org/grok-build](https://github.com/xai-org/grok-build);
/// see repo `docs/UPSTREAM.md` and `upstream.json` for the verified commit and
/// file permalinks (`UsageLedger`, `PromptUsage`, `freeze_prompt_usage`).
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

        let mut session_included = false;
        let mut session_totals = TokenBucket::default();
        let mut session_models: BTreeMap<String, TokenBucket> = BTreeMap::new();
        let mut turn_count = 0u64;

        for turn in &snap.turns {
            if !turn_in_window(turn.ts, opts) {
                continue;
            }

            session_included = true;
            turn_count = turn_count.saturating_add(1);

            let mut turn_totals = turn.totals.clone();
            let mut turn_models = turn.by_model.clone();

            // Fail-closed cost scrub (official PromptUsage policy).
            turn_totals.scrub_untrustworthy_costs();
            for bucket in turn_models.values_mut() {
                // Parent incomplete/partial stains every model row's cost.
                if turn_totals.usage_is_incomplete {
                    bucket.usage_is_incomplete = true;
                }
                if turn_totals.cost_is_partial {
                    bucket.cost_is_partial = true;
                }
                bucket.scrub_untrustworthy_costs();
            }
            if turn_totals.cost_untrustworthy {
                out.turns_cost_scrubbed = out.turns_cost_scrubbed.saturating_add(1);
            }

            if turn_models.is_empty() {
                turn_totals.apply_estimate(prices, "grok-4.5");
            } else {
                let mut est_sum = 0.0;
                let mut any_est = false;
                for (model, bucket) in turn_models.iter_mut() {
                    bucket.apply_estimate(prices, model);
                    if let Some(c) = bucket.cost_usd {
                        est_sum += c;
                        any_est = true;
                    }
                    session_models
                        .entry(model.clone())
                        .or_default()
                        .merge_add(bucket);
                }
                if turn_totals.cost_usd.is_none()
                    && !turn_totals.cost_untrustworthy
                    && any_est
                {
                    turn_totals.estimated_cost_usd = Some(est_sum);
                    turn_totals.cost_usd = Some(est_sum);
                    turn_totals.cost_source = Some("price_table".into());
                }
            }

            session_totals.merge_add(&turn_totals);
        }

        if !session_included {
            continue;
        }

        out.sessions += 1;
        out.turns = out.turns.saturating_add(turn_count);

        for (model, bucket) in &session_models {
            out.by_model
                .entry(model.clone())
                .or_default()
                .merge_add(bucket);
        }
        out.totals.merge_add(&session_totals);
    }

    if let Some(t) = out.totals.cost_usd_ticks {
        out.totals.cost_usd = Some(ticks_to_usd(t));
        out.totals.cost_source = if out.totals.cost_untrustworthy {
            Some("server_ticks_partial_window".into())
        } else {
            Some("server_ticks".into())
        };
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
    let Some(snap) = read_session_turns(path)? else {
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

/// Read all non-empty `turn_completed` usage events from a session file.
///
/// Important: Grok Build's `usage` on each `turn_completed` is **that turn's**
/// token/cost counts, not a running session total. Multi-turn sessions must sum.
fn read_session_turns(path: &Path) -> Result<Option<SessionSnapshot>, SessionScanError> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut turns: Vec<TurnUsage> = Vec::new();
    let mut last_ts: Option<DateTime<Utc>> = None;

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
        if let Some(t) = ts {
            last_ts = Some(t);
        }

        let mut by_model = BTreeMap::new();
        for (model, m) in &usage.model_usage {
            let mut wu = WireUsage::from(m);
            // Parent incomplete stains model rows at parse time too.
            if usage.usage_is_incomplete {
                wu.usage_is_incomplete = true;
            }
            if usage.cost_is_partial {
                wu.cost_is_partial = true;
            }
            let bucket = TokenBucket::from_usage(&wu);
            if !bucket.is_empty() || bucket.usage_is_incomplete || bucket.cost_is_partial {
                by_model.insert(model.clone(), bucket);
            }
        }
        let totals = TokenBucket::from_usage(&usage);
        if totals.is_empty() && by_model.is_empty() {
            continue;
        }

        turns.push(TurnUsage {
            ts: ts.or(last_ts),
            totals,
            by_model,
        });
    }

    if turns.is_empty() {
        return Ok(None);
    }

    Ok(Some(SessionSnapshot { last_ts, turns }))
}

fn parse_timestamp(v: &serde_json::Value) -> Option<DateTime<Utc>> {
    if let Some(n) = v.as_i64() {
        if n > 1_000_000_000_000 {
            return Utc.timestamp_millis_opt(n).single();
        }
        return Utc.timestamp_opt(n, 0).single();
    }
    if let Some(n) = v.as_u64() {
        if n > 1_000_000_000_000 {
            return Utc.timestamp_millis_opt(n as i64).single();
        }
        return Utc.timestamp_opt(n as i64, 0).single();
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

    /// Two turns with **non-monotonic** usage (real Grok Build shape: per-turn, not cumulative).
    fn write_sample(path: &Path) {
        let mut f = File::create(path).unwrap();
        f.write_all(
            br#"{"timestamp":1700000000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":10000000000,"modelUsage":{"grok-4.5":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":10000000000}}}}}}
"#,
        )
        .unwrap();
        f.write_all(
            br#"{"timestamp":1700001000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":50,"outputTokens":5,"cachedReadTokens":20,"modelCalls":1,"costUsdTicks":5000000000,"modelUsage":{"grok-4.5":{"inputTokens":50,"outputTokens":5,"cachedReadTokens":20,"modelCalls":1,"costUsdTicks":5000000000}}}}}}
"#,
        )
        .unwrap();
        // Empty turn should be ignored.
        f.write_all(
            br#"{"timestamp":1700002000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":0,"outputTokens":0,"cachedReadTokens":0,"modelCalls":0}}}}
"#,
        )
        .unwrap();
    }

    #[test]
    fn sums_all_turns_not_last_only() {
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
                until: None,
                cache_path: None,
            },
        )
        .unwrap();
        assert_eq!(totals.sessions, 1);
        assert_eq!(totals.turns, 2);
        // 100+50, 10+5 — must NOT be last-only (50/5)
        assert_eq!(totals.totals.input_tokens, 150);
        assert_eq!(totals.totals.output_tokens, 15);
        assert_eq!(totals.totals.cached_read_tokens, 20);
        // $1.0 + $0.5
        assert!((totals.totals.cost_usd.unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(totals.cache_hits, 0);
        assert_eq!(totals.cache_misses, 1);
    }

    #[test]
    fn filters_by_turn_timestamp_not_session_last() {
        let dir = tempdir().unwrap();
        let sess = dir.path().join("s1");
        fs::create_dir_all(&sess).unwrap();
        write_sample(&sess.join("updates.jsonl"));

        let prices = PriceTable::embedded();
        // Only first turn (ts=1700000000)
        let since = Utc.timestamp_opt(1_700_000_000, 0).single();
        let until = Utc.timestamp_opt(1_700_000_500, 0).single();
        let totals = scan_sessions(
            dir.path(),
            &prices,
            &ScanOptions {
                since,
                until,
                cache_path: None,
            },
        )
        .unwrap();
        assert_eq!(totals.sessions, 1);
        assert_eq!(totals.turns, 1);
        assert_eq!(totals.totals.input_tokens, 100);
        assert!((totals.totals.cost_usd.unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn scrubs_cost_when_incomplete_or_partial() {
        let dir = tempdir().unwrap();
        let sess = dir.path().join("s1");
        fs::create_dir_all(&sess).unwrap();
        let mut f = File::create(sess.join("updates.jsonl")).unwrap();
        // Trustworthy turn: $1
        f.write_all(
            br#"{"timestamp":1700000000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":100,"outputTokens":10,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":10000000000,"modelUsage":{"grok-4.5":{"inputTokens":100,"outputTokens":10,"modelCalls":1,"costUsdTicks":10000000000}}}}}}
"#,
        )
        .unwrap();
        // Incomplete: tokens kept, cost scrubbed (would have been $2)
        f.write_all(
            br#"{"timestamp":1700001000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":200,"outputTokens":20,"cachedReadTokens":0,"modelCalls":1,"costUsdTicks":20000000000,"usageIsIncomplete":true,"modelUsage":{"grok-4.5":{"inputTokens":200,"outputTokens":20,"modelCalls":1,"costUsdTicks":20000000000}}}}}}
"#,
        )
        .unwrap();
        // Partial cost: scrubbed
        f.write_all(
            br#"{"timestamp":1700002000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":50,"outputTokens":5,"cachedReadTokens":0,"modelCalls":2,"costUsdTicks":5000000000,"costIsPartial":true,"modelUsage":{"grok-4.5":{"inputTokens":50,"outputTokens":5,"modelCalls":2,"costUsdTicks":5000000000,"costIsPartial":true}}}}}}
"#,
        )
        .unwrap();

        let prices = PriceTable::embedded();
        let totals = scan_sessions(
            dir.path(),
            &prices,
            &ScanOptions {
                since: None,
                until: None,
                cache_path: None,
            },
        )
        .unwrap();
        assert_eq!(totals.turns, 3);
        assert_eq!(totals.turns_cost_scrubbed, 2);
        assert_eq!(totals.totals.input_tokens, 350);
        // Only first turn's $1 counts
        assert!((totals.totals.cost_usd.unwrap() - 1.0).abs() < 1e-9);
        assert!(totals.totals.cost_untrustworthy);
        assert_eq!(
            totals.totals.cost_source.as_deref(),
            Some("server_ticks_partial_window")
        );
    }

    #[test]
    fn zero_ticks_treated_as_unreported() {
        let dir = tempdir().unwrap();
        let sess = dir.path().join("s1");
        fs::create_dir_all(&sess).unwrap();
        let mut f = File::create(sess.join("updates.jsonl")).unwrap();
        f.write_all(
            br#"{"timestamp":1700000000,"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":100,"outputTokens":10,"modelCalls":1,"costUsdTicks":0,"modelUsage":{"grok-4.5-build-free":{"inputTokens":100,"outputTokens":10,"modelCalls":1}}}}}}
"#,
        )
        .unwrap();
        let prices = PriceTable::embedded();
        let totals = scan_sessions(
            dir.path(),
            &prices,
            &ScanOptions::default(),
        )
        .unwrap();
        // free / zero ticks: may price_table estimate if model resolves, or None
        // 0 ticks must not become $0 server_ticks
        assert_ne!(
            totals.totals.cost_source.as_deref(),
            Some("server_ticks")
        );
        assert!(totals.totals.cost_usd_ticks.is_none());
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
            until: None,
            cache_path: Some(cache_path.clone()),
        };

        let first = scan_sessions(dir.path(), &prices, &opts).unwrap();
        assert_eq!(first.cache_misses, 1);
        assert_eq!(first.cache_hits, 0);
        assert!(cache_path.is_file());
        assert_eq!(first.totals.input_tokens, 150);

        let second = scan_sessions(dir.path(), &prices, &opts).unwrap();
        assert_eq!(second.cache_hits, 1);
        assert_eq!(second.cache_misses, 0);
        assert_eq!(second.totals.input_tokens, first.totals.input_tokens);
        assert_eq!(second.totals.cost_usd, first.totals.cost_usd);
    }
}
