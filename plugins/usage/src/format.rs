//! Formatting helpers for the Usage page: tabular numbers, token counts,
//! percentages, durations, and local timestamps.

use chrono::{Local, TimeZone};

fn format_scaled(n: u64, scale: u64, unit: &str) -> String {
    let one_decimal_cap = scale * 10 - scale / 20;
    if n < one_decimal_cap {
        let tenths = (u128::from(n) * 10 + u128::from(scale) / 2) / u128::from(scale);
        let whole = tenths / 10;
        let frac = tenths % 10;
        if frac == 0 {
            format!("{whole}{unit}")
        } else {
            format!("{whole}.{frac}{unit}")
        }
    } else {
        format!(
            "{}{unit}",
            (u128::from(n) + u128::from(scale) / 2) / u128::from(scale)
        )
    }
}

/// Rounded compact token count (`<100`, `300`, `12k`, `714k`, `4.5M`) to reduce churn.
pub fn tokens(n: u64) -> String {
    if n == 0 {
        "0".into()
    } else if n < 100 {
        "<100".into()
    } else if n < 950 {
        (((n + 50) / 100) * 100).to_string()
    } else if n < 999_500 {
        format!("{}k", (n + 500) / 1_000)
    } else if n < 999_500_000 {
        format_scaled(n, 1_000_000, "M")
    } else {
        format_scaled(n, 1_000_000_000, "B")
    }
}

/// Whole integer count with comma grouping (`3,848`).
pub fn whole(n: u64) -> String {
    let raw = n.to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (idx, ch) in raw.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Percent used, rounded to a whole percent (`0%`–`100%`).
pub fn percent(used: f64) -> String {
    if !used.is_finite() {
        return "0%".into();
    }
    format!("{}%", used.max(0.0).round() as u64)
}

/// Dollar cost (`$1.23`, `<$0.01`).
pub fn dollars(usd: f64) -> String {
    if !usd.is_finite() || usd <= 0.0 {
        return "$0.00".into();
    }
    if usd < 0.005 {
        return "<$0.01".into();
    }
    format!("${usd:.2}")
}

/// Singular/plural item count.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Plan name capitalized (`max 20x` -> `Max 20x`, `pro` -> `Pro`).
pub fn plan_name(plan: &str) -> String {
    plan.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Human-friendly harness/provider name.
pub fn provider_name(provider: &str) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "anthropic" => "Claude".into(),
        "agy" => "Antigravity".into(),
        "google" | "gemini" => "Gemini".into(),
        "codex" => "Codex".into(),
        "openai" | "openai-codex" => "OpenAI".into(),
        "omp" => "omp".into(),
        "opencode" => "OpenCode".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// Countdown until reset (`resets in 2h 14m`, `resets in 6d 23h`, `resets now`).
pub fn resets_in(at_ms: i64, now_ms: i64) -> String {
    let diff = at_ms - now_ms;
    if diff <= 0 {
        return "resets now".into();
    }
    let total_mins = diff / 60_000;
    if total_mins < 1 {
        return "resets in <1m".into();
    }
    let days = total_mins / (24 * 60);
    let hours = (total_mins % (24 * 60)) / 60;
    let mins = total_mins % 60;
    if days > 0 {
        if hours > 0 {
            format!("resets in {days}d {hours}h")
        } else {
            format!("resets in {days}d")
        }
    } else if hours > 0 {
        if mins > 0 {
            format!("resets in {hours}h {mins}m")
        } else {
            format!("resets in {hours}h")
        }
    } else {
        format!("resets in {mins}m")
    }
}

/// Relative age (`just now`, `5m ago`, `3h ago`, `2d ago`).
pub fn ago(at_ms: i64, now_ms: i64) -> String {
    let diff_secs = (now_ms - at_ms).max(0) / 1000;
    if diff_secs < 60 {
        return "just now".into();
    }
    let mins = diff_secs / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    format!("{}d ago", hours / 24)
}

/// Clock string (`14:32` today, `14 Dec 14:32` on another day).
pub fn clock(ms: i64, now_ms: i64) -> String {
    let (Some(at), Some(now)) = (
        Local.timestamp_millis_opt(ms).single(),
        Local.timestamp_millis_opt(now_ms).single(),
    ) else {
        return String::new();
    };
    if at.date_naive() == now.date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%-d %b %H:%M").to_string()
    }
}

/// Three decimals for meter `value` (0.0..=1.0), keeping unchanged nodes identical.
pub fn round3(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let clamped = value.clamp(0.0, 1.0);
    (clamped * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_format_rounded_to_reduce_churn() {
        assert_eq!(tokens(0), "0");
        assert_eq!(tokens(42), "<100");
        assert_eq!(tokens(340), "300");
        assert_eq!(tokens(949), "900");
        assert_eq!(tokens(950), "1k");
        assert_eq!(tokens(9_400), "9k");
        assert_eq!(tokens(12_349), "12k");
        assert_eq!(tokens(713_900), "714k");
        assert_eq!(tokens(999_499), "999k");
        assert_eq!(tokens(999_500), "1M");
        assert_eq!(tokens(2_399_999), "2.4M");
        assert_eq!(tokens(4_500_000), "4.5M");
        assert_eq!(tokens(9_950_000), "10M");
        assert_eq!(tokens(1_200_000_000), "1.2B");
    }

    #[test]
    fn resets_and_ago_read_clearly() {
        let now = 1_800_000_000_000_i64;
        assert_eq!(resets_in(now - 1000, now), "resets now");
        assert_eq!(resets_in(now + 30_000, now), "resets in <1m");
        assert_eq!(resets_in(now + 42 * 60_000, now), "resets in 42m");
        assert_eq!(
            resets_in(now + (2 * 60 + 14) * 60_000, now),
            "resets in 2h 14m"
        );
        assert_eq!(
            resets_in(now + (6 * 24 + 23) * 3_600_000, now),
            "resets in 6d 23h"
        );
        assert_eq!(ago(now - 10_000, now), "just now");
        assert_eq!(ago(now - 5 * 60_000, now), "5m ago");
        assert_eq!(ago(now - 3 * 3_600_000, now), "3h ago");
    }

    #[test]
    fn dollars_and_plans_format() {
        assert_eq!(dollars(0.0), "$0.00");
        assert_eq!(dollars(0.002), "<$0.01");
        assert_eq!(dollars(1.234), "$1.23");
        assert_eq!(plan_name("max 20x"), "Max 20x");
        assert_eq!(plan_name("pro"), "Pro");
    }
}
