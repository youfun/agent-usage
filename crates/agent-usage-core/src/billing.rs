use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::auth::GrokAuth;
use crate::{DEFAULT_PROXY_BASE, XAI_TOKEN_AUTH_HEADER};

#[derive(Debug, Error)]
pub enum BillingError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("billing API returned {status}: {body}")]
    Status { status: u16, body: String },
    #[error("failed to parse billing response: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Cent value from billing API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Cent {
    #[serde(default)]
    pub val: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsagePeriod {
    #[serde(rename = "type", default)]
    pub period_type: Option<String>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BillingConfig {
    #[serde(default)]
    pub credit_usage_percent: Option<f64>,
    #[serde(default)]
    pub current_period: Option<UsagePeriod>,
    #[serde(default)]
    pub monthly_limit: Option<Cent>,
    #[serde(default)]
    pub used: Option<Cent>,
    #[serde(default)]
    pub on_demand_cap: Option<Cent>,
    #[serde(default)]
    pub on_demand_used: Option<Cent>,
    #[serde(default)]
    pub prepaid_balance: Option<Cent>,
    #[serde(default)]
    pub is_unified_billing_user: Option<bool>,
    #[serde(default)]
    pub billing_period_start: Option<String>,
    #[serde(default)]
    pub billing_period_end: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BillingConfigResponse {
    #[serde(default)]
    pub config: Option<BillingConfig>,
    #[serde(default)]
    pub on_demand_enabled: Option<bool>,
    #[serde(default)]
    pub subscription_tier: Option<String>,
}

/// Normalized subscription snapshot for UI / CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionUsage {
    pub percent: Option<f64>,
    pub period_type: Option<String>,
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    /// Used amount in USD (from cents), when available.
    pub used_usd: Option<f64>,
    /// Monthly limit in USD (from cents), when available.
    pub limit_usd: Option<f64>,
    pub prepaid_usd: Option<f64>,
    pub on_demand_used_usd: Option<f64>,
    pub on_demand_cap_usd: Option<f64>,
    pub subscription_tier: Option<String>,
    pub is_unified_billing_user: Option<bool>,
    pub label: String,
}

impl SubscriptionUsage {
    pub fn from_response(resp: &BillingConfigResponse) -> Self {
        let cfg = resp.config.clone().unwrap_or_default();
        let percent = cfg.credit_usage_percent.or_else(|| {
            let used = cfg.used.as_ref().map(|c| c.val)?;
            let limit = cfg.monthly_limit.as_ref().map(|c| c.val)?;
            if limit <= 0 {
                return None;
            }
            Some((used as f64 / limit as f64) * 100.0)
        });

        let period_type = cfg
            .current_period
            .as_ref()
            .and_then(|p| p.period_type.clone());
        let period_start = cfg
            .current_period
            .as_ref()
            .and_then(|p| p.start.clone())
            .or(cfg.billing_period_start.clone());
        let period_end = cfg
            .current_period
            .as_ref()
            .and_then(|p| p.end.clone())
            .or(cfg.billing_period_end.clone());

        let label = match period_type.as_deref() {
            Some(t) if t.contains("WEEKLY") => "Weekly limit".to_string(),
            Some(t) if t.contains("MONTHLY") => "Monthly limit".to_string(),
            _ => "Usage".to_string(),
        };

        Self {
            percent,
            period_type,
            period_start,
            period_end,
            used_usd: cfg.used.as_ref().map(|c| cents_to_usd(c.val)),
            limit_usd: cfg.monthly_limit.as_ref().map(|c| cents_to_usd(c.val)),
            prepaid_usd: cfg
                .prepaid_balance
                .as_ref()
                .map(|c| cents_to_usd(c.val.abs())),
            on_demand_used_usd: cfg
                .on_demand_used
                .as_ref()
                .map(|c| cents_to_usd(c.val.abs())),
            on_demand_cap_usd: cfg
                .on_demand_cap
                .as_ref()
                .map(|c| cents_to_usd(c.val.abs())),
            subscription_tier: resp.subscription_tier.clone(),
            is_unified_billing_user: cfg.is_unified_billing_user,
            label,
        }
    }
}

fn cents_to_usd(cents: i64) -> f64 {
    cents as f64 / 100.0
}

/// Fetch subscription billing from CLI chat proxy.
pub fn fetch_subscription(
    auth: &GrokAuth,
    proxy_base: Option<&str>,
) -> Result<SubscriptionUsage, BillingError> {
    let base = proxy_base
        .unwrap_or(DEFAULT_PROXY_BASE)
        .trim_end_matches('/');
    let url = format!("{base}/billing?format=credits");

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let mut req = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", auth.access_token))
        .header("X-XAI-Token-Auth", XAI_TOKEN_AUTH_HEADER)
        .header("x-grok-client-version", env!("CARGO_PKG_VERSION"));

    if let Some(uid) = &auth.user_id {
        req = req.header("x-userid", uid);
    }

    let resp = req.send()?;
    let status = resp.status();
    let body = resp.text()?;
    if !status.is_success() {
        return Err(BillingError::Status {
            status: status.as_u16(),
            body: body.chars().take(500).collect(),
        });
    }

    let parsed: BillingConfigResponse = serde_json::from_str(&body)?;
    Ok(SubscriptionUsage::from_response(&parsed))
}
