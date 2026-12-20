//! The admin's skills and MCP servers as the tools plugin reports them, and
//! what of them each target may take. What is shared with whom is the
//! sharing store's (`crate::people::sharing`); each target carries what the
//! resolver gives it (`tools_targets`), less what cannot be shared now and
//! what the target has its own of. The `tools` plugin reports names,
//! descriptions, each server's tool names, and states
//! (`share_items_report`); a definition (command, env, URL, headers) never
//! reaches here.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock},
};

/// Report bounds: the admin may have many skills.
const MAX_ITEMS: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Skill,
    Mcp,
}

impl Kind {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "skill" | "skills" => Some(Self::Skill),
            "mcp" | "server" => Some(Self::Mcp),
            _ => None,
        }
    }
}

/// Names, by kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Set {
    #[serde(default)]
    pub skills: BTreeSet<String>,
    #[serde(default)]
    pub mcp: BTreeSet<String>,
    /// Tools picked one by one: `SERVER/TOOL`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tools: BTreeSet<String>,
}

impl From<&Set> for vendetta_protocol::rpc::ui::SharedNames {
    fn from(set: &Set) -> Self {
        Self {
            skills: set.skills.iter().cloned().collect(),
            mcp: set.mcp.iter().cloned().collect(),
            tools: set.tools.iter().cloned().collect(),
        }
    }
}

/// The tools plugin's latest report: `{skills, mcp}`, each item `{id, name,
/// description?, transport?, tools?, source, state, reason?}`.
fn reports() -> &'static Mutex<Option<Value>> {
    vendetta_instance::instance_local! {
        static REPORT: OnceLock<Mutex<Option<Value>>> = OnceLock::new();
    }
    REPORT.get_or_init(Mutex::default)
}

fn valid_item(item: &Value, kind: Kind) -> bool {
    let Some(fields) = item.as_object() else {
        return false;
    };
    let text = |key: &str, max: usize| item[key].as_str().is_some_and(|text| text.len() <= max);
    let known = fields.keys().all(|key| {
        matches!(
            (kind, key.as_str()),
            (_, "id" | "name" | "source" | "state" | "reason")
                | (Kind::Skill, "description")
                | (Kind::Mcp, "transport" | "tools")
        )
    });
    known
        && text("id", 64)
        && item["id"] == item["name"]
        && text("source", 128)
        && match kind {
            Kind::Skill => matches!(item["state"].as_str(), Some("ok" | "refused")),
            // A server that would not start stays shared, to start once it can.
            Kind::Mcp => matches!(item["state"].as_str(), Some("ok" | "refused" | "failed")),
        }
        && (item["reason"].is_null() || text("reason", 400))
        && match kind {
            Kind::Skill => item["description"].is_null() || text("description", 1200),
            Kind::Mcp => {
                matches!(item["transport"].as_str(), Some("stdio" | "http" | "sse"))
                    && (item["tools"].is_null()
                        || item["tools"].as_array().is_some_and(|tools| {
                            tools.len() <= MAX_ITEMS
                                && tools.iter().all(|tool| {
                                    tool.as_str()
                                        .is_some_and(|name| !name.is_empty() && name.len() <= 256)
                                })
                        }))
            }
        }
}

/// The plugin's report, kept until the next. Returns whether it changed.
pub fn report(value: Value) -> Result<bool> {
    let valid = value.as_object().is_some_and(|map| {
        map.keys()
            .all(|key| matches!(key.as_str(), "skills" | "mcp"))
    }) && [(Kind::Skill, "skills"), (Kind::Mcp, "mcp")]
        .into_iter()
        .all(|(kind, key)| {
            value[key].as_array().is_some_and(|items| {
                items.len() <= MAX_ITEMS && items.iter().all(|item| valid_item(item, kind))
            })
        });
    ensure!(
        valid,
        "share_items_report takes {{skills, mcp}} of names and states"
    );
    let mut kept = reports().lock().unwrap();
    let changed = kept.as_ref() != Some(&value);
    *kept = Some(value);
    Ok(changed)
}

/// The plugin ended: its report goes with it.
pub fn forget() -> bool {
    reports().lock().unwrap().take().is_some()
}

/// The plugin's latest report of `skills` or `mcp`; none while it has not
/// reported.
pub fn reported(key: &str) -> Option<Vec<Value>> {
    reports()
        .lock()
        .unwrap()
        .as_ref()
        .map(|report| report[key].as_array().cloned().unwrap_or_default())
}

fn shareable(kind: Kind) -> BTreeSet<String> {
    reported(match kind {
        Kind::Skill => "skills",
        Kind::Mcp => "mcp",
    })
    .unwrap_or_default()
    .into_iter()
    .filter(|item| matches!(item["state"].as_str(), Some("ok" | "failed")))
    .filter_map(|item| item["name"].as_str().map(str::to_owned))
    .collect()
}

/// `set` without what the plugin cannot share now: a server that would not
/// start stays, to start once it can; anything gone or refused goes.
pub(crate) fn shareable_now(mut set: Set) -> Set {
    let (skills, servers) = (shareable(Kind::Skill), shareable(Kind::Mcp));
    // Another gateway's (`NAME@PROVIDER`) is that gateway's to say.
    set.skills
        .retain(|name| remote(name).is_some() || skills.contains(name));
    set.mcp
        .retain(|name| remote(name).is_some() || servers.contains(name));
    set.tools.retain(|pick| {
        pick.split_once('/')
            .is_some_and(|(server, _)| remote(server).is_some() || servers.contains(server))
    });
    set
}

/// `NAME@PROVIDER`: another gateway's skill or server, as `(NAME, PROVIDER)`.
pub fn remote(key: &str) -> Option<(&str, &str)> {
    key.rsplit_once('@')
        .filter(|(name, provider)| !name.is_empty() && valid_provider(provider))
}

/// A provider's name: a worker's as the coordinator knows it, or `coordinator`.
pub fn valid_provider(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_report_with_anything_beside_names_and_states_is_refused() {
        for bad in [
            json!({"skills": [], "mcp": [{"id": "g", "name": "g", "transport": "stdio", "source": "user", "state": "ok", "command": "/bin/x"}]}),
            json!({"skills": [{"id": "a", "name": "a", "source": "s", "state": "ok", "env": {}}], "mcp": []}),
            json!({"skills": [], "mcp": [], "extra": 1}),
        ] {
            assert!(report(bad).is_err());
        }
    }
}
