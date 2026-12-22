//! The providers: plugins serving `secrets-SCHEME`, found in the services
//! registry by name alone. The worker calls them as itself; they never hear
//! of agents or grants.

use anyhow::{Result, bail};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use vendetta_plugins::services::NotCalled;
use vendetta_protocol::secrets::{
    DESCRIBE, DescribeArgs, Described, ErrorCode, ProviderStatus, REVEAL, RevealArgs, Revealed,
    SAVE, SEARCH, SERVICE_PREFIX, STATUS, SearchArgs, SearchResult, SecretRef, service_for,
};
use vendetta_secrets::coded;

/// How often a call waiting for its provider looks again.
const LOOK: Duration = Duration::from_millis(200);
/// How long a call waits for a provider that runs on demand to start.
const STARTING: Duration = Duration::from_secs(10);
/// A provider's answer at most, beyond its own `deadline_ms`.
const DEADLINE: Duration = Duration::from_secs(60);

/// Each scheme served now, with its plugin, by scheme.
pub fn served() -> Vec<(String, String)> {
    let listing = vendetta_plugins::services::list();
    let mut found: Vec<(String, String)> = listing["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|service| {
            let scheme = service["name"].as_str()?.strip_prefix(SERVICE_PREFIX)?;
            Some((scheme.to_owned(), service["plugin"].as_str()?.to_owned()))
        })
        .collect();
    // A password manager that runs on demand is one while it is down.
    for (scheme, plugin) in vendetta_plugins::secrets_plugins() {
        if !found.iter().any(|(served, _)| served == scheme) {
            found.push((scheme.to_owned(), plugin.to_owned()));
        }
    }
    found.sort();
    found
}

/// Whether `scheme`'s provider runs on demand and is down now: what it said
/// last stands until something asks it.
pub fn asleep(scheme: &str) -> bool {
    vendetta_plugins::secrets_plugin(scheme)
        .is_some_and(|_| !vendetta_plugins::services::declares(&service_for(scheme), STATUS))
}

/// Whether the plugin serving `scheme` is Vendetta's own as shipped, whose failures are
/// fixed words ([`ErrorCode`]'s, never pass-cli's output or a name). Another's could
/// hold anything it was given.
fn words_are_fixed(scheme: &str) -> bool {
    served().iter().any(|(served, plugin)| {
        served == scheme
            && matches!(plugin.as_str(), "proton-pass" | "local-secrets")
            && vendetta_plugins::as_shipped(plugin)
    })
}

/// What a call of `method` that got no answer, or none that reads, adds: a save may have
/// happened all the same.
pub(crate) fn unclear(method: &str) -> &'static str {
    if [SAVE, crate::people::secrets::SAVE].contains(&method) {
        "; it may have saved the item, so search before saving again"
    } else {
        ""
    }
}

/// What a failed call of `method` answers: the provider's code, with its words only where
/// they are `fixed`, else the code's own. A provider's refusal is never told as the
/// owner's, nor as what became of a request.
fn failure(service: &str, method: &str, error: &anyhow::Error, fixed: bool) -> anyhow::Error {
    let text = &format!("{error:#}");
    if error.is::<NotCalled>() {
        return if text.starts_with("service_unknown") {
            coded(ErrorCode::Unavailable, &format!("{service} stopped"))
        } else {
            coded(ErrorCode::Failed, text)
        };
    }
    if let Some(code) = ErrorCode::of(text) {
        let words = text
            .strip_prefix(code.as_str())
            .and_then(|rest| rest.strip_prefix(':'))
            .map_or("", str::trim);
        let words = match code {
            _ if fixed && !words.is_empty() => words,
            ErrorCode::Denied | ErrorCode::Pending | ErrorCode::Expired => {
                "the password manager refused it"
            }
            _ => "",
        };
        return coded(code, words);
    }
    let unclear = unclear(method);
    if text.starts_with("service_gone") {
        coded(
            ErrorCode::Unavailable,
            &format!("{service} stopped{unclear}"),
        )
    } else {
        coded(
            ErrorCode::Failed,
            &format!("{service} {method} failed{unclear}"),
        )
    }
}

/// Calls `method` of `scheme`'s provider, waiting up to `wait` for one to
/// declare it. One that runs on demand is asked for, unless the call is a
/// background read (not `ask`), and is waited for while it starts.
fn call<A: Serialize, R: DeserializeOwned>(
    scheme: &str,
    method: &str,
    args: &A,
    wait: Duration,
    ask: bool,
    stop: &AtomicBool,
) -> Result<R> {
    call_for(scheme, method, args, wait, ask, None, stop)
}

/// [`call`], on behalf of plugin `on_behalf` (`secrets::on_behalf_of`) when named.
fn call_for<A: Serialize, R: DeserializeOwned>(
    scheme: &str,
    method: &str,
    args: &A,
    wait: Duration,
    ask: bool,
    on_behalf: Option<&str>,
    stop: &AtomicBool,
) -> Result<R> {
    let service = service_for(scheme);
    let wait = match vendetta_plugins::secrets_plugin(scheme) {
        Some(plugin) if ask => {
            vendetta_plugins::demand(plugin);
            wait.max(STARTING)
        }
        _ => wait,
    };
    let until = Instant::now() + wait;
    while !vendetta_plugins::services::declares(&service, method) {
        if stop.load(Ordering::Acquire) {
            bail!("secrets_failed: the caller went");
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(coded(
                ErrorCode::Unavailable,
                &format!("no plugin serves {service}"),
            ));
        }
        std::thread::sleep(left.min(LOOK));
    }
    let answer = vendetta_plugins::services::call_as_worker(
        &service,
        method,
        serde_json::to_value(args)?,
        on_behalf,
        Some(DEADLINE),
        stop,
    )
    .map_err(|error| {
        let fixed = method == SAVE && words_are_fixed(scheme);
        failure(&service, method, &error, fixed)
    })?;
    serde_json::from_value::<R>(answer).map_err(|_| {
        coded(
            ErrorCode::Failed,
            &format!("{service} answered {method} wrongly{}", unclear(method)),
        )
    })
}

/// The worker's own call to `scheme`'s provider, with routing's waiting and
/// error mapping: for callers outside this module.
pub(crate) fn provider_call(
    scheme: &str,
    method: &str,
    args: Value,
    wait: Duration,
    stop: &AtomicBool,
) -> Result<Value> {
    call(scheme, method, &args, wait, true, stop)
}

pub fn status(scheme: &str, ask: bool, stop: &AtomicBool) -> Result<ProviderStatus> {
    call(
        scheme,
        STATUS,
        &Value::Object(Default::default()),
        Duration::ZERO,
        ask,
        stop,
    )
}

pub fn search(
    scheme: &str,
    args: &SearchArgs,
    ask: bool,
    stop: &AtomicBool,
) -> Result<SearchResult> {
    call(scheme, SEARCH, args, Duration::ZERO, ask, stop)
}

pub fn describe(reference: &SecretRef, wait: Duration, stop: &AtomicBool) -> Result<Described> {
    call(
        reference.scheme(),
        DESCRIBE,
        &DescribeArgs {
            reference: reference.clone(),
        },
        wait,
        true,
        stop,
    )
}

pub fn save(
    scheme: &str,
    args: &vendetta_protocol::secrets::SaveArgs,
    stop: &AtomicBool,
) -> Result<vendetta_protocol::secrets::Saved> {
    call(scheme, SAVE, args, Duration::ZERO, true, stop)
}

pub fn urls(
    scheme: &str,
    args: &vendetta_protocol::secrets::UrlsArgs,
    stop: &AtomicBool,
) -> Result<Vec<String>> {
    let found: vendetta_protocol::secrets::ItemUrls = call(
        scheme,
        vendetta_protocol::secrets::URLS,
        args,
        Duration::ZERO,
        true,
        stop,
    )?;
    Ok(found.urls)
}

pub fn reveal(scheme: &str, args: &RevealArgs, stop: &AtomicBool) -> Result<Revealed> {
    let revealed: Revealed = call(scheme, REVEAL, args, Duration::ZERO, true, stop)?;
    if revealed.value.expose().len() > vendetta_protocol::secrets::MAX_VALUE {
        return Err(coded(ErrorCode::TooLarge, ""));
    }
    Ok(revealed)
}

/// What `scheme`'s provider is for the items a plugin keeps: one that serves
/// `update` keeps owners ([`vendetta_secrets::plugin_api`]). The worker and the
/// coordinator both read their own services registry through this.
pub fn plugin_provider(scheme: &str) -> vendetta_secrets::plugin_api::Provider {
    use vendetta_secrets::plugin_api::Provider;
    let service = service_for(scheme);
    if vendetta_plugins::services::declares(&service, vendetta_protocol::secrets::UPDATE) {
        Provider::Owning
    } else if vendetta_plugins::services::declares(&service, REVEAL) || asleep(scheme) {
        // A manager that runs on demand and sleeps now serves no update either.
        Provider::Plain
    } else if scheme == "local" && vendetta_plugins::is_enabled("local-secrets") {
        // Enabled here and not up yet: a cold start declares late.
        Provider::Starting
    } else {
        Provider::None
    }
}

/// A call of `scheme`'s provider for a plugin's own items, as the host itself
/// or on behalf of the plugin (`on_behalf`), answered as the provider did.
pub fn plugin_call(
    scheme: &str,
    method: &str,
    args: Value,
    on_behalf: Option<&str>,
    stop: &AtomicBool,
) -> Result<Value> {
    call_for(scheme, method, &args, Duration::ZERO, true, on_behalf, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_save_says_why_and_never_what_another_plugin_printed() {
        let said = |text: &str, fixed: bool| {
            failure("secrets-x", SAVE, &anyhow::anyhow!(text.to_owned()), fixed).to_string()
        };
        let down = "secrets_failed: Proton Pass is unreachable";
        assert_eq!(said(down, true), down);
        // Another's words may hold anything it was given.
        let theirs = said("secrets_failed: could not store fixture-value", false);
        assert!(!theirs.contains("fixture-value"), "{theirs}");
        assert!(theirs.starts_with("secrets_failed: the password manager"));
        // A code alone, and no code at all, still say something.
        let bare = said("secrets_read_only", true);
        assert!(bare.starts_with("secrets_read_only: "), "{bare}");
        // Its refusal is not the owner's.
        for code in ["secrets_denied", "secrets_pending", "secrets_expired"] {
            let refused = said(&format!("{code}: fixture-value may not write"), false);
            assert_eq!(refused, format!("{code}: the password manager refused it"));
        }
        // Refused before the provider was asked: nothing was saved.
        for (text, code) in [
            ("service_unknown: no service", "secrets_unavailable"),
            ("service_busy: 4 calls under way", "secrets_failed"),
            ("service_too_large: takes at most 1 bytes", "secrets_failed"),
            ("service_refused: not for this caller", "secrets_failed"),
        ] {
            let error = NotCalled(text.to_owned()).into();
            let refused = failure("secrets-x", SAVE, &error, false).to_string();
            assert!(refused.starts_with(code), "{refused}");
            assert!(!refused.contains("may have saved"), "{refused}");
        }
        // The same words from a provider that ran are its answer.
        for text in [
            "service_gone: its plugin stopped",
            "service_too_large: answers at most 1 bytes",
            "service_timeout: it did not answer in time",
            "service_cancelled: the caller went",
            "fixture-value",
        ] {
            let unclear = said(text, true);
            assert!(unclear.contains("may have saved"), "{unclear}");
            assert!(!unclear.contains("fixture-value"), "{unclear}");
        }
    }
}
