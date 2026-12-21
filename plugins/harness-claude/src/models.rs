//! What Claude Code's `/model` picker offers the login an agent starts on,
//! and what keeps it current: on the coordinator's login, what its account
//! lists (`GET /v1/models` through the socket its agents use); on this host's
//! own, the catalog Claude Code caches, which Claude renews when asked for.
//! An agent never does either for the proxied login: it runs without
//! nonessential traffic, so its Claude fetches no catalog.

use crate::usage::account_json;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs,
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use vendetta_harness::{
    listing::{self, Keeper, Listing, millis, now_ms},
    probe,
    usage::{label, read_json},
    wire::{ModelsRequest, OfferedModel as Model},
};
use vendetta_socket_proxy::http::{Framing, LOGIN_AS_IS, framing, read_response_head, relay};

const CATALOG_BYTES: u64 = 1024 * 1024;
/// The largest model list read from the login's proxy, and its saved copy.
const LIST_BYTES: u64 = 4 * 1024 * 1024;
/// How long asking the login's proxy, or running Claude, may take.
const ASK: Duration = Duration::from_secs(20);
const RUN: Duration = Duration::from_secs(30);

/// Claude Code's aliases, which always reach the newest model of each family;
/// without a list (an API key, or one not fetched yet) these are what every
/// account takes.
const CLAUDE_ALIASES: [(&str, &str); 3] = [
    ("opus", "Opus (latest)"),
    ("sonnet", "Sonnet (latest)"),
    ("haiku", "Haiku (latest)"),
];

/// The families in the order Claude's own picker shows them; the API lists by
/// age. Any other comes after, newest first.
const LINES: [&str; 4] = ["opus", "fable", "sonnet", "haiku"];

/// Claude started without a message: it settles its catalog, and no model runs.
const CATALOG_ARGS: [&str; 10] = [
    "-p",
    "--safe-mode",
    "--tools",
    "",
    "--no-session-persistence",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
];
/// What gives Claude a login with no catalog, a key's or a gateway's, or
/// keeps it from fetching one.
const NO_CATALOG: [&str; 4] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
];
const INITIALIZE: &str = "{\"type\":\"control_request\",\"request_id\":\"catalog\",\"request\":{\"subtype\":\"initialize\"}}\n";
/// What a worker an agent started may hold of that agent's login.
const UNSET: [&str; 3] = ["ANTHROPIC_", "CLAUDECODE", "CLAUDE_CODE_"];

static KEEPER: Keeper<List> = Keeper::new(listing::RETRY);

/// What an agent started as `request` says may pick; a stale list is renewed
/// behind the answer, or before it when `request` waits for that.
pub fn offered(request: &ModelsRequest) -> Vec<Model> {
    let Some(list) = List::of(request, &vendetta_protocol_rt::state_directory()) else {
        return Vec::new();
    };
    // Only the owner's own worker runs their Claude unasked.
    if matches!(list, List::Shared { .. }) || vendetta_harness::real_home::owners_own() {
        if request.renewed {
            KEEPER.settled(&list);
        } else {
            KEEPER.asked(&list);
        }
    }
    list.models()
}

/// Where the models of the login an agent starts on are listed.
#[derive(Clone, Debug, PartialEq)]
enum List {
    /// A proxied login's, asked for on `socket` and kept in `kept`.
    Shared { socket: PathBuf, kept: PathBuf },
    /// The login of Claude's configuration folder `config`.
    Own {
        config: PathBuf,
        request: ModelsRequest,
    },
}

/// A proxied login's models as last read, by id and name.
#[derive(Serialize, Deserialize)]
struct Kept {
    socket: PathBuf,
    fetched_ms: i64,
    models: Vec<(String, String)>,
}

impl List {
    fn of(request: &ModelsRequest, state: &Path) -> Option<Self> {
        if let Some(socket) = request.variable("ANTHROPIC_UNIX_SOCKET") {
            return Some(Self::Shared {
                socket: socket.into(),
                kept: state.join("claude-models.json"),
            });
        }
        Some(Self::Own {
            config: vendetta_harness::config_folder(
                &request.environment,
                "CLAUDE_CONFIG_DIR",
                ".claude",
            )?,
            request: ModelsRequest {
                renewed: false,
                ..request.clone()
            },
        })
    }

    fn models(&self) -> Vec<Model> {
        match self {
            // Nothing of this host's own Claude account, which is another's.
            Self::Shared { .. } => self.kept().map_or_else(aliases, |kept| {
                kept.models
                    .into_iter()
                    .map(|(id, name)| model(id, name))
                    .collect()
            }),
            Self::Own { config, .. } => cached(config),
        }
    }

    /// What was last read of this proxied login.
    fn kept(&self) -> Option<Kept> {
        let Self::Shared { socket, kept } = self else {
            return None;
        };
        let kept: Kept = serde_json::from_value(read_json(kept, LIST_BYTES)?).ok()?;
        (kept.socket == *socket && !kept.models.is_empty()).then_some(kept)
    }
}

impl Listing for List {
    fn stale_ms(&self) -> Option<i64> {
        let now = now_ms();
        let (fetched, stale) = match self {
            Self::Shared { .. } => {
                let fetched = self.kept().map_or(0, |kept| kept.fetched_ms);
                (fetched, fetched.saturating_add(millis(listing::fresh())))
            }
            Self::Own { config, request } => {
                let settings = read_json(&config.join("settings.json"), LIST_BYTES);
                let set = |name: &&str| {
                    request.variable(name).is_some()
                        || settings
                            .as_ref()
                            .is_some_and(|s| s["env"][name].is_string())
                };
                if NO_CATALOG.iter().any(set) {
                    return None;
                }
                newest_catalog(config, &organization(&account_json(config)?)?)
                    .map_or((0, 0), |catalog| catalog_times(&catalog))
            }
        };
        // One from the future was written under a wrong clock.
        Some(if fetched == 0 || fetched > now {
            0
        } else {
            stale
        })
    }

    fn renew(&self) -> Result<()> {
        match self {
            Self::Shared { socket, kept } => {
                let models = newest_of_each_line(&ask(socket, Instant::now() + ASK)?);
                ensure!(!models.is_empty(), "The login's model list names none");
                let kept_now = Kept {
                    socket: socket.clone(),
                    fetched_ms: now_ms(),
                    models,
                };
                vendetta_protocol_rt::write_private(kept, &serde_json::to_vec(&kept_now)?)
            }
            Self::Own { config, request } => {
                let command = request.command("claude", &CATALOG_ARGS, &UNSET);
                // Its account file is large, and names one account throughout.
                let organization = account_json(config)
                    .and_then(|account| organization(&account))
                    .context("Claude is signed out")?;
                let renewed = || {
                    newest_catalog(config, &organization)
                        .is_some_and(|catalog| catalog_times(&catalog).1 > now_ms())
                };
                ensure!(
                    probe::until(command, "claude-models", RUN, INITIALIZE, renewed)?,
                    "Claude did not renew its model catalog"
                );
                Ok(())
            }
        }
    }
}

/// `GET /v1/models` on the login's `socket`, which adds the token: nothing
/// here holds one. The login is used as it is, never refreshed for this, which
/// takes a model turn.
fn ask(socket: &Path, deadline: Instant) -> Result<Value> {
    let stream = vendetta_protocol_rt::bounded::connect(socket, deadline)
        .context("The login's socket does not answer")?;
    let within = || vendetta_protocol_rt::bounded::Within::new(&stream, deadline);
    write!(
        within(),
        "GET /v1/models?limit=1000 HTTP/1.1\r\nHost: localhost\r\nanthropic-version: 2023-06-01\r\n{LOGIN_AS_IS}: 1\r\nConnection: close\r\n\r\n"
    )?;
    let mut answer = BufReader::new(within().take(LIST_BYTES));
    let (status, _, headers) = read_response_head(&mut answer)?;
    // Its body may name the account: only the status is told.
    ensure!(status == 200, "The login's proxy answered {status}");
    let mut body = Vec::new();
    match framing(&headers, false)? {
        Framing::None => bail!("The login's proxy answered nothing"),
        framing => relay(
            framing,
            &mut answer,
            &mut std::io::sink(),
            Some(LIST_BYTES),
            &mut |bytes| body.extend_from_slice(bytes),
        )?,
    };
    serde_json::from_slice(&body).context("The login's model list is no JSON")
}

/// What Claude's picker shows of an account's models: the newest of each
/// family that is not on its way out, by id and name.
fn newest_of_each_line(answer: &Value) -> Vec<(String, String)> {
    let mut listed: Vec<&Value> = answer["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| {
            model["lifecycle"]
                .as_str()
                .is_none_or(|stage| stage == "active")
        })
        .collect();
    let created = |model: &Value| {
        model["created_at"]
            .as_str()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map_or(0, |at| at.timestamp_millis())
    };
    listed.sort_by_key(|model| std::cmp::Reverse(created(model)));
    let mut lines = HashSet::new();
    let mut newest: Vec<(usize, String, String)> = listed
        .into_iter()
        .filter_map(|model| {
            let id = label(&model["id"]).filter(|id| vendetta_harness::valid_model(id))?;
            let line = label(&model["line"]).unwrap_or_else(|| id.clone());
            let place = LINES
                .iter()
                .position(|known| *known == line)
                .unwrap_or(LINES.len());
            let name = label(&model["display_name"]).unwrap_or_else(|| id.clone());
            let name = name.strip_prefix("Claude ").unwrap_or(&name).to_owned();
            lines.insert(line).then_some((place, id, name))
        })
        .collect();
    newest.sort_by_key(|(place, ..)| *place);
    newest.into_iter().map(|(_, id, name)| (id, name)).collect()
}

fn model(id: String, name: String) -> Model {
    Model {
        id,
        name,
        login: None,
        source: None,
    }
}

fn aliases() -> Vec<Model> {
    CLAUDE_ALIASES
        .map(|(id, name)| model(id.to_owned(), name.to_owned()))
        .to_vec()
}

fn organization(account: &Value) -> Option<String> {
    label(&account["oauthAccount"]["organizationUuid"])
}

/// What Claude Code cached for the account of configuration folder `config`:
/// the main models of its catalog, each by its id and name, then the extra
/// models the server offers the account (`additionalModelOptionsCache`, such
/// as a model's 1M-context form) that are not already listed.
fn cached(config: &Path) -> Vec<Model> {
    let account = account_json(config).unwrap_or(Value::Null);
    let mut models = organization(&account)
        .and_then(|organization| claude_catalog(config, &organization))
        .unwrap_or_else(aliases);
    for option in account["additionalModelOptionsCache"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(id) = label(&option["value"]) else {
            continue;
        };
        if option["disabled"] == true || models.iter().any(|m| m.id.eq_ignore_ascii_case(&id)) {
            continue;
        }
        let name = extra_name(&id, option, &models);
        models.push(model(id, name));
    }
    models
}

/// An extra model's name: its base model's, else the first part of the
/// server's description ("Fable 5.2 · Most capable…"), else its label; a
/// 1M-context form says so.
fn extra_name(id: &str, option: &Value, listed: &[Model]) -> String {
    let lower = id.to_ascii_lowercase();
    let base = lower.strip_suffix("[1m]");
    let name = listed
        .iter()
        .find(|model| base.is_some_and(|base| model.id.eq_ignore_ascii_case(base)))
        .map(|model| model.name.clone())
        .or_else(|| {
            label(&option["description"])
                .and_then(|text| text.split(" · ").next().map(str::trim).map(str::to_owned))
                .filter(|text| !text.is_empty())
        })
        .or_else(|| label(&option["label"]))
        .unwrap_or_else(|| id.to_owned());
    if base.is_some() && !name.contains("1M") {
        format!("{name} (1M context)")
    } else {
        name
    }
}

/// The newest catalog Claude Code fetched for `organization`.
fn newest_catalog(config: &Path, organization: &str) -> Option<Value> {
    let prefix = format!("{organization}-");
    fs::read_dir(config.join("cache/model-catalog"))
        .ok()?
        .flatten()
        .take(32)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with("-cc.json"))
        })
        .filter_map(|entry| read_json(&entry.path(), CATALOG_BYTES))
        .max_by_key(|value| value["fetchedAt"].as_i64().unwrap_or(0))
}

/// When that catalog was fetched and when it is stale (ms).
fn catalog_times(catalog: &Value) -> (i64, i64) {
    let fetched = catalog["fetchedAt"].as_i64().unwrap_or(0);
    let stale = catalog["staleAt"]
        .as_i64()
        .unwrap_or_else(|| fetched.saturating_add(millis(listing::fresh())));
    (fetched, stale)
}

/// The main models of that catalog, by id and name.
fn claude_catalog(config: &Path, organization: &str) -> Option<Vec<Model>> {
    let main: Vec<_> = newest_catalog(config, organization)?["catalog"]["config"]["models"]
        .as_array()?
        .iter()
        .filter(|listed| listed["section"] == "main")
        .filter_map(|listed| {
            let id = label(&listed["id"])?;
            let name = label(&listed["name"]).unwrap_or_else(|| id.clone());
            Some(model(id, name))
        })
        .collect();
    (!main.is_empty()).then_some(main)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &Path, value: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }

    const ORG: &str = "725d59b1-be24-4e4f-a8a7-0daf76665fa0";

    fn account(config: &Path, extra: Value) {
        write(
            &config.join(".claude.json"),
            &json!({"oauthAccount": {"organizationUuid": ORG}, "additionalModelOptionsCache": extra}),
        );
    }

    fn catalog(config: &Path, name: &str, fetched: i64, models: Value) {
        write(
            &config.join("cache/model-catalog").join(name),
            &json!({"fetchedAt": fetched, "catalog": {"config": {
                "models": models,
                "provider_alias_targets": {
                    "fable": {"default": "claude-fable-5-2", "per_provider": {"gateway": "claude-fable-5"}},
                    "opus": {"default": "claude-opus-5-5"},
                    "sonnet": {"default": "claude-sonnet-5-5"},
                },
            }}}),
        );
    }

    #[test]
    fn claude_offers_its_catalogs_main_models_by_name_then_extra_ones() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        account(
            config,
            json!([
                {"value": "claude-fable-5-2[1m]", "label": "Fable", "description": "Fable 5.2"},
                {"value": "claude-mythos", "label": "Mythos", "description": ""},
                {"value": "claude-opus-5-5", "label": "Opus", "description": "Listed already"},
                {"value": "claude-off", "label": "Off", "description": "", "disabled": true},
                {"value": null, "label": "Default", "description": ""},
            ]),
        );
        let main = |id: &str, section: &str| {
            let name = id
                .strip_prefix("claude-")
                .map(|rest| {
                    let mut parts = rest.splitn(2, '-');
                    let family = parts.next().unwrap();
                    let version = parts.next().unwrap_or("").replace('-', ".");
                    format!("{}{} {version}", family[..1].to_uppercase(), &family[1..])
                })
                .unwrap();
            json!({"id": id, "name": name, "section": section})
        };
        catalog(
            config,
            &format!("{ORG}-0d72942d47fd-cc.json"),
            2,
            json!([
                main("claude-opus-5-5", "main"),
                main("claude-fable-5-2", "main"),
                main("claude-sonnet-5-5", "main"),
                {"id": "claude-haiku-5-5", "section": "main"},
                main("claude-opus-4-8", "overflow"),
            ]),
        );
        // An older fetch, and another organization's.
        catalog(
            config,
            &format!("{ORG}-aaaaaaaaaaaa-cc.json"),
            1,
            json!([main("claude-old", "main")]),
        );
        catalog(
            config,
            "00000000-0000-0000-0000-000000000000-0d72942d47fd-cc.json",
            3,
            json!([main("claude-other", "main")]),
        );
        assert_eq!(
            shown(cached(config)),
            [
                ("claude-opus-5-5", "Opus 5.5"),
                ("claude-fable-5-2", "Fable 5.2"),
                ("claude-sonnet-5-5", "Sonnet 5.5"),
                ("claude-haiku-5-5", "claude-haiku-5-5"),
                ("claude-fable-5-2[1m]", "Fable 5.2 (1M context)"),
                ("claude-mythos", "Mythos"),
            ]
        );
    }

    #[test]
    fn claude_without_a_catalog_offers_its_aliases_and_extra_ones() {
        let aliases = CLAUDE_ALIASES;
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        assert_eq!(shown(cached(config)), aliases);
        // Malformed account and catalog files read as missing.
        fs::write(config.join(".claude.json"), "{not json").unwrap();
        write(
            &config.join(format!("cache/model-catalog/{ORG}-0d72942d47fd-cc.json")),
            &json!({"catalog": {"config": {"models": "none"}}}),
        );
        assert_eq!(shown(cached(config)), aliases);
        // An empty catalog and no extra models.
        account(config, json!([]));
        catalog(config, &format!("{ORG}-0d72942d47fd-cc.json"), 1, json!([]));
        assert_eq!(shown(cached(config)), aliases);
        account(
            config,
            json!([{"value": "claude-fable-5-2[1m]", "label": "Fable", "description": "Fable 5.2 · Most capable"}]),
        );
        assert_eq!(
            shown(cached(config)).last().unwrap(),
            &("claude-fable-5-2[1m]", "Fable 5.2 (1M context)")
        );
    }

    const LONG: Duration = Duration::from_secs(20);

    /// `GET /v1/models` as the API answered it on 2026-12-21, but for sizes.
    fn answer(extra: &[(&str, &str, &str)]) -> Value {
        let row = |(id, name, created): &(&str, &str, &str)| {
            json!({"type": "model", "id": id, "display_name": name, "created_at": created,
                "line": id.split('-').nth(1), "lifecycle": "active"})
        };
        let mut data: Vec<Value> = extra.iter().map(row).collect();
        data.extend(
            [
                (
                    "claude-fable-5-2",
                    "Claude Fable 5.2",
                    "2026-11-09T18:30:00Z",
                ),
                (
                    "claude-haiku-5-5",
                    "Claude Haiku 5.5",
                    "2026-10-07T18:00:00Z",
                ),
                (
                    "claude-sonnet-5-5",
                    "Claude Sonnet 5.5",
                    "2026-09-28T00:00:00Z",
                ),
                ("claude-opus-5-5", "Claude Opus 5.5", "2026-09-21T16:24:00Z"),
                (
                    "claude-haiku-4-5-20251001",
                    "Claude Haiku 4.5",
                    "2025-10-15T00:00:00Z",
                ),
            ]
            .iter()
            .map(row),
        );
        json!({"data": data, "has_more": false})
    }

    const NEW: [(&str, &str, &str); 2] = [
        (
            "claude-sonnet-5-6",
            "Claude Sonnet 5.6",
            "2026-12-21T00:00:00Z",
        ),
        ("claude-opus-5-6", "Claude Opus 5.6", "2026-12-21T00:00:00Z"),
    ];

    /// The login's proxy: each request's head goes out on the channel, and is
    /// answered with what comes back, a status and a body.
    struct Proxy {
        heads: std::sync::mpsc::Receiver<String>,
        answers: std::sync::mpsc::Sender<(u16, String)>,
    }

    fn proxy(socket: &Path) -> Proxy {
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        let (head, heads) = std::sync::mpsc::channel();
        let (answers, answer) = std::sync::mpsc::channel::<(u16, String)>();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let mut client = client.unwrap();
                let mut read = Vec::new();
                while !read.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    client.read_exact(&mut byte).unwrap();
                    read.push(byte[0]);
                }
                let _ = head.send(String::from_utf8(read).unwrap());
                let Ok((status, body)) = answer.recv() else {
                    return;
                };
                // In chunks, as the API streams it.
                let _ = write!(
                    client,
                    "HTTP/1.1 {status} X\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                    body.len()
                );
            }
        });
        Proxy { heads, answers }
    }

    fn keeper() -> &'static Keeper<List> {
        Box::leak(Box::new(Keeper::new(listing::RETRY)))
    }

    fn shared(directory: &Path) -> List {
        let request = ModelsRequest {
            environment: vec![format!(
                "ANTHROPIC_UNIX_SOCKET={}",
                directory.join("claude.sock").display()
            )],
            ..ModelsRequest::default()
        };
        List::of(&request, directory).unwrap()
    }

    fn age(directory: &Path, fetched_ms: i64) {
        let path = directory.join("claude-models.json");
        let mut kept = read_json(&path, LIST_BYTES).unwrap();
        kept["fetched_ms"] = json!(fetched_ms);
        fs::write(path, kept.to_string()).unwrap();
    }

    const FIRST: [(&str, &str); 4] = [
        ("claude-opus-5-5", "Opus 5.5"),
        ("claude-fable-5-2", "Fable 5.2"),
        ("claude-sonnet-5-5", "Sonnet 5.5"),
        ("claude-haiku-5-5", "Haiku 5.5"),
    ];

    #[test]
    fn a_proxied_logins_stale_list_is_answered_at_once_and_renewed_behind_it() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let proxy = proxy(&directory.join("claude.sock"));
        let list = shared(directory);
        let keeper = keeper();
        // Nothing read yet: what every account takes, though the proxy is slow.
        assert_eq!(shown(list.models()), CLAUDE_ALIASES);
        keeper.asked(&list);
        let head = proxy.heads.recv_timeout(LONG).unwrap();
        assert!(
            head.starts_with("GET /v1/models?limit=1000 HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(head.contains(LOGIN_AS_IS), "{head}");
        assert!(!head.to_lowercase().contains("authorization"), "{head}");
        assert_eq!(shown(list.models()), CLAUDE_ALIASES);
        proxy.answers.send((200, answer(&[]).to_string())).unwrap();
        keeper.settled(&list);
        assert_eq!(shown(list.models()), FIRST);
        assert!(list.stale_ms().unwrap() > now_ms());

        // A new model, once the list is stale: the old one until it is read.
        age(directory, now_ms() - millis(listing::fresh()) - 1);
        keeper.asked(&list);
        proxy.heads.recv_timeout(LONG).unwrap();
        assert_eq!(shown(list.models()), FIRST);
        proxy.answers.send((200, answer(&NEW).to_string())).unwrap();
        keeper.settled(&list);
        let renewed = [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-fable-5-2", "Fable 5.2"),
            ("claude-sonnet-5-6", "Sonnet 5.6"),
            ("claude-haiku-5-5", "Haiku 5.5"),
        ];
        assert_eq!(shown(list.models()), renewed);

        // A refusal, an answer that is no list, and an empty one keep it.
        age(directory, 1);
        for (status, body) in [
            (503, "{}"),
            (401, "{}"),
            (200, "<html>"),
            (200, "{\"data\":[]}"),
        ] {
            proxy.answers.send((status, body.to_owned())).unwrap();
            assert!(list.renew().is_err(), "{status} {body}");
            proxy.heads.recv_timeout(LONG).unwrap();
            assert_eq!(shown(list.models()), renewed);
        }
    }

    #[test]
    fn offline_keeps_a_proxied_logins_list_and_another_login_never_sees_it() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let list = shared(directory);
        let kept = Kept {
            socket: directory.join("claude.sock"),
            fetched_ms: 1,
            models: newest_of_each_line(&answer(&[])),
        };
        write(
            &directory.join("claude-models.json"),
            &serde_json::to_value(kept).unwrap(),
        );
        // No socket there at all, as while the worker is not linked.
        assert!(list.renew().is_err());
        assert_eq!(shown(list.models()), FIRST);
        // One that never answers ends by its deadline.
        let _proxy = proxy(&directory.join("claude.sock"));
        let started = Instant::now();
        assert!(
            ask(
                &directory.join("claude.sock"),
                started + Duration::from_millis(100)
            )
            .is_err()
        );
        assert!(started.elapsed() < ASK);
        assert_eq!(shown(list.models()), FIRST);
        // This host's own login has its own list, and another socket's none yet.
        let config = directory.join("config");
        account(&config, json!([]));
        let own = List::of(
            &ModelsRequest {
                environment: vec![format!("CLAUDE_CONFIG_DIR={}", config.display())],
                ..ModelsRequest::default()
            },
            directory,
        )
        .unwrap();
        assert_eq!(shown(own.models()), CLAUDE_ALIASES);
        let other = List::Shared {
            socket: directory.join("other.sock"),
            kept: directory.join("claude-models.json"),
        };
        assert_eq!(shown(other.models()), CLAUDE_ALIASES);
    }

    #[test]
    fn a_picker_lists_each_familys_newest_active_model() {
        let mut models = answer(&NEW);
        let data = models["data"].as_array_mut().unwrap();
        // One on its way out never stands for its family, and a new family,
        // or a model naming none, comes last.
        data.insert(
            0,
            json!({"id": "claude-opus-5-7", "line": "opus", "lifecycle": "deprecated",
            "display_name": "Claude Opus 5.7", "created_at": "2026-12-30T00:00:00Z"}),
        );
        data.push(
            json!({"id": "claude-mythos-1", "line": "mythos", "lifecycle": "active",
            "display_name": "Claude Mythos 1", "created_at": "2026-12-01T00:00:00Z"}),
        );
        data.push(json!({"id": "bare"}));
        data.push(json!({"id": "--model", "line": "flag"}));
        let ids: Vec<_> = newest_of_each_line(&models)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            ids,
            [
                "claude-opus-5-6",
                "claude-fable-5-2",
                "claude-sonnet-5-6",
                "claude-haiku-5-5",
                "claude-mythos-1",
                "bare",
            ]
        );
    }

    /// A stand-in `claude` that fetches its catalog when started, as Claude
    /// does when the cached one is stale, and fails if it is sent a message.
    fn stand_in(directory: &Path, fetches: bool) -> String {
        let program = directory.join("claude");
        let catalog = directory.join("next.json");
        let fetch = if fetches {
            format!(
                "mv '{}' \"$CLAUDE_CONFIG_DIR/cache/model-catalog/{ORG}-0d72942d47fd-cc.json\"",
                catalog.display()
            )
        } else {
            "exit 1".into()
        };
        fs::write(
            &program,
            format!(
                "#!/bin/sh\nenv > '{0}/env'\necho \"$@\" > '{0}/args'\nread line\n\
                 echo \"$line\" > '{0}/sent'\n{fetch}\ncat >> '{0}/sent'\n",
                directory.display()
            ),
        )
        .unwrap();
        let mut mode = fs::metadata(&program).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        fs::set_permissions(&program, mode).unwrap();
        program.to_str().unwrap().to_owned()
    }

    #[test]
    fn this_hosts_own_catalog_is_renewed_by_claude_without_a_message() {
        let directory = tempfile::tempdir().unwrap();
        let directory = directory.path();
        let config = directory.join("config");
        let main = |id: &str, name: &str| json!({"id": id, "name": name, "section": "main"});
        account(&config, json!([]));
        catalog(
            &config,
            &format!("{ORG}-0d72942d47fd-cc.json"),
            1,
            json!([main("claude-opus-5-5", "Opus 5.5")]),
        );
        let own = |program: String, more: &[&str]| {
            let mut environment = vec![format!("CLAUDE_CONFIG_DIR={}", config.display())];
            environment.extend(more.iter().map(|&one| one.to_owned()));
            List::of(
                &ModelsRequest {
                    environment,
                    program: vec![program, "--lead".into()],
                    ..ModelsRequest::default()
                },
                directory,
            )
            .unwrap()
        };
        // A Claude that fetches nothing, as offline: the old list stays.
        let list = own(stand_in(directory, false), &[]);
        assert!(list.stale_ms().unwrap() < now_ms());
        assert!(list.renew().is_err());
        assert_eq!(shown(list.models()), [("claude-opus-5-5", "Opus 5.5")]);
        // A key or a gateway has no catalog to renew, nor does a Claude told
        // to fetch none, here or in its settings.
        for set in [
            "ANTHROPIC_API_KEY=k",
            "ANTHROPIC_AUTH_TOKEN=t",
            "ANTHROPIC_BASE_URL=http://gateway",
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
        ] {
            assert_eq!(own("claude".into(), &[set]).stale_ms(), None, "{set}");
            let (name, value) = set.split_once('=').unwrap();
            let settings = json!({"env": {name: value}});
            write(&config.join("settings.json"), &settings);
            assert_eq!(own("claude".into(), &[]).stale_ms(), None, "{settings}");
            fs::remove_file(config.join("settings.json")).unwrap();
        }
        // Nothing else of Anthropic's changes the login.
        for set in ["ANTHROPIC_MODEL=opus", "ANTHROPIC_LOG=debug"] {
            assert!(own("claude".into(), &[set]).stale_ms().is_some(), "{set}");
        }

        write(
            &directory.join("next.json"),
            &json!({"fetchedAt": now_ms(), "staleAt": now_ms() + 3_600_000, "catalog": {"config": {
                "models": [main("claude-opus-5-6", "Opus 5.6")]}}}),
        );
        let list = own(stand_in(directory, true), &["TERM=vt"]);
        keeper().settled(&list);
        assert_eq!(shown(list.models()), [("claude-opus-5-6", "Opus 5.6")]);
        assert!(list.stale_ms().unwrap() > now_ms());
        let told = |name: &str| fs::read_to_string(directory.join(name)).unwrap();
        assert_eq!(told("sent"), INITIALIZE, "no message, so no model turn");
        assert!(
            told("args").starts_with("--lead -p --safe-mode "),
            "{}",
            told("args")
        );
        let environment = told("env");
        assert!(environment.lines().any(|line| line == "TERM=vt"));
        assert!(
            environment
                .lines()
                .any(|line| line == "VENDETTA_INTERNAL=1")
        );
        assert!(
            !environment
                .lines()
                .any(|line| line.starts_with("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")),
            "it would fetch nothing"
        );
    }

    fn shown(models: Vec<Model>) -> Vec<(&'static str, &'static str)> {
        models
            .into_iter()
            .map(|m| (&*m.id.leak(), &*m.name.leak()))
            .collect()
    }
}
