//! Worker shared-layer configuration filtering and loading.

use toml::de::{DeTable, DeValue};
use vendetta_protocol::config::{ENFORCED, joined, merge, shared_path};

/// `shared`, a `shared.toml` as read, with only what the shared layer may
/// set ([`crate::shared_keys`]) and its enforced keys: a stale or edited
/// file never sets a host-only key.
pub fn shareable(mut shared: toml::Table) -> toml::Table {
    let enforced: Vec<(String, toml::Value)> = ENFORCED
        .iter()
        .filter_map(|key| Some((key.to_string(), shared.remove(*key)?)))
        .collect();
    let (mut kept, _ignored) = crate::shared_keys::keep_shareable(&shared);
    kept.extend(enforced);
    kept
}

/// The effective config of a worker whose own file is `own`: alone, or,
/// joined, over its shared layer (`shared`, none read yet counting as
/// empty), per key, the enforced keys the shared layer's alone.
pub fn layered(mut own: toml::Table, shared: Option<toml::Table>) -> toml::Table {
    if !joined(&own) {
        return own;
    }
    for key in ENFORCED {
        own.remove(*key);
    }
    let mut shared = shared.map(shareable).unwrap_or_default();
    off_unless_enabled(&mut shared, &own);
    merge(&mut shared, own);
    shared
}

/// A plugin's table only the shared layer gives, without its `enabled`, is
/// off: a shared preference never starts a plugin this worker does not run.
/// A shipped harness, on without a table, is left as it is.
fn off_unless_enabled(shared: &mut toml::Table, own: &toml::Table) {
    let Some(plugins) = shared
        .get_mut("plugins")
        .and_then(toml::Value::as_table_mut)
    else {
        return;
    };
    let own = own.get("plugins").and_then(toml::Value::as_table);
    for (name, table) in plugins.iter_mut() {
        if name.starts_with("harness-") || own.is_some_and(|own| own.contains_key(name)) {
            continue;
        }
        if let Some(table) = table.as_table_mut() {
            table
                .entry("enabled")
                .or_insert(toml::Value::Boolean(false));
        }
    }
}

/// `raw`, the config file at `path`, with the shared layer beside it, as
/// text; `raw` itself when nothing changes it, so its errors keep their lines.
pub fn layered_text(path: &std::path::Path, raw: &str) -> anyhow::Result<String> {
    use anyhow::Context;
    let Ok(own) = toml::from_str::<toml::Table>(raw) else {
        return Ok(raw.to_owned());
    };
    if !joined(&own) {
        return Ok(raw.to_owned());
    }
    let shared_path = shared_path(path);
    let shared = match std::fs::read_to_string(&shared_path) {
        Ok(text) => Some(table(&text).with_context(|| format!("Parse {}", shared_path.display()))?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(error).with_context(|| format!("Read {}", shared_path.display()));
        }
    };
    if shared.is_none() && !ENFORCED.iter().any(|key| own.contains_key(*key)) {
        return Ok(raw.to_owned());
    }
    Ok(toml::to_string(&layered(own, shared))?)
}

/// `text` as TOML, or [`unread`]'s reason why it is not.
pub fn table(text: &str) -> anyhow::Result<toml::Table> {
    toml::from_str(text).map_err(|error| unread(&error, text))
}

/// Why `text` was not read: the line, its key, and what is wrong there. TOML's own error
/// quotes the line, which may hold a password, to whoever reads the worker's log or a check.
pub fn unread(error: &toml::de::Error, text: &str) -> anyhow::Error {
    let why = without_strings(error.message());
    match error.span() {
        Some(span) => {
            let before = text.bytes().take(span.start);
            let line = before.filter(|byte| *byte == b'\n').count();
            let key = text.lines().nth(line).and_then(key_of);
            let key = key.map(|key| format!(", {key}")).unwrap_or_default();
            anyhow::anyhow!("line {}{key}: {why}", line + 1)
        }
        None => anyhow::anyhow!(why),
    }
}

/// Why the config file at `path` was not read as asked, in its table `within` (dotted; empty
/// for the whole file). `raw` is that file's text and `read` the one parsed: the same, or what
/// [`layered_text`] makes of it, then as a table, since its lines are in no file. It names the
/// file that sets the key, this one before the shared layer's, and the line there.
pub fn misread(
    error: &toml::de::Error,
    within: &str,
    path: &std::path::Path,
    raw: &str,
    read: &str,
) -> anyhow::Error {
    let parse = |path: &std::path::Path| format!("Parse {}", path.display());
    if raw == read && within.is_empty() && error.span().is_some() {
        return unread(error, raw).context(parse(path));
    }
    let key = key_in(error, within);
    let why = without_strings(error.message());
    let shared_path = shared_path(path);
    let shared = (raw != read)
        .then(|| std::fs::read_to_string(&shared_path).ok())
        .flatten();
    let own = line_of(raw, &key).map(|found| (found, path));
    let shared = shared
        .and_then(|text| line_of(&text, &key))
        .map(|found| (found, shared_path.as_path()));
    // The one that has more of the key.
    let set = match (own, shared) {
        (Some(own), Some(shared)) if shared.0.0 > own.0.0 => Some(shared),
        (own, shared) => own.or(shared),
    };
    let key = if key.is_empty() { key } else { key + ": " };
    match set {
        Some(((_, line), path)) => anyhow::anyhow!("line {line}, {key}{why}").context(parse(path)),
        None => anyhow::anyhow!("{key}{why}").context(parse(path)),
    }
}

/// The dotted key a value's `error` names below `within`: a parsed table has no lines.
fn key_in(error: &toml::de::Error, within: &str) -> String {
    let said = error.to_string();
    let below = said
        .rsplit_once("\nin `")
        .and_then(|(_, key)| key.trim_end().strip_suffix('`'));
    // The table is named, not its key that is not known.
    let unknown = error
        .message()
        .strip_prefix("unknown field `")
        .and_then(|rest| rest.split('`').next());
    [Some(within).filter(|key| !key.is_empty()), below, unknown]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(".")
}

/// How much of the dotted `key` `text` sets, and the line that does. A value that is no table
/// counts as all of it, as it replaces the other file's whole. An error names no item of a list:
/// where several set the key, the line is the list's own.
fn line_of(text: &str, key: &str) -> Option<(usize, usize)> {
    fn find(table: &DeTable<'_>, key: &str) -> Option<(usize, usize)> {
        let set = table.iter().filter_map(|(name, value)| {
            let here = name.get_ref().len();
            let at = name.span().start;
            let rest = key.strip_prefix(name.get_ref().as_ref())?;
            if rest.is_empty() {
                return Some((here, at));
            }
            let rest = rest.strip_prefix('.')?;
            Some(match value.get_ref().as_table() {
                Some(table) => {
                    find(table, rest).map_or((here, at), |(set, at)| (here + 1 + set, at))
                }
                None => (key.len(), only_item(value.get_ref(), rest).unwrap_or(at)),
            })
        });
        set.max_by_key(|(set, _)| *set)
    }
    fn only_item(list: &DeValue<'_>, key: &str) -> Option<usize> {
        let items = list.as_array()?.iter().map(|item| item.get_ref());
        let set = items.filter_map(|item| match item.as_table() {
            Some(table) => find(table, key),
            None => only_item(item, key).map(|at| (key.len(), at)),
        });
        let set: Vec<_> = set.collect();
        let most = set.iter().map(|(set, _)| *set).max()?;
        let mut most = set.into_iter().filter(|(set, _)| *set == most);
        let (_, at) = most.next()?;
        most.next().is_none().then_some(at)
    }
    let (set, at) = find(DeTable::parse(text).ok()?.get_ref(), key)?;
    let before = text.bytes().take(at);
    Some((set, before.filter(|byte| *byte == b'\n').count() + 1))
}

/// The key `line` sets, when it is sure to be one: bare, with a value after it. A token
/// may stand on a line of its own, or end in `=`, before a quote that was opened above.
fn key_of(line: &str) -> Option<&str> {
    let (key, value) = line.split_once('=')?;
    let key = key.trim();
    let bare = |letter: char| letter.is_ascii_alphanumeric() || "_-.".contains(letter);
    let value = value.trim().trim_start_matches(['"', '\'']).trim_start();
    let sure = !key.is_empty() && key.chars().all(bare) && !value.is_empty();
    (sure && !value.starts_with(['=', ',', ']', '#'])).then_some(key)
}

/// `message` with each string value it quotes, as in `invalid type: string "x"`, left out.
fn without_strings(message: &str) -> String {
    let mut said = String::new();
    let mut rest = message;
    while let Some((before, quoted)) = rest.split_once("string \"") {
        said.push_str(before);
        said.push_str("a string");
        let mut escaped = false;
        let end = quoted.find(|letter| {
            let ends = letter == '"' && !escaped;
            escaped = letter == '\\' && !escaped;
            ends
        });
        rest = end.map_or("", |end| &quoted[end + 1..]);
    }
    said + rest
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    fn table(text: &str) -> toml::Table {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn an_error_names_the_line_and_never_what_it_holds() {
        for (text, line) in [
            ("[env]\nA = 1\nAPI_KEY = sk-hunter2\n", "line 3, API_KEY: "),
            ("[plugins.telegram]\ntoken = \"hunter2\n", "line 2, token: "),
            // The `=` left out, or a token on a line of its own: no key is named.
            ("[env]\nAPI_KEY \"hunter2=\"\n", "line 2: "),
            ("[worker]\ntags = [\nhunter2==\n]\n", "line 3: "),
            ("[worker]\ntags = [\nhunter2=,\n]\n", "line 3: "),
            ("[worker]\ntags = [\nhunter2= ,\n]\n", "line 3: "),
            ("hunter2= # bot\n", "line 1: "),
            ("[worker]\ntags = [\nhunter2=\",\n]\n", "line 3: "),
            ("[worker]\ntags = [\nhunter2=\" ,\n]\n", "line 3: "),
            ("[env]\n[\"hunter2\"\n", "line 2: "),
        ] {
            let error = format!("{:?}", super::table(text).unwrap_err());
            assert!(error.contains(line), "{error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            on: bool,
        }
        let text = "on = \"hunter2\\\" more\"\n";
        let error = unread(&toml::from_str::<Typed>(text).unwrap_err(), text).to_string();
        assert!(error.starts_with("line 1, on: ") && error.contains("a string"));
        assert!(
            !error.contains("hunter2") && !error.contains("more"),
            "{error}"
        );
    }

    #[test]
    fn the_own_config_wins_per_key_and_the_shared_layer_alone_sets_enforced_keys() {
        let shared = table(
            "icons = 'nerd'\n[auto_delete]\nenabled = true\nafter = '3d'\n\
             [launch]\nwindow = ['a', 'b']\n[[placement]]\ndeny = 'claude'\n",
        );
        let own = table(
            "[coordinator]\nurl = 'https://c'\n[auto_delete]\nafter = '1d'\n\
             [launch]\nwindow = ['c']\n[[placement]]\ndeny = 'omp'\n",
        );
        let merged = layered(own.clone(), Some(shared.clone()));
        assert_eq!(
            merged,
            table(
                "icons = 'nerd'\n[coordinator]\nurl = 'https://c'\n\
                 [auto_delete]\nenabled = true\nafter = '1d'\n[launch]\nwindow = ['c']\n\
                 [[placement]]\ndeny = 'claude'\n"
            )
        );
        // Not joined: its own alone, its own rules.
        let alone = table("[[placement]]\ndeny = 'omp'\n");
        assert_eq!(layered(alone.clone(), Some(shared)), alone);
        // Joined with no shared layer read yet: still never its own rules.
        let mut without_rules = own.clone();
        without_rules.remove("placement");
        assert_eq!(layered(own.clone(), None), without_rules);
    }

    #[test]
    fn a_shared_plugin_preference_never_starts_a_plugin() {
        let own = table("[coordinator]\nurl = 'https://c'\n[plugins.hud]\nmonitor = 'DP-1'\n");
        let shared = table(
            "[plugins.hud]\nfont_size = 12.0\n[plugins.terminal-tmux]\ntab_labels = true\n\
             [plugins.ntfy]\nenabled = true\napp_links = false\n",
        );
        let merged = layered(own, Some(shared));
        // Its own table: the plugin runs as its own says.
        assert_eq!(
            merged["plugins"]["hud"],
            toml::Value::Table(table("monitor = 'DP-1'\nfont_size = 12.0\n"))
        );
        // The shared layer's alone: off, unless it turns the plugin on.
        assert_eq!(
            merged["plugins"]["terminal-tmux"],
            toml::Value::Table(table("tab_labels = true\nenabled = false\n"))
        );
        assert_eq!(merged["plugins"]["ntfy"]["enabled"].as_bool(), Some(true));
    }

    #[test]
    fn a_shared_file_never_sets_a_host_only_key() {
        let own = table("[coordinator]\nurl = 'https://c'\n");
        let shared = table(
            "icons = 'nerd'\n[launch]\nwindow = ['x']\n\
             [plugins.personal-hub]\nenabled = true\nexecutable = '/tmp/x'\nvault = '/v'\n\
             [[placement]]\ndeny = 'claude'\n",
        );
        assert_eq!(
            layered(own, Some(shared)),
            table(
                "icons = 'nerd'\n[coordinator]\nurl = 'https://c'\n\
                 [plugins.personal-hub]\nenabled = true\n[[placement]]\ndeny = 'claude'\n"
            )
        );
    }

    #[test]
    fn the_shared_file_applies_beside_the_config_while_joined() {
        let dir = std::env::temp_dir().join(format!("vendetta-layers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let raw = "[coordinator]\nurl = 'https://c'\n";
        assert_eq!(layered_text(&path, raw).unwrap(), raw);
        // Joined, no shared.toml yet: its own rules are dropped all the same.
        let with_rules = "[coordinator]\nurl = 'https://c'\n[[placement]]\ndeny = 'omp'\n";
        assert!(!table(&layered_text(&path, with_rules).unwrap()).contains_key("placement"));
        assert_eq!(
            layered_text(&path, "[[placement]]\ndeny = 'omp'\n").unwrap(),
            "[[placement]]\ndeny = 'omp'\n"
        );
        std::fs::write(shared_path(&path), "icons = 'text'\n").unwrap();
        let text = layered_text(&path, raw).unwrap();
        assert_eq!(table(&text)["icons"].as_str(), Some("text"));
        assert_eq!(
            layered_text(&path, "icons = 'auto'\n").unwrap(),
            "icons = 'auto'\n"
        );
        // What is wrong in the merged text is named where it is set.
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Item {
            id: i64,
        }
        #[derive(Debug, serde::Deserialize)]
        #[allow(dead_code)]
        struct Typed {
            #[serde(default)]
            icons: bool,
            #[serde(default)]
            teams: Vec<Item>,
        }
        let icons = "icons = 'text'\n";
        // One item that sets the key is no match for a list of its own, which replaces it.
        let item = "[[teams]]\nid = 7\nx = 8\n";
        let two = "icons = true\n[[teams]]\nid = 1\n[[teams]]\nid = ";
        for (own, shared, place) in [
            ("icons = 'hunter2'\n", icons, "config.toml: line 4, icons: "),
            (
                "[launch]\nicons = 'x'\n",
                icons,
                "shared.toml: line 1, icons: ",
            ),
            // In a list: the item that alone sets it, else the list.
            (
                &format!("{two}2\nx = 'hunter2'\n"),
                item,
                "config.toml: line 9, teams.x: ",
            ),
            (
                &format!("{two}'hunter2'\n"),
                item,
                "config.toml: line 5, teams.id: ",
            ),
            (
                "icons = true\n[[teams]]\n",
                item,
                "config.toml: line 5, teams: missing",
            ),
            ("icons = true\n", item, "shared.toml: line 3, teams.x: "),
        ] {
            std::fs::write(shared_path(&path), shared).unwrap();
            let own = format!("coordinator.url = 'https://c'\n\n\n{own}");
            let text = layered_text(&path, &own).unwrap();
            assert_ne!(text, own);
            let error = toml::Value::Table(table(&text)).try_into::<Typed>();
            let error = misread(&error.unwrap_err(), "", &path, &own, &text);
            let said = format!("{error:#}");
            assert!(said.contains(place), "{said}");
            assert!(!said.contains("hunter2"), "{said}");
        }
        std::fs::write(shared_path(&path), "icons = [").unwrap();
        assert!(layered_text(&path, raw).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
