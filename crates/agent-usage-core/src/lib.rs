//! Shared logic for Grok CLI usage and Codex quota monitoring.
//!
//! - **Grok subscription**: `GET {proxy}/billing?format=credits` with OAuth from `~/.grok/auth.json`
//! - **Codex quota**: read-only ChatGPT rate-limit windows with OAuth from `~/.codex/auth.json`
//! - **Grok tokens / cost**: sum of every `turn_completed.usage` under `~/.grok/sessions`
//!   (each event is that turn's usage, not a session cumulative total)
//! - **Session cache**: `~/.grok/usage-cache/sessions.json` (mtime+size keyed)
//!
//! Upstream semantics are tracked against open-source
//! [xai-org/grok-build](https://github.com/xai-org/grok-build) — see the
//! repository `docs/UPSTREAM.md` and `upstream.json` pin.

mod auth;
mod billing;
mod cache;
mod codex;
mod format;
mod paths;
mod pricing;
mod sessions;
mod snapshot;

pub use auth::{AuthError, GrokAuth};
pub use billing::{fetch_subscription, BillingError, SubscriptionUsage};
pub use cache::{
    file_fingerprint, load_ui_locale, save_ui_locale, CacheStats, SessionCacheFile, CACHE_VERSION,
};
pub use codex::{
    fetch_codex_usage, CodexAdditionalRateLimit, CodexAuth, CodexAuthError, CodexCredits,
    CodexRateLimit, CodexRateLimitWindow, CodexResetCredits, CodexUsage, CodexUsageError,
    CODEX_USAGE_URL,
};
pub use format::{
    format_local_dt, format_local_dt_short, format_local_ts, format_local_ts_full, format_token_trio,
    format_tokens, format_usd,
};
pub use paths::{CodexPaths, GrokPaths, PathsError};
pub use pricing::{ticks_to_usd, CostEstimate, PriceTable, PricingError, USD_TICKS_PER_USD};
pub use sessions::{
    parse_rfc3339_utc, scan_sessions, start_of_local_day, start_of_local_month, ScanOptions,
    SessionScanError, SessionSnapshot, TokenBucket, TokenTotals, TurnUsage,
};
pub use snapshot::{
    collect_snapshot, resolve_reset_period, CollectOptions, Snapshot, SnapshotError, TokenWindow,
    DEFAULT_RESET_PERIOD_DAYS,
};

/// Default CLI chat proxy base (versioned).
pub const DEFAULT_PROXY_BASE: &str = "https://cli-chat-proxy.grok.com/v1";

/// Header value used by official Grok CLI when talking to grok.com-backed routes.
pub const XAI_TOKEN_AUTH_HEADER: &str = "xai-grok-cli";
