//! Slash commands in the composer: what is being typed, and which of a
//! chat's commands match it, best first.
use std::ops::Range;

/// The command name being typed: the text is `/` and a name with nothing after it yet.
pub fn typing(text: &str) -> Option<&str> {
    let name = text.strip_prefix('/')?;
    (name.chars().count() <= 80 && !name.contains(char::is_whitespace)).then_some(name)
}

/// A short label for where a command comes from; built-ins have none.
pub fn source_label(source: &str) -> Option<&str> {
    match source {
        "builtin" | "" => None,
        "vendetta" => Some("Vendetta"),
        "mcp" => Some("MCP"),
        other => Some(other),
    }
}

const SEPARATORS: [char; 3] = [':', '-', '_'];

/// How well the name or description matches the lowercased query, best
/// first: 0 the name starts with it, 1 a part after `:`, `-`, or `_` does,
/// 2 the name has it, 3 the description does.
pub fn rank(name: &str, description: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    if name.starts_with(query) {
        return Some(0);
    }
    if name
        .split(SEPARATORS)
        .filter(|part| !part.is_empty())
        .skip(1)
        .any(|part| part.starts_with(query))
    {
        return Some(1);
    }
    if name.contains(query) {
        return Some(2);
    }
    description.to_lowercase().contains(query).then_some(3)
}

/// Where the query shows in the name, ignoring case, as byte offsets: at
/// its start or a part's start first, as the ranking reads it, else anywhere.
pub fn matched(name: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let starts = std::iter::once(0).chain(
        name.char_indices()
            .filter(|(_, c)| SEPARATORS.contains(c))
            .map(|(at, c)| at + c.len_utf8()),
    );
    let at = |start: usize| prefix(&name[start..], query).map(|length| start..start + length);
    starts
        .clone()
        .find_map(at)
        .or_else(|| name.char_indices().map(|(at, _)| at).find_map(at))
}

/// The length in bytes of the start of `text` that equals `query`, ignoring case.
fn prefix(text: &str, query: &str) -> Option<usize> {
    let mut rest = text.char_indices();
    for wanted in query.chars().flat_map(char::to_lowercase) {
        let (_, c) = rest.next()?;
        let mut lower = c.to_lowercase();
        if lower.next() != Some(wanted) || lower.next().is_some() {
            return None;
        }
    }
    Some(rest.next().map_or(text.len(), |(at, _)| at))
}

/// The commands matching what is typed after the `/` (name, description),
/// as indexes with their rank: names starting with it, then a part of a
/// name, then any part, then descriptions, each by name.
pub fn matching(query: &str, commands: &[(&str, &str)]) -> Vec<(usize, u32)> {
    let query = query.to_lowercase();
    let mut found: Vec<(usize, u32)> = commands
        .iter()
        .enumerate()
        .filter_map(|(index, (name, description))| {
            rank(name, description, &query).map(|rank| (index, rank))
        })
        .collect();
    found.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| commands[a.0].0.cmp(commands[b.0].0))
    });
    found
}

/// A slash command a chat's agent takes, as Vendetta lists it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SlashCommand {
    /// Exactly what follows the `/` when typed: `compact`, `marketing-skills:copywriting`.
    pub name: String,
    /// May be empty.
    pub description: String,
    /// The arguments it takes, as the provider writes them: `<optional instructions>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// `builtin`, `user`, `project`, `plugin`, `skill`, `mcp`, `extension`, `prompt`, or `vendetta`.
    pub source: String,
}

/// A chat's slash commands, as `agents commands` answers.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SlashCommandList {
    /// The running agent listed them itself, rather than Vendetta's table and files.
    pub live: bool,
    pub commands: Vec<SlashCommand>,
}

fn trimmed(value: Option<&serde_json::Value>) -> Option<&str> {
    value.and_then(|v| v.as_str()).map(str::trim)
}

/// One listed command; none when its name could never be typed as one.
fn read_command(value: &serde_json::Value) -> Option<SlashCommand> {
    let name = trimmed(value.get("name"))?;
    let name = name.strip_prefix('/').unwrap_or(name);
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some(SlashCommand {
        name: name.to_owned(),
        description: trimmed(value.get("description")).unwrap_or("").to_owned(),
        hint: trimmed(value.get("hint"))
            .filter(|hint| !hint.is_empty())
            .map(str::to_owned),
        source: trimmed(value.get("source"))
            .filter(|source| !source.is_empty())
            .map_or_else(|| "builtin".to_owned(), str::to_lowercase),
    })
}

/// The `commands` reply; anything that is not an object, or whose
/// `commands` is not a list, is not one. An unreadable entry leaves out only
/// itself; each name once, the first kept.
pub fn read_list(value: &serde_json::Value) -> Option<SlashCommandList> {
    let object = value.as_object()?;
    let listed = match object.get("commands") {
        None => &[][..],
        Some(listed) => listed.as_array()?.as_slice(),
    };
    let mut commands: Vec<SlashCommand> = Vec::new();
    for command in listed.iter().filter_map(read_command) {
        if !commands.iter().any(|known| known.name == command.name) {
            commands.push(command);
        }
    }
    Some(SlashCommandList {
        live: object.get("live").and_then(|v| v.as_bool()) == Some(true),
        commands,
    })
}
