//! Formatting helpers for the Usage page: percentages, durations,
//! provider/plan names, and local timestamps.

use chrono::TimeZone;

/// Percent used, rounded to a whole percent (`0%`–`100%`).
pub fn percent(used: f64) -> String {
    if !used.is_finite() {
        return "0%".into();
    }
    format!("{}%", used.max(0.0).round() as u64)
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

/// Clock string (`14:32` today, `14 Dec 14:32` on another day), in local time; in UTC under test,
/// so the page fixtures read the same in any time zone.
pub fn clock(ms: i64, now_ms: i64) -> String {
    #[cfg(not(test))]
    let zone = chrono::Local;
    #[cfg(test)]
    let zone = chrono::Utc;
    let (Some(at), Some(now)) = (
        zone.timestamp_millis_opt(ms).single(),
        zone.timestamp_millis_opt(now_ms).single(),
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
    fn resets_and_plans_format() {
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
        assert_eq!(plan_name("max 20x"), "Max 20x");
        assert_eq!(plan_name("pro"), "Pro");
    }
}
