use chrono::{DateTime, Duration, Local, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::auth::{AuthError, GrokAuth};
use crate::billing::{fetch_subscription, BillingError, SubscriptionUsage};
use crate::codex::{fetch_codex_usage, CodexAuth, CodexAuthError, CodexUsage};
use crate::paths::{CodexPaths, GrokPaths, PathsError};
use crate::pricing::{PriceTable, PricingError};
use crate::sessions::{
    parse_rfc3339_utc, scan_sessions, start_of_local_day, start_of_local_month, ScanOptions,
    SessionScanError, TokenTotals,
};

/// Grok Build subscription pool is a rolling **7-day** (weekly) reset for most plans.
pub const DEFAULT_RESET_PERIOD_DAYS: i64 = 7;

#[derive(Debug, Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    Billing(#[from] BillingError),
    #[error(transparent)]
    Sessions(#[from] SessionScanError),
    #[error(transparent)]
    Pricing(#[from] PricingError),
}

#[derive(Debug, Clone, Default)]
pub struct CollectOptions {
    /// Override proxy base URL.
    pub proxy_base: Option<String>,
    /// Skip billing HTTP call.
    pub skip_subscription: bool,
    /// Skip session token scan.
    pub skip_tokens: bool,
    /// Skip the read-only Codex quota API call.
    pub skip_codex: bool,
    /// Custom prices path; None = embedded.
    pub prices_path: Option<std::path::PathBuf>,
    /// Disable session usage cache (always re-parse updates.jsonl).
    pub no_cache: bool,
    /// Override cache file path (default: `~/.grok/usage-cache/sessions.json`).
    pub cache_path: Option<std::path::PathBuf>,
}

/// One token aggregation window (today / reset period / calendar month).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenWindow {
    /// `today` | `period` | `month`
    pub id: String,
    /// Human label, e.g. "Today", "Reset period (7d)", "This month".
    pub label: String,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    pub totals: TokenTotals,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub updated_at: DateTime<Utc>,
    pub grok_home: String,
    pub codex_home: String,
    pub auth_email: Option<String>,
    pub subscription: Option<SubscriptionUsage>,
    pub subscription_error: Option<String>,
    pub codex: Option<CodexUsage>,
    pub codex_error: Option<String>,
    /// Local calendar day (00:00 local → now).
    pub tokens_today: Option<TokenWindow>,
    /// Token cost in the **same** window as subscription Weekly limit
    /// (`period_start` … `period_end` from billing).
    pub tokens_period: Option<TokenWindow>,
    /// Local calendar month (1st 00:00 local → now).
    pub tokens_month: Option<TokenWindow>,
    pub tokens_error: Option<String>,
}

impl Snapshot {
    /// Compact menu-bar title. Preserve the original percent-only Grok title
    /// when Codex is not configured; show both providers when both are active.
    pub fn menu_title(&self) -> String {
        let grok = self
            .subscription
            .as_ref()
            .and_then(|usage| usage.percent)
            .map(|percent| format!("G {percent:.0}%"))
            .or_else(|| self.subscription_error.as_ref().map(|_| "G ?%".into()));
        let codex = match self.codex.as_ref() {
            Some(usage) => Some(
                usage
                    .headline_window()
                    .map(|window| format!("C {:.0}%", window.used_percent))
                    .unwrap_or_else(|| "C —".into()),
            ),
            None => self.codex_error.as_ref().map(|_| "C ?%".into()),
        };

        match (grok, codex) {
            (Some(grok), Some(codex)) => format!("{grok} · {codex}"),
            (Some(grok), None) => grok.strip_prefix("G ").unwrap_or(&grok).to_string(),
            (None, Some(codex)) => codex,
            (None, None) => "—".into(),
        }
    }

    pub fn updated_at_local(&self) -> String {
        self.updated_at
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string()
    }
}

/// Resolve the **same** time window as subscription Weekly limit.
///
/// Token “period” is not a separate calendar rule: it uses billing
/// `currentPeriod.start` / `.end` (what powers Weekly limit % / reset).
///
/// Preference:
/// 1. Billing `period_start` + `period_end` (identical to Weekly limit cycle)
/// 2. If only end: `end - 7 days`
/// 3. If only start: `start` … `start + 7 days`
/// 4. Fallback only when billing omitted bounds: last 7 days (not official)
pub fn resolve_reset_period(
    sub: Option<&SubscriptionUsage>,
    now: DateTime<Utc>,
) -> (DateTime<Utc>, Option<DateTime<Utc>>, String) {
    let start_s = sub.and_then(|s| s.period_start.as_deref());
    let end_s = sub.and_then(|s| s.period_end.as_deref());
    let start = start_s.and_then(parse_rfc3339_utc);
    let end = end_s.and_then(parse_rfc3339_utc);

    // Prefer the same human label as subscription (e.g. "Weekly limit").
    let pool_label = sub
        .map(|s| s.label.as_str())
        .filter(|l| !l.is_empty() && *l != "Usage")
        .unwrap_or("Weekly limit");

    let (since, until, label) = match (start, end) {
        (Some(s), Some(e)) => {
            // Same bounds as Weekly limit % from billing API.
            (s, Some(e), format!("{pool_label} period"))
        }
        (Some(s), None) => (
            s,
            Some(s + Duration::days(DEFAULT_RESET_PERIOD_DAYS)),
            format!("{pool_label} period"),
        ),
        (None, Some(e)) => (
            e - Duration::days(DEFAULT_RESET_PERIOD_DAYS),
            Some(e),
            format!("{pool_label} period"),
        ),
        (None, None) => (
            now - Duration::days(DEFAULT_RESET_PERIOD_DAYS),
            None,
            format!("Last {DEFAULT_RESET_PERIOD_DAYS}d (no billing period)"),
        ),
    };
    (since, until, label)
}

/// Collect a full usage snapshot (subscription + today / period / month tokens).
pub fn collect_snapshot(opts: &CollectOptions) -> Result<Snapshot, SnapshotError> {
    let paths = GrokPaths::resolve()?;
    let codex_paths = CodexPaths::resolve()?;
    let now = Utc::now();

    let mut snap = Snapshot {
        updated_at: now,
        grok_home: paths.home.display().to_string(),
        codex_home: codex_paths.home.display().to_string(),
        auth_email: None,
        subscription: None,
        subscription_error: None,
        codex: None,
        codex_error: None,
        tokens_today: None,
        tokens_period: None,
        tokens_month: None,
        tokens_error: None,
    };

    if !opts.skip_subscription {
        match GrokAuth::load(&paths) {
            Ok(auth) => {
                snap.auth_email = auth.email.clone();
                match fetch_subscription(&auth, opts.proxy_base.as_deref()) {
                    Ok(usage) => snap.subscription = Some(usage),
                    Err(error) => snap.subscription_error = Some(error.to_string()),
                }
            }
            // A missing Grok login is an unconfigured optional provider, not a
            // fatal error that should prevent a Codex-only snapshot.
            Err(AuthError::Missing(_)) => {}
            Err(error) => snap.subscription_error = Some(error.to_string()),
        }
    }

    if !opts.skip_codex {
        match CodexAuth::load(&codex_paths) {
            Ok(auth) => match fetch_codex_usage(&auth) {
                Ok(usage) => snap.codex = Some(usage),
                Err(error) => snap.codex_error = Some(error.to_string()),
            },
            // Keep Codex optional for existing Grok-only installations.
            Err(CodexAuthError::Missing(_)) => {}
            Err(error) => snap.codex_error = Some(error.to_string()),
        }
    }

    if !opts.skip_tokens {
        let prices = match &opts.prices_path {
            Some(path) => match PriceTable::load_from_path(path) {
                Ok(prices) => prices,
                Err(error) => {
                    snap.tokens_error = Some(error.to_string());
                    return Ok(snap);
                }
            },
            None => PriceTable::embedded(),
        };

        let cache_path = if opts.no_cache {
            None
        } else {
            Some(
                opts.cache_path
                    .clone()
                    .unwrap_or_else(|| paths.usage_cache.clone()),
            )
        };

        let day_start = start_of_local_day();
        let month_start = start_of_local_month();
        let (period_start, period_end, period_label) =
            resolve_reset_period(snap.subscription.as_ref(), now);

        let windows = [
            ("today", "Today", Some(day_start), None),
            (
                "period",
                period_label.as_str(),
                Some(period_start),
                period_end,
            ),
            ("month", "This month", Some(month_start), None),
        ];

        let mut first_err: Option<String> = None;
        for (id, label, since, until) in windows {
            let scan = ScanOptions {
                since,
                until,
                cache_path: cache_path.clone(),
            };
            match scan_sessions(&paths.sessions_dir, &prices, &scan) {
                Ok(totals) => {
                    let win = TokenWindow {
                        id: id.to_string(),
                        label: label.to_string(),
                        since,
                        until,
                        totals,
                    };
                    match id {
                        "today" => snap.tokens_today = Some(win),
                        "period" => snap.tokens_period = Some(win),
                        "month" => snap.tokens_month = Some(win),
                        _ => {}
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e.to_string());
                    }
                }
            }
        }
        snap.tokens_error = first_err;
    }

    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::billing::SubscriptionUsage;
    use crate::codex::{CodexRateLimit, CodexRateLimitWindow, CodexUsage};

    fn empty_snapshot() -> Snapshot {
        Snapshot {
            updated_at: Utc::now(),
            grok_home: "/tmp/grok".into(),
            codex_home: "/tmp/codex".into(),
            auth_email: None,
            subscription: None,
            subscription_error: None,
            codex: None,
            codex_error: None,
            tokens_today: None,
            tokens_period: None,
            tokens_month: None,
            tokens_error: None,
        }
    }

    #[test]
    fn menu_title_preserves_grok_only_and_combines_codex() {
        let mut snapshot = empty_snapshot();
        snapshot.subscription = Some(SubscriptionUsage {
            percent: Some(27.0),
            period_type: None,
            period_start: None,
            period_end: None,
            used_usd: None,
            limit_usd: None,
            prepaid_usd: None,
            on_demand_used_usd: None,
            on_demand_cap_usd: None,
            subscription_tier: None,
            is_unified_billing_user: None,
            label: "Weekly limit".into(),
        });
        assert_eq!(snapshot.menu_title(), "27%");

        snapshot.codex = Some(CodexUsage {
            rate_limit: Some(CodexRateLimit {
                primary_window: Some(CodexRateLimitWindow {
                    used_percent: 37.0,
                    limit_window_seconds: 604_800,
                    reset_after_seconds: 60,
                    reset_at: 1_800_000_000,
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(snapshot.menu_title(), "G 27% · C 37%");
    }

    #[test]
    fn menu_title_supports_codex_only() {
        let mut snapshot = empty_snapshot();
        snapshot.codex = Some(CodexUsage {
            rate_limit: Some(CodexRateLimit {
                primary_window: Some(CodexRateLimitWindow {
                    used_percent: 12.0,
                    limit_window_seconds: 18_000,
                    reset_after_seconds: 60,
                    reset_at: 1_800_000_000,
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(snapshot.menu_title(), "C 12%");
    }

    #[test]
    fn menu_title_keeps_configured_codex_with_nullable_windows_visible() {
        let mut snapshot = empty_snapshot();
        snapshot.codex = Some(CodexUsage::default());
        assert_eq!(snapshot.menu_title(), "C —");

        snapshot.codex = Some(CodexUsage {
            rate_limit: Some(CodexRateLimit::default()),
            ..Default::default()
        });
        assert_eq!(snapshot.menu_title(), "C —");
    }

    #[test]
    fn menu_title_exposes_provider_errors() {
        let mut snapshot = empty_snapshot();
        snapshot.subscription_error = Some("grok failed".into());
        assert_eq!(snapshot.menu_title(), "?%");

        snapshot.codex_error = Some("codex failed".into());
        assert_eq!(snapshot.menu_title(), "G ?% · C ?%");
    }

    #[test]
    fn snapshot_json_keeps_legacy_and_adds_camel_case_codex_keys() {
        let mut snapshot = empty_snapshot();
        snapshot.codex = Some(CodexUsage {
            rate_limit: Some(CodexRateLimit {
                primary_window: Some(CodexRateLimitWindow {
                    used_percent: 12.0,
                    limit_window_seconds: 18_000,
                    reset_after_seconds: 60,
                    reset_at: 1_800_000_000,
                }),
                ..Default::default()
            }),
            ..Default::default()
        });

        let value = serde_json::to_value(snapshot).unwrap();
        assert!(value.get("grokHome").is_some());
        assert!(value.get("subscription").is_some());
        assert!(value.get("codexHome").is_some());
        assert!(value.get("codexError").is_some());
        assert_eq!(
            value.pointer("/codex/rateLimit/primaryWindow/usedPercent"),
            Some(&serde_json::json!(12.0))
        );
    }

    #[test]
    fn reset_period_from_billing_start_end() {
        let sub = SubscriptionUsage {
            percent: Some(10.0),
            period_type: Some("USAGE_PERIOD_TYPE_WEEKLY".into()),
            period_start: Some("2026-07-26T11:58:55.347849+00:00".into()),
            period_end: Some("2026-08-02T11:58:55.347849+00:00".into()),
            used_usd: None,
            limit_usd: None,
            prepaid_usd: None,
            on_demand_used_usd: None,
            on_demand_cap_usd: None,
            subscription_tier: None,
            is_unified_billing_user: None,
            label: "Weekly limit".into(),
        };
        let now = Utc::now();
        let (start, end, label) = resolve_reset_period(Some(&sub), now);
        assert!(label.contains("Weekly limit"));
        assert!(end.unwrap() > start);
        assert_eq!((end.unwrap() - start).num_days(), 7);
    }

    #[test]
    fn reset_period_fallback_seven_days() {
        let now = Utc::now();
        let (start, end, label) = resolve_reset_period(None, now);
        assert!(label.contains("no billing") || label.contains("7"));
        assert!(end.is_none());
        assert!((now - start).num_days() >= 6);
    }
}
