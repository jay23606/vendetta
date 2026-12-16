//! The chat list as a view shows it, decided once for both apps: which
//! chats it hides, which project's section it keeps, what a search keeps,
//! and each chat once across the list. Never reordered: the server's order
//! (docs/app-protocol.md, Chat list) stays.
use crate::chat_list::{self, SearchChat};
use std::collections::{HashMap, HashSet};
use vendetta_app_wire::{ChatList, ListSection};

/// What the view reads of a chat this device holds; a row of a chat it does
/// not hold hides.
#[derive(Clone, Debug, Default)]
pub struct ViewChat<'a> {
    pub topic: &'a str,
    pub title: &'a str,
    /// Where it runs (`place::full`), empty when unnamed.
    pub place: &'a str,
    /// Its project's name, as its section is titled ("Other" without one).
    pub project: &'a str,
    pub group: Option<&'a str>,
    /// Its agent exited.
    pub exited: bool,
    /// A new agent's start, or a resume this device asked for: it shows
    /// though its agent exited.
    pub starting: bool,
    pub muted: bool,
    /// Its unread messages, as the chat engine counts them.
    pub unread: usize,
}

/// How a view shows the list.
#[derive(Clone, Debug, Default)]
pub struct ViewOptions<'a> {
    /// What a search keeps; empty keeps everything.
    pub query: &'a str,
    /// Exited chats show; without, an exited chat shows only while it starts
    /// again or has unread messages in a chat that is not muted.
    pub exited: bool,
    /// Only these sections, by ID, as a project's page shows its own; a
    /// search there finds by title alone.
    pub sections: Option<&'a [&'a str]>,
    /// Each chat once across the list (`once`).
    pub once: bool,
    /// With `once`, a section left without rows goes, as while searching.
    pub drop_empty: bool,
}

/// Whether a held chat hides from a view without exited chats.
fn hides(chat: &ViewChat) -> bool {
    chat.exited && !chat.starting && (chat.muted || chat.unread == 0)
}

/// The list as a view shows it.
pub fn view(list: &ChatList, chats: &[ViewChat], options: &ViewOptions) -> ChatList {
    let by_topic: HashMap<&str, &ViewChat> = chats.iter().map(|c| (c.topic, c)).collect();
    let mut seen = HashSet::new();
    let hidden: Vec<&str> = list
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .map(|r| r.topic.as_str())
        .filter(|id| seen.insert(*id))
        .filter(|id| by_topic.get(id).is_none_or(|c| !options.exited && hides(c)))
        .collect();
    let mut shown = if hidden.is_empty() {
        list.clone()
    } else {
        let groups: Vec<(&str, Option<&str>)> = chats.iter().map(|c| (c.topic, c.group)).collect();
        chat_list::shown(list, &hidden, &groups)
    };
    // The Master shows only while this device holds it.
    shown.master = shown.master.filter(|m| by_topic.contains_key(m.as_str()));
    if let Some(ids) = options.sections {
        shown.sections.retain(|s| ids.contains(&s.id.as_str()));
    }
    if !options.query.trim_matches([' ', '\t']).is_empty() {
        let searched: Vec<SearchChat> = chats
            .iter()
            .map(|c| SearchChat {
                topic: c.topic,
                title: c.title,
                place: c.place,
                project: c.project,
            })
            .collect();
        let home = options.sections.is_none();
        shown = chat_list::search(
            &shown,
            &searched,
            options.query.trim_matches([' ', '\t']),
            home,
        );
    }
    if options.once {
        once(&shown, options.drop_empty)
    } else {
        shown
    }
}

/// Each chat once across the list: a top-level row whose chat shows beneath
/// a manager in another section leaves its own section, with any team
/// beneath it there. A section left empty goes only with `drop_empty`, as
/// while searching; otherwise its project stays listed.
pub fn once(list: &ChatList, drop_empty: bool) -> ChatList {
    let nested: Vec<HashSet<&str>> = list
        .sections
        .iter()
        .map(|s| {
            s.rows
                .iter()
                .filter(|r| r.depth > 0)
                .map(|r| r.topic.as_str())
                .collect()
        })
        .collect();
    let elsewhere = |at: usize, id: &str| {
        nested
            .iter()
            .enumerate()
            .any(|(i, ids)| i != at && ids.contains(id))
    };
    let mut sections = Vec::with_capacity(list.sections.len());
    for (at, section) in list.sections.iter().enumerate() {
        let mut skipping = false;
        let rows: Vec<_> = section
            .rows
            .iter()
            .filter(|row| {
                if row.depth == 0 {
                    skipping = elsewhere(at, &row.topic);
                }
                !skipping
            })
            .cloned()
            .collect();
        if drop_empty && rows.is_empty() && !section.rows.is_empty() {
            continue;
        }
        sections.push(ListSection {
            id: section.id.clone(),
            title: section.title.clone(),
            rows,
        });
    }
    ChatList {
        master: list.master.clone(),
        sections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Chat {
        topic: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        place: String,
        #[serde(default)]
        project: String,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        exited: bool,
        #[serde(default)]
        starting: bool,
        #[serde(default)]
        muted: bool,
        #[serde(default)]
        unread: usize,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Case {
        name: String,
        #[serde(default)]
        query: String,
        #[serde(default)]
        exited: bool,
        #[serde(default)]
        sections: Option<Vec<String>>,
        #[serde(default)]
        once: bool,
        #[serde(default)]
        drop_empty: bool,
        shown: ChatList,
    }

    #[derive(Deserialize)]
    struct Fixture {
        list: ChatList,
        chats: Vec<Chat>,
        cases: Vec<Case>,
    }

    #[test]
    fn views_match_the_fixture() {
        let fixture: Fixture =
            serde_json::from_str(include_str!("../../../fixtures/kit/list_view.json")).unwrap();
        let chats: Vec<ViewChat> = fixture
            .chats
            .iter()
            .map(|c| ViewChat {
                topic: &c.topic,
                title: &c.title,
                place: &c.place,
                project: &c.project,
                group: c.group.as_deref(),
                exited: c.exited,
                starting: c.starting,
                muted: c.muted,
                unread: c.unread,
            })
            .collect();
        for case in &fixture.cases {
            let ids: Option<Vec<&str>> = case
                .sections
                .as_ref()
                .map(|s| s.iter().map(String::as_str).collect());
            let options = ViewOptions {
                query: &case.query,
                exited: case.exited,
                sections: ids.as_deref(),
                once: case.once,
                drop_empty: case.drop_empty,
            };
            assert_eq!(
                view(&fixture.list, &chats, &options),
                case.shown,
                "{}",
                case.name
            );
        }
    }
}
