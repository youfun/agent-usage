//! Human-readable quantity formatting (token counts, USD).
//!
//! Token style matches common LLM dashboards: `1.2K`, `11.4M` (SI-ish,
//! base-1000), not full integers.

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
}
