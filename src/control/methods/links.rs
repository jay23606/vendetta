//! `check_links`: which `vendetta://` links in an agent's final reply open
//! nothing, for its harness integration to tell it before its turn ends.
//! Only what is surely broken is named; anything unsure passes.

use super::*;
use std::time::{Duration, Instant};
use vendetta_protocol::reference;
use vendetta_protocol::rpc::control::{CheckLinks, Links, Unresolved};

pub(super) const METHODS: &[Method] = &[("check_links", check_links)];

/// The most links one reply is checked for, and of text read.
const MAX_LINKS: usize = 32;
const MAX_TEXT: usize = 256 * 1024;
/// How long the whole check takes at most: what is left unread passes.
const BUDGET: Duration = Duration::from_millis(2500);
/// Final replies `read_agent_history` returns at most.
const HISTORY: usize = 60;
const HISTORY_METHOD: &str = "read_agent_history";

fn check_links(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let CheckLinks { text } = serde_json::from_value(arguments)?;
    let deadline = Instant::now() + BUDGET;
    let mut end = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // This worker's own answer first, for every link: another worker is asked
    // only of what is not here, and one that hangs holds back no other word.
    let mut found = Vec::new();
    let mut here = Listing::Unread;
    for link in links(&text[..end]).into_iter().take(MAX_LINKS) {
        if Instant::now() >= deadline {
            break;
        }
        let judged = judge(control, &link, &mut here, deadline);
        if !matches!(judged, Judged::Passes) {
            found.push((link, judged));
        }
    }
    let mut there = Listing::Unread;
    let mut unresolved = Vec::new();
    for (link, judged) in found {
        let reason = match judged {
            Judged::Passes => None,
            Judged::Broken(why) => Some(why),
            Judged::NotHere(parsed, why) => {
                (!opens_elsewhere(control, &parsed, &mut there, deadline)).then(|| why.to_owned())
            }
        };
        if let Some(reason) = reason {
            unresolved.push(Unresolved { link, reason });
        }
    }
    Ok(serde_json::to_value(Links { unresolved })?)
}

/// What this worker alone says of a link.
enum Judged {
    /// It opens something, or nothing sure can be said.
    Passes,
    /// It surely opens nothing, and why.
    Broken(String),
    /// A conversation link that opens nothing here, and why it opens nothing
    /// at all once no other worker has it.
    NotHere(reference::Reference, &'static str),
}

/// Conversations as one place lists them, read once.
enum Listing {
    Unread,
    /// Not all of them could be read.
    Partly(Vec<Value>),
    Whole(Vec<Value>),
}

impl Listing {
    fn entries(&self) -> &[Value] {
        match self {
            Self::Unread => &[],
            Self::Partly(entries) | Self::Whole(entries) => entries,
        }
    }
}

/// Each distinct `vendetta://` link in `text`, as written: a Markdown link's
/// target or a bare word, without the punctuation that ends a sentence.
pub(crate) fn links(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("vendetta://") {
        let start = from + at;
        let end = text[start..]
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        ')' | '(' | '<' | '>' | '[' | ']' | '"' | '\'' | '`' | '|'
                    )
            })
            .map_or(text.len(), |len| start + len);
        let link = text[start..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
        if !found.iter().any(|seen| seen == link) {
            found.push(link.to_owned());
        }
        from = end.max(start + 1);
    }
    found
}

/// What this worker, its sandboxes and its people say of `link`.
fn judge(control: &mut Control, link: &str, here: &mut Listing, deadline: Instant) -> Judged {
    let lower = link.to_ascii_lowercase();
    if lower.starts_with(reference::PREFIX) {
        let Some(parsed) = reference::parse(link) else {
            return Judged::Broken(
                "not a chat or reply link: they are vendetta://conversation/HASH and …/HASH/reply/ANCHOR, \
                 32 and 16 hex digits"
                    .into(),
            );
        };
        if matches!(here, Listing::Unread) {
            *here = conversations(control).map_or(Listing::Partly(Vec::new()), Listing::Whole);
        }
        // Unread, nothing is sure.
        let Listing::Whole(entries) = &*here else {
            return Judged::Passes;
        };
        let named = named(entries, &parsed);
        if named.is_empty() {
            // A sandbox lists its own agents only: the link may open on its host.
            return match vendetta_instance::var_os(vendetta_protocol::SANDBOX_ENV) {
                Some(_) => Judged::Passes,
                None => Judged::NotHere(parsed, "no conversation Vendetta knows has it"),
            };
        }
        return if reply_lacks(&parsed, &named, deadline, |id| {
            control.call_here(HISTORY_METHOD, json!({"id": id, "limit": HISTORY}))
        }) {
            Judged::NotHere(parsed, "that conversation has no such reply")
        } else {
            Judged::Passes
        };
    }
    if let Some(rest) = lower.strip_prefix("vendetta://page/") {
        let rest = &link[link.len() - rest.len()..];
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let Some((plugin, page)) = rest
            .split_once('/')
            .filter(|(p, page)| !p.is_empty() && !page.is_empty())
        else {
            return Judged::Broken("not a page link: they are vendetta://page/PLUGIN/PAGE".into());
        };
        // A plugin not running now may be restarting: unsure.
        if !vendetta_plugins::ui::runs(plugin) {
            return Judged::Passes;
        }
        // Published, or built when a device opens it.
        if vendetta_plugins::ui::read_page(plugin, page, Some(u64::MAX)).is_ok()
            || vendetta_plugins::ui::wanted(plugin, page)
        {
            return Judged::Passes;
        }
        return Judged::Broken(format!("the {plugin} plugin has no page {page}"));
    }
    Judged::Broken("not a kind of link agents send: chat, reply, and page links are".into())
}

/// Whether another worker's conversation is what a link names, or may be: one
/// that does not answer in time leaves it unsure.
fn opens_elsewhere(
    control: &mut Control,
    parsed: &reference::Reference,
    there: &mut Listing,
    deadline: Instant,
) -> bool {
    use crate::worker::fleet;
    if matches!(there, Listing::Unread) {
        let (entries, whole) = if control.sees_fleet() {
            fleet::conversations(control, deadline)
        } else {
            let alone = !vendetta_projects::projects::registry::coordinated();
            (Vec::new(), alone)
        };
        *there = if whole {
            Listing::Whole(entries)
        } else {
            Listing::Partly(entries)
        };
    }
    let named = named(there.entries(), parsed);
    if named.is_empty() {
        return !matches!(there, Listing::Whole(_));
    }
    !reply_lacks(parsed, &named, deadline, |id| {
        let args = json!({"id": id, "limit": HISTORY});
        fleet::read_by(control, HISTORY_METHOD, &args, deadline)
    }) || !matches!(there, Listing::Whole(_))
}

/// The handles of the conversations `parsed` names: two places may hold it,
/// after a move.
fn named(entries: &[Value], parsed: &reference::Reference) -> Vec<Value> {
    entries
        .iter()
        .filter(|entry| {
            entry["conversation_key"]
                .as_str()
                .is_some_and(|key| reference::names(key, &parsed.hash))
        })
        .map(|entry| entry["id"].clone())
        .collect()
}

/// Whether `parsed` names a reply that none of the conversations `ids` has:
/// false when any may have it.
fn reply_lacks(
    parsed: &reference::Reference,
    ids: &[Value],
    deadline: Instant,
    mut history: impl FnMut(&Value) -> Result<Value>,
) -> bool {
    let Some(anchor) = &parsed.anchor else {
        return false;
    };
    ids.iter().all(|id| {
        if id.is_null() || Instant::now() >= deadline {
            return false;
        }
        let Ok(history) = history(id) else {
            return false;
        };
        let Some(messages) = history["messages"].as_array() else {
            return false;
        };
        history["supported"] == true
            && messages.len() < HISTORY
            && messages
                .iter()
                .all(|message| message["anchor"] != anchor.as_str())
    })
}

/// Every live and recorded conversation of this worker, its sandboxes and its
/// people that the caller may see, with its handle.
fn conversations(control: &mut Control) -> Option<Vec<Value>> {
    let live = control.call_here("list_agents", json!({})).ok()?;
    let history = control
        .call_here("list_history", json!({"limit": 2000}))
        .ok()?;
    Some(
        live["agents"]
            .as_array()
            .into_iter()
            .chain(history["entries"].as_array())
            .flatten()
            .cloned()
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::links;

    #[test]
    fn finds_each_link_once_as_markdown_or_a_bare_word() {
        let text = "Done: [the fix](vendetta://conversation/ab/reply/cd), see vendetta://page/diff/change-1. \
                    Again [x](vendetta://conversation/ab/reply/cd) and `VENDETTA://page/apps/gym`, \
                    <vendetta://topic/1>";
        assert_eq!(
            links(text),
            [
                "vendetta://conversation/ab/reply/cd",
                "vendetta://page/diff/change-1",
                "VENDETTA://page/apps/gym",
                "vendetta://topic/1",
            ]
        );
        assert!(links("no links here").is_empty());
    }
}
