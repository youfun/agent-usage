//! Human-readable quantity formatting (token counts, USD, local times).
//!
//! Token style matches common LLM dashboards: `1.2K`, `11.4M` (SI-ish,
//! base-1000), not full integers.
//!
//! Reset / period timestamps from APIs are usually UTC; UI should show
//! **system local timezone** via [`format_local_ts`] / [`format_local_dt`].

use chrono::{DateTime, Local, Utc};

/// Compact token count: `842`, `1.2K`, `11.4M`, `1.05B`.
///
/// Thresholds (base 1000, industry-common for tokens):
/// - `< 1_000` → integer
/// - `< 1_000_000` → `X.XK` / `XK` when whole thousands
/// - `< 1_000_000_000` → `X.XM`
/// - else → `X.XB`
pub fn format_tokens(n: u64) -> String {
    const K: f64 = 1_000.0;
    const M: f64 = 1_000_000.0;
    const B: f64 = 1_000_000_000.0;

    if n < 1_000 {
        return n.to_string();
    }
    if n < 1_000_000 {
        return trim_unit(n as f64 / K, 'K');
    }
    if n < 1_000_000_000 {
        return trim_unit(n as f64 / M, 'M');
    }
    trim_unit(n as f64 / B, 'B')
}

fn trim_unit(v: f64, unit: char) -> String {
    // One decimal when useful; drop trailing .0
    let rounded = (v * 10.0).round() / 10.0;
    if (rounded - rounded.floor()).abs() < 1e-9 {
        format!("{:.0}{unit}", rounded.floor())
    } else {
        format!("{rounded:.1}{unit}")
    }
}

/// Compact USD for menus: `$4.56`, `$0.003` when tiny.
pub fn format_usd(usd: f64) -> String {
    if usd == 0.0 {
        return "$0".to_string();
    }
    let abs = usd.abs();
    if abs >= 100.0 {
        format!("${usd:.0}")
    } else if abs >= 1.0 {
        format!("${usd:.2}")
    } else if abs >= 0.01 {
        format!("${usd:.3}")
    } else {
        format!("${usd:.4}")
    }
}

/// One-line token breakdown: `in 11.4M · out 84.2K · cached 10.8M`.
pub fn format_token_trio(input: u64, output: u64, cached: u64) -> String {
    format!(
        "in {} · out {} · cached {}",
        format_tokens(input),
        format_tokens(output),
        format_tokens(cached)
    )
}

/// Format a UTC [`DateTime`] in the system local timezone (`YYYY-MM-DD HH:MM:SS`).
pub fn format_local_dt(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// Format a UTC [`DateTime`] in local time, minute precision (`YYYY-MM-DD HH:MM`).
pub fn format_local_dt_short(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// Parse an RFC3339 / ISO-8601 string (API reset / period fields) and format
/// in the **system local timezone**.
///
/// Minute precision for menus. On parse failure, returns a lightly cleaned
/// fallback of the original string (never panics).
pub fn format_local_ts(s: &str) -> String {
    format_local_ts_with(s, "%Y-%m-%d %H:%M")
}

/// Same as [`format_local_ts`] with second precision (`YYYY-MM-DD HH:MM:SS`).
pub fn format_local_ts_full(s: &str) -> String {
    format_local_ts_with(s, "%Y-%m-%d %H:%M:%S")
}

fn format_local_ts_with(s: &str, fmt: &str) -> String {
    let raw = s.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return dt.with_timezone(&Local).format(fmt).to_string();
    }
    // Billing sometimes omits offset or uses a space separator.
    if let Some(dt) = crate::sessions::parse_rfc3339_utc(raw) {
        return dt.with_timezone(&Local).format(fmt).to_string();
    }
    // Last resort: strip trailing `Z` / offset noise for display only.
    if raw.len() >= 16 && raw.as_bytes().get(10) == Some(&b'T') {
        return format!("{} {}", &raw[..10], &raw[11..16]);
    }
    raw.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_compact() {
        assert_eq!(format_tokens(842), "842");
        assert_eq!(format_tokens(1_000), "1K");
        assert_eq!(format_tokens(1_200), "1.2K");
        assert_eq!(format_tokens(84_154), "84.2K");
        assert_eq!(format_tokens(11_351_901), "11.4M");
        assert_eq!(format_tokens(10_778_752), "10.8M");
        assert_eq!(format_tokens(1_000_000), "1M");
    }

    #[test]
    fn local_ts_parses_rfc3339_utc() {
        // Offset-aware parse always succeeds; wall clock depends on host TZ.
        let s = format_local_ts("2026-08-02T11:58:55.347849+00:00");
        assert!(
            s.starts_with("2026-08-02 ") || s.starts_with("2026-08-02"),
            "unexpected local format: {s}"
        );
        assert_eq!(s.len(), "2026-08-02 19:58".len());
    }
}
