//! Which of its shared server's conversations a Codex terminal shows, by the
//! title it gives itself: certain, or none. Any program run there can write a
//! title, so one that names a conversation another terminal opened counts only
//! with the name under Codex's composer too.

use crate::composer;
use pulldown_cmark::{Event, Parser, TagEnd};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use unicode_segmentation::UnicodeSegmentation;
use vendetta_harness::wire::{Shown, Viewer};

/// What Codex puts between a title's parts.
const PARTS: &str = " | ";
/// What Codex puts between the parts of the line under its composer, and
/// where it cuts it short.
const FOOTER_PARTS: &str = " · ";
const CUT: char = '…';
/// The most characters of a name in a title, of an id, and of a project.
const NAME: usize = 48;
const ID: usize = 32;
const PROJECT: usize = 24;
/// The most characters of a name Codex takes from the first prompt.
const NAMED_FROM_PROMPT: usize = 60;
/// A conversation the server has loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    pub(crate) first_prompt: Option<String>,
    /// The port of the terminal it was opened from.
    pub(crate) port: Option<u16>,
    /// Its rollout, once it has one.
    pub(crate) transcript: Option<PathBuf>,
    /// The folder it works in.
    pub(crate) folder: PathBuf,
    pub(crate) kind: Kind,
}

impl Loaded {
    /// The name its terminals give it, once they have one.
    fn name(&self) -> Option<String> {
        let first = || first_prompt_name(self.first_prompt.as_deref()?);
        self.name.clone().or_else(first)
    }

    /// Whether `title` is its project's name alone: that of its folder or of
    /// one above it.
    fn is_project(&self, title: &str) -> bool {
        let named = |folder: &Path| {
            folder
                .ancestors()
                .filter_map(|folder| folder.file_name())
                .any(|name| part(&name.to_string_lossy(), PROJECT) == title)
        };
        named(&self.folder)
            || self
                .folder
                .canonicalize()
                .is_ok_and(|folder| named(&folder))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A terminal's own.
    Terminal,
    /// A side chat, opened beside conversation `of`.
    Side { of: Option<String> },
    /// A sub-agent's, or one kept nowhere, such as the one that writes a name.
    Inner,
}

/// What Codex's `tui.terminal_title` setting has the terminals' titles say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Setting {
    /// The conversation's name, then the project, as Codex does unless told.
    Usual,
    /// The conversation's name or id, among other parts.
    Named,
    /// Neither.
    Silent,
}

impl Setting {
    /// By the setting's value, null while unset.
    pub(crate) fn of(items: &Value) -> Self {
        let Some(items) = items.as_array() else {
            return Self::Usual;
        };
        let items: Vec<&str> = items
            .iter()
            .filter_map(Value::as_str)
            .filter(|item| !matches!(*item, "activity" | "spinner"))
            .collect();
        let names = |item: &&str| {
            matches!(
                *item,
                "thread-name" | "thread-title" | "thread" | "thread-id" | "session-id"
            )
        };
        match items[..] {
            ["thread-name", "project-name" | "project"] => Self::Usual,
            _ if items.iter().any(names) => Self::Named,
            _ => Self::Silent,
        }
    }
}

/// What is known of the conversation a terminal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shows {
    Certain(Shown),
    /// Its screen would settle it.
    Look,
    Unknown,
}

/// The one of `loaded` that terminal `viewer`, listening on `ports`, shows.
pub(crate) fn shown(
    viewer: &Viewer,
    ports: &HashSet<u16>,
    loaded: &[Loaded],
    setting: Setting,
) -> Shows {
    let title = viewer.title.as_deref();
    let Some(one) = titled(title, ports, loaded, setting) else {
        return Shows::Unknown;
    };
    if !one.port.is_some_and(|port| ports.contains(&port)) {
        let known = viewer.known.as_ref() == Some(&one.id);
        match viewer
            .screen
            .as_deref()
            .map(|screen| footer(screen, loaded))
        {
            None => return Shows::Look,
            Some(Footer::Names(id)) if id == one.id => {}
            // A menu covers it, or it is set to say no name.
            Some(Footer::Silent) if known => {}
            Some(_) => return Shows::Unknown,
        }
    }
    Shows::Certain(Shown {
        session_id: one.id.clone(),
        transcript: one.transcript.clone(),
    })
}

/// Which conversation the line under Codex's composer names.
#[derive(Debug, PartialEq, Eq)]
enum Footer<'a> {
    Names(&'a str),
    Silent,
    /// More than one of them, or more than one is shown.
    Several,
}

fn footer<'a>(screen: &str, loaded: &'a [Loaded]) -> Footer<'a> {
    let composers = composer::composers(screen);
    let rows = match &composers[..] {
        [] => return Footer::Silent,
        [one] => one.under.iter(),
        _ => return Footer::Several,
    };
    // The line itself is over the hints at its right.
    let rows: Vec<&str> = rows
        .map(|line| line.trim_start().split("  ").next().unwrap())
        .collect();
    // Codex wraps it over several, and puts its hints under it.
    let hintless = &rows[..rows.len().saturating_sub(1)];
    let said = [&rows[..], hintless].map(|rows| composer::solid(&rows.concat()));
    let between = composer::solid(FOOTER_PARTS);
    let named = |one: &&Loaded| {
        let name = one
            .name()
            .map(|name| composer::solid(&part(&name, usize::MAX)));
        name.filter(|name| !name.is_empty()).is_some_and(|name| {
            said.iter().any(|line| {
                let cut = line.strip_suffix(CUT).and_then(|line| {
                    let (_, last) = line.rsplit_once(&between)?;
                    Some(last).filter(|last| !last.is_empty())
                });
                has_part(line, &name, &between) || cut.is_some_and(|cut| name.starts_with(cut))
            })
        })
    };
    let mut named = loaded.iter().filter(named);
    match (named.next(), named.next()) {
        (Some(one), None) => Footer::Names(&one.id),
        (Some(_), Some(_)) => Footer::Several,
        (None, _) => Footer::Silent,
    }
}

/// The one of `loaded` that a terminal titled `title`, listening on `ports`,
/// says it shows; none when that is not certain.
fn titled<'a>(
    title: Option<&str>,
    ports: &HashSet<u16>,
    loaded: &'a [Loaded],
    setting: Setting,
) -> Option<&'a Loaded> {
    let opened = |one: &&Loaded| one.port.is_some_and(|port| ports.contains(&port));
    let terminals: Vec<&Loaded> = loaded
        .iter()
        .filter(|one| one.kind != Kind::Inner)
        .collect();
    let one = match title.filter(|_| setting != Setting::Silent) {
        // It says nothing: only the server's one conversation is certain.
        None => match terminals[..] {
            [one] if opened(&one) => one,
            _ => return None,
        },
        Some(title) => {
            let named: Vec<&Loaded> = loaded
                .iter()
                .filter(|one| names(title, one, setting))
                .collect();
            let nameless: Vec<&&Loaded> =
                terminals.iter().filter(|one| one.name.is_none()).collect();
            let beside = |one: &Loaded| matches!(one.kind, Kind::Side { .. }) && opened(&one);
            match named[..] {
                // Parts other than its name may read like one while it shows
                // a conversation with none.
                [_] if setting == Setting::Named && nameless.iter().any(|one| opened(one)) => {
                    return None;
                }
                [one] => one,
                [] if setting == Setting::Usual && !terminals.iter().any(|one| beside(one)) => {
                    // It shows one with no name: its own, unless it may have
                    // joined another terminal's that has begun.
                    let mut own = nameless.iter().filter(|one| opened(one));
                    let begun = |one: &&&&Loaded| !opened(one) && one.first_prompt.is_some();
                    match (
                        own.next(),
                        own.next(),
                        nameless.iter().find(|one| begun(one)),
                    ) {
                        (Some(one), None, None) if one.is_project(title) => one,
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
    };
    let certain = match &one.kind {
        Kind::Terminal => true,
        // Beside its conversation: two are shown.
        Kind::Side { of } => {
            !(opened(&one) && loaded.iter().any(|other| Some(&other.id) == of.as_ref()))
        }
        Kind::Inner => false,
    };
    certain.then_some(one)
}

/// Whether `title` names conversation `one`.
fn names(title: &str, one: &Loaded, setting: Setting) -> bool {
    let name = one.name().map(|name| part(&name, NAME));
    match setting {
        Setting::Silent => false,
        Setting::Usual => name.is_some_and(|name| {
            title
                .rsplit_once(PARTS)
                .is_some_and(|(said, _)| said == name)
        }),
        Setting::Named => {
            let ids = [one.id.clone(), part(&one.id, ID)];
            let mut parts = name.iter().chain(&ids);
            parts.any(|part| has_part(title, part, PARTS))
        }
    }
}

/// Whether `part` is one whole part of `title`, whose parts `between` stands
/// between, or several in a row.
fn has_part(title: &str, part: &str, between: &str) -> bool {
    title.match_indices(part).any(|(at, _)| {
        let (before, after) = (&title[..at], &title[at + part.len()..]);
        (before.is_empty() || before.ends_with(between) || before.trim_end().ends_with(spinner))
            && (after.is_empty()
                || after.starts_with(between)
                || after.trim_start().starts_with(spinner))
    })
}

fn spinner(c: char) -> bool {
    ('\u{2800}'..='\u{28ff}').contains(&c)
}

/// `text` as Codex puts it in a title: its first `max` characters, then
/// without what a title cannot hold.
fn part(text: &str, max: usize) -> String {
    let mut characters = text.grapheme_indices(true).skip(max);
    let cut = match characters.next() {
        Some(_) => {
            let end = text
                .grapheme_indices(true)
                .nth(max - 3)
                .map_or(text.len(), |(at, _)| at);
            format!("{}...", &text[..end])
        }
        None => text.to_owned(),
    };
    let shown: String = cut
        .chars()
        .filter(|c| c.is_whitespace() || !hidden(*c))
        .collect();
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A character Codex leaves out of titles.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{180E}' | '\u{FEFF}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{E0100}'..='\u{E01EF}'
        )
}

/// The name Codex gives a conversation from its first prompt until it has
/// written a better one: the prompt's text without its Markdown, shortened.
fn first_prompt_name(prompt: &str) -> Option<String> {
    let prompt: String = prompt.trim().chars().take(2_000).collect();
    let mut text = String::new();
    for event in Parser::new(&prompt) {
        match event {
            Event::Text(value) | Event::Code(value) => text.push_str(&value),
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock,
            ) => text.push(' '),
            _ => {}
        }
    }
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > NAMED_FROM_PROMPT {
        let kept: String = name.chars().take(NAMED_FROM_PROMPT - 1).collect();
        return Some(format!("{}…", kept.trim_end()));
    }
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests;
