use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Server cost scale: 1 USD = 10^10 ticks.
///
/// Matches Grok Build `USD_TICKS_PER_USD` in
/// `xai-grok-shell::extensions::notification` (see `docs/UPSTREAM.md`).
pub const USD_TICKS_PER_USD: f64 = 1e10;

pub fn ticks_to_usd(ticks: i64) -> f64 {
    ticks as f64 / USD_TICKS_PER_USD
}

#[derive(Debug, Error)]
pub enum PricingError {
    #[error("failed to read prices file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse prices JSON: {0}")]
    Parse(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rate {
    pub input: f64,
    pub cached: f64,
    pub output: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRates {
    pub short: Rate,
    pub long: Rate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriceTable {
    pub long_context_threshold: u64,
    pub models: BTreeMap<String, ModelRates>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

impl PriceTable {
    pub fn embedded() -> Self {
        serde_json::from_str(include_str!("../../../prices.json"))
            .expect("embedded prices.json must be valid")
    }

    pub fn load_from_path(path: &Path) -> Result<Self, PricingError> {
        let raw = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn resolve_model<'a>(&'a self, model_id: &'a str) -> Option<(&'a str, &'a ModelRates)> {
        if let Some(rates) = self.models.get(model_id) {
            return Some((model_id, rates));
        }
        if let Some(canon) = self.aliases.get(model_id) {
            if let Some(rates) = self.models.get(canon) {
                return Some((canon.as_str(), rates));
            }
        }
        // Strip common CLI suffixes: grok-4.5-build → grok-4.5
        if let Some(stripped) = model_id.strip_suffix("-build") {
            if let Some(rates) = self.models.get(stripped) {
                return Some((stripped, rates));
            }
            if let Some(canon) = self.aliases.get(stripped) {
                if let Some(rates) = self.models.get(canon) {
                    return Some((canon.as_str(), rates));
                }
            }
        }
        None
    }

    /// Estimate USD cost from token counts. Uses long rates when total input ≥ threshold.
    pub fn estimate(
        &self,
        model_id: &str,
        input_tokens: u64,
        cached_read_tokens: u64,
        output_tokens: u64,
    ) -> Option<CostEstimate> {
        let (canonical, rates) = self.resolve_model(model_id)?;
        let uncached = input_tokens.saturating_sub(cached_read_tokens);
        let long = input_tokens >= self.long_context_threshold;
        let rate = if long { &rates.long } else { &rates.short };
        let usd = (uncached as f64 / 1_000_000.0) * rate.input
            + (cached_read_tokens as f64 / 1_000_000.0) * rate.cached
            + (output_tokens as f64 / 1_000_000.0) * rate.output;
        Some(CostEstimate {
            model: canonical.to_string(),
            usd,
            long_context: long,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostEstimate {
    pub model: String,
    pub usd: f64,
    pub long_context: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_prices_load() {
        let t = PriceTable::embedded();
        assert!(t.models.contains_key("grok-4.5"));
    }

    #[test]
    fn alias_and_build_suffix() {
        let t = PriceTable::embedded();
        assert_eq!(t.resolve_model("grok-4.5-build").unwrap().0, "grok-4.5");
        assert_eq!(
            t.resolve_model("grok-code-fast-1").unwrap().0,
            "grok-build-0.1"
        );
    }

    #[test]
    fn estimate_short_context() {
        let t = PriceTable::embedded();
        // 100k uncached + 50k cached + 5k out on grok-4.5
        let e = t.estimate("grok-4.5", 150_000, 50_000, 5_000).unwrap();
        let expected = 0.1 * 2.0 + 0.05 * 0.3 + 0.005 * 6.0;
        assert!((e.usd - expected).abs() < 1e-9);
        assert!(!e.long_context);
    }

    #[test]
    fn ticks_scale() {
        assert!((ticks_to_usd(10_000_000_000) - 1.0).abs() < 1e-12);
    }
}
