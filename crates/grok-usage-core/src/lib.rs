//! Shared logic for Grok CLI usage monitoring.
//!
//! - **Subscription**: `GET {proxy}/billing?format=credits` with OAuth from `~/.grok/auth.json`
//! - **Tokens / cost**: sum of every `turn_completed.usage` under `~/.grok/sessions`
//!   (each event is that turn's usage, not a session cumulative total)
//! - **Session cache**: `~/.grok/usage-cache/sessions.json` (mtime+size keyed)
//!
//! Upstream semantics are tracked against open-source
//! [xai-org/grok-build](https://github.com/xai-org/grok-build) — see the
//! repository `docs/UPSTREAM.md` and `upstream.json` pin.

mod auth;
mod billing;
mod cache;
mod format;
mod paths;
mod pricing;
mod sessions;
mod snapshot;

pub use auth::{AuthError, GrokAuth};
pub use billing::{BillingError, SubscriptionUsage, fetch_subscription};
pub use cache::{
    CACHE_VERSION, CacheStats, SessionCacheFile, file_fingerprint, load_ui_locale, save_ui_locale,
};
pub use format::{format_token_trio, format_tokens, format_usd};
pub use paths::{GrokPaths, PathsError};
pub use pricing::{CostEstimate, PriceTable, PricingError, USD_TICKS_PER_USD, ticks_to_usd};
pub use sessions::{
    ScanOptions, SessionScanError, SessionSnapshot, TokenBucket, TokenTotals, TurnUsage,
    parse_rfc3339_utc, scan_sessions, start_of_local_day, start_of_local_month,
};
pub use snapshot::{
    CollectOptions, DEFAULT_RESET_PERIOD_DAYS, Snapshot, SnapshotError, TokenWindow,
    collect_snapshot, resolve_reset_period,
};

/// Default CLI chat proxy base (versioned).
pub const DEFAULT_PROXY_BASE: &str = "https://cli-chat-proxy.grok.com/v1";

/// Header value used by official Grok CLI when talking to grok.com-backed routes.
pub const XAI_TOKEN_AUTH_HEADER: &str = "xai-grok-cli";
