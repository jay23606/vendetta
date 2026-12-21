//! What Codex's `/model` picker offers, from its models cache, which Codex
//! itself renews when asked for its models: it does so by itself only while it
//! runs, so on a host where no one starts it the cache would stay as it was.

use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use vendetta_harness::{
    listing::{self, Keeper, Listing, millis, now_ms},
    probe,
    wire::ModelsRequest,
};

const CACHE_BYTES: u64 = 4 * 1024 * 1024;

/// How long Codex may take to renew its cache.
const RUN: Duration = Duration::from_secs(30);
/// What a worker an agent started may hold of that agent's login.
const UNSET: [&str; 2] = ["CODEX_ACCESS_TOKEN", "CODEX_AUTHAPI_BASE_URL"];

static KEEPER: Keeper<Cache> = Keeper::new(listing::RETRY);

/// What a Codex started as `request` says lists; a stale cache is renewed
/// behind the answer, or before it when `request` waits for that.
pub(crate) fn offered(request: &ModelsRequest) -> Vec<String> {
    let Some(home) = vendetta_harness::config_folder(&request.environment, "CODEX_HOME", ".codex")
    else {
        return Vec::new();
    };
    let cache = Cache {
        home,
        request: ModelsRequest {
            renewed: false,
            ..request.clone()
        },
    };
    // Only the owner's own worker runs their Codex unasked.
    if vendetta_harness::real_home::owners_own() {
        if request.renewed {
            KEEPER.settled(&cache);
        } else {
            KEEPER.asked(&cache);
        }
    }
    listed(&cache.home)
}

/// The models cache of Codex's home `home`, as a Codex started as `request`
/// says keeps it.
#[derive(Clone, Debug, PartialEq)]
struct Cache {
    home: PathBuf,
    request: ModelsRequest,
}

impl Cache {
    /// Whether Codex asks for this login's models: a ChatGPT login's, or an
    /// access token's of its own kind (the coordinator's login). On an API
    /// key, and signed out, it lists what it shipped with and keeps nothing.
    fn asks(&self) -> bool {
        if self.request.variable("CODEX_API_KEY").is_some() {
            return false;
        }
        if let Some(token) = self.request.variable("CODEX_ACCESS_TOKEN") {
            return token.starts_with("at-");
        }
        read_json(&self.home.join("auth.json"), CACHE_BYTES).is_some_and(|auth| {
            auth["tokens"].is_object()
                && auth["OPENAI_API_KEY"].is_null()
                && auth["auth_mode"] != "apikey"
        })
    }
}

impl Listing for Cache {
    fn stale_ms(&self) -> Option<i64> {
        if !self.asks() {
            return None;
        }
        let fetched = read_json(&self.home.join("models_cache.json"), CACHE_BYTES)
            .and_then(|cache| {
                chrono::DateTime::parse_from_rfc3339(cache["fetched_at"].as_str()?).ok()
            })
            .map(|fetched| fetched.timestamp_millis())
            // One from the future was written under a wrong clock.
            .filter(|fetched| *fetched <= now_ms());
        Some(fetched.map_or(0, |fetched| {
            fetched.saturating_add(millis(listing::fresh()))
        }))
    }

    /// `codex debug models` fetches the login's models into the cache, as a
    /// start does, and runs none.
    fn renew(&self) -> Result<()> {
        let command = self.request.command("codex", &["debug", "models"], &UNSET);
        probe::output(command, "codex-models", RUN).context("`codex debug models` failed")?;
        Ok(())
    }
}

/// What Codex's `/model` picker lists for its home `home`: the cached models
/// it shows, by priority.
pub(crate) fn listed(home: &Path) -> Vec<String> {
    let Some(cache) = read_json(&home.join("models_cache.json"), CACHE_BYTES) else {
        return Vec::new();
    };
    let mut listed: Vec<_> = cache["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["visibility"] == "list")
        .filter_map(|model| {
            Some((
                model["priority"].as_i64().unwrap_or(i64::MAX),
                label(&model["slug"])?,
            ))
        })
        .collect();
    listed.sort_by_key(|(priority, _)| *priority);
    listed.into_iter().map(|(_, slug)| slug).collect()
}

/// A regular file of at most `limit` bytes, as JSON.
fn read_json(path: &Path, limit: u64) -> Option<Value> {
    let file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// A short single-line string.
fn label(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty() && text.len() <= 128 && !text.chars().any(char::is_control))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn write(path: &Path, value: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }

    #[test]
    fn codex_offers_its_listed_models_by_priority() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        assert!(listed(home).is_empty());
        fs::write(home.join("models_cache.json"), "[").unwrap();
        assert!(listed(home).is_empty());
        write(&home.join("models_cache.json"), &json!({"models": []}));
        assert!(listed(home).is_empty());
        write(
            &home.join("models_cache.json"),
            &json!({"models": [
                {"slug": "gpt-luna", "visibility": "list", "priority": 9},
                {"slug": "gpt-reserve", "visibility": "hide", "priority": 4},
                {"slug": "gpt-astra", "visibility": "list", "priority": 2},
                {"visibility": "list", "priority": 1},
            ]}),
        );
        assert_eq!(listed(home), ["gpt-astra", "gpt-luna"]);
    }

    #[test]
    fn a_stale_cache_is_renewed_by_codex_behind_the_answer() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let home = directory.join("home");
        let cache = |fetched: i64, slug: &str| {
            json!({"fetched_at": chrono::DateTime::from_timestamp_millis(fetched).unwrap().to_rfc3339(),
                "models": [{"slug": slug, "visibility": "list", "priority": 1}]})
        };
        write(&home.join("models_cache.json"), &cache(1, "gpt-old"));
        write(&directory.join("next.json"), &cache(now_ms(), "gpt-new"));
        let program = directory.join("codex");
        let run = |script: &str| {
            fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            let mut mode = fs::metadata(&program).unwrap().permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
            fs::set_permissions(&program, mode).unwrap();
        };
        let mut cached = Cache {
            home: home.clone(),
            request: ModelsRequest {
                environment: vec![format!("CODEX_HOME={}", home.display())],
                arguments: vec!["-c".into(), "openai_base_url=\"x\"".into()],
                program: vec![program.to_str().unwrap().into()],
                renewed: false,
            },
        };
        // Signed out, or on an API key, Codex asks for no models.
        assert_eq!(cached.stale_ms(), None);
        let signed_in = |auth: Value| {
            write(&home.join("auth.json"), &auth);
            cached.stale_ms().is_some()
        };
        assert!(!signed_in(json!({"OPENAI_API_KEY": "k"})));
        assert!(!signed_in(json!({"OPENAI_API_KEY": "k", "tokens": {}})));
        assert!(!signed_in(
            json!({"auth_mode": "apikey", "OPENAI_API_KEY": null, "tokens": {}})
        ));
        assert!(signed_in(json!({"OPENAI_API_KEY": null, "tokens": {}})));
        assert!(signed_in(json!({"auth_mode": "chatgpt", "tokens": {}})));
        fs::remove_file(home.join("auth.json")).unwrap();
        // The coordinator's login is a token of Codex's own kind.
        cached
            .request
            .environment
            .push("CODEX_ACCESS_TOKEN=at-vendetta-x".into());
        assert!(cached.stale_ms().unwrap() < now_ms());
        // Offline it prints what it shipped with, and leaves the cache.
        run("exit 1");
        assert!(cached.renew().is_err());
        assert_eq!(listed(&home), ["gpt-old"]);

        run(&format!(
            "echo \"$@\" > '{0}/args'; mv '{0}/next.json' \"$CODEX_HOME/models_cache.json\"",
            directory.display()
        ));
        let keeper: &'static Keeper<Cache> = Box::leak(Box::new(Keeper::new(listing::RETRY)));
        keeper.settled(&cached);
        assert_eq!(listed(&home), ["gpt-new"]);
        assert!(cached.stale_ms().unwrap() > now_ms());
        assert_eq!(
            fs::read_to_string(directory.join("args")).unwrap(),
            "debug models -c openai_base_url=\"x\"\n"
        );
    }
}
