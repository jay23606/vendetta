//! Worker shared-layer configuration filtering and loading.

use std::sync::Mutex;
use vendetta_protocol::config::{ENFORCED, joined, merge, shared_path};
use vendetta_protocol::shared_keys::{PLUGIN_CORE_KEYS, leaves};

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
    Ok(match layers(path, raw)? {
        Some((own, shared)) => toml::to_string(&layered(own, shared))?,
        None => raw.to_owned(),
    })
}

/// A config file's own table, and the shared layer beside it once one was read.
type Layers = (toml::Table, Option<toml::Table>);

/// `raw`, the config file at `path`, and the shared layer beside it; none
/// when no layer changes it.
fn layers(path: &std::path::Path, raw: &str) -> anyhow::Result<Option<Layers>> {
    use anyhow::Context;
    let Ok(own) = toml::from_str::<toml::Table>(raw) else {
        return Ok(None);
    };
    if !joined(&own) {
        return Ok(None);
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
        return Ok(None);
    }
    Ok(Some((own, shared)))
}

/// The config file `raw` at `path` as plugin `plugin` takes it: `read`, the
/// plugin's own parse and checks, over the file with the shared layer beside
/// it. When that is refused, the plugin's shared keys `read` takes under this
/// worker's own config stay, and each other is left out and logged, so a
/// shared value never stops the plugin. A file refused with and without them
/// gives its own error, as it reads alone.
pub fn read_plugin<T>(
    path: &std::path::Path,
    raw: &str,
    plugin: &str,
    read: impl Fn(&str) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let Some((own, shared)) = layers(path, raw)? else {
        return read(raw);
    };
    let mut shared = shareable(shared.unwrap_or_default());
    let load = |shared: &toml::Table| {
        read(&toml::to_string(&layered(
            own.clone(),
            Some(shared.clone()),
        ))?)
    };
    let shared_path = shared_path(path);
    let error = match load(&shared) {
        Ok(read) => {
            report(&shared_path, Vec::new());
            return Ok(read);
        }
        Err(error) => error,
    };
    let mut its_own = toml::Table::new();
    if let Some(table) = shared
        .get_mut("plugins")
        .and_then(|plugins| plugins.get_mut(plugin))
        .and_then(toml::Value::as_table_mut)
    {
        for (key, value) in std::mem::take(table) {
            if PLUGIN_CORE_KEYS.contains(&key.as_str()) {
                table.insert(key, value);
            } else {
                its_own.insert(key, value);
            }
        }
    }
    let mut found = Vec::new();
    let mut at = vec!["plugins".to_owned(), plugin.to_owned()];
    leaves(&its_own, &mut at, &mut found);
    let found = found
        .into_iter()
        .map(|(path, value)| (path, value.clone()))
        .collect();
    let (kept, ignored) = fitting(shared, found, |shared| load(shared).map(drop));
    match load(&kept) {
        Ok(read) => {
            report(&shared_path, ignored);
            Ok(read)
        }
        Err(_) => {
            report(
                &shared_path,
                vec![format!("[plugins.{plugin}] with it: {error:#}")],
            );
            Err(read(raw).err().unwrap_or(error))
        }
    }
}

/// Logs why each shared setting was `ignored`, once while the reasons stay the
/// same: a plugin may read its config every second.
fn report(shared: &std::path::Path, ignored: Vec<String>) {
    static LAST: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *last != ignored {
        for reason in &ignored {
            eprintln!("{}: a shared setting ignored: {reason}", shared.display());
        }
        *last = ignored;
    }
}

/// A setting's dotted path and its value.
pub type Leaf = (Vec<String>, toml::Value);

/// `base` with as many of `settings` as `loads` takes, and why each other was
/// left out. Each is tried on top of those taken before it, then those left in
/// pairs, for two only right together, until none more fits.
pub fn fitting(
    base: toml::Table,
    settings: Vec<Leaf>,
    loads: impl Fn(&toml::Table) -> anyhow::Result<()>,
) -> (toml::Table, Vec<String>) {
    let with = |taken: &toml::Table, more: &[&Leaf]| {
        let mut with = taken.clone();
        for (path, value) in more {
            insert(&mut with, path, value.clone());
        }
        with
    };
    let mut taken = base;
    let mut left = settings;
    loop {
        let before = left.len();
        left.retain(|leaf| {
            let with = with(&taken, &[leaf]);
            let fits = loads(&with).is_ok();
            if fits {
                taken = with;
            }
            !fits
        });
        if left.len() < before {
            continue;
        }
        let pair = (0..left.len())
            .flat_map(|second| (0..second).map(move |first| (first, second)))
            .find_map(|(first, second)| {
                let with = with(&taken, &[&left[first], &left[second]]);
                loads(&with).is_ok().then_some((first, second, with))
            });
        let Some((first, second, with)) = pair else {
            break;
        };
        taken = with;
        left.remove(second);
        left.remove(first);
    }
    let ignored = left
        .iter()
        .filter_map(|leaf| {
            let error = loads(&with(&taken, &[leaf])).err()?;
            Some(format!(
                "{} does not apply here: {error:#}",
                leaf.0.join(".")
            ))
        })
        .collect();
    (taken, ignored)
}

/// `value` at `path` in `table`, tables made on the way.
fn insert(table: &mut toml::Table, path: &[String], value: toml::Value) {
    let (last, parents) = path.split_last().expect("a key has a name");
    let mut at = table;
    for part in parents {
        at = at
            .entry(part.clone())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .expect("leaves never sit under a value");
    }
    at.insert(last.clone(), value);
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

    /// A plugin's own rules decide which of its shared keys stay: one bad
    /// value goes alone, two only right together stay together, a value that
    /// fails only beside this worker's own goes, and the own one never does.
    #[test]
    fn a_plugin_keeps_every_shared_key_its_own_rules_take() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        // The app's rule for its voice services, and a name's shape.
        let read = |text: &str| -> anyhow::Result<toml::Table> {
            let file = table(text);
            let Some(app) = file.get("plugins").and_then(|plugins| plugins.get("app")) else {
                return Ok(toml::Table::new());
            };
            let voice = app.get("voice").and_then(toml::Value::as_table);
            let voice = voice.cloned().unwrap_or_default();
            for service in ["provider", "brain"] {
                let name = voice.get(service).and_then(toml::Value::as_str);
                anyhow::ensure!(name != Some("Bad Name"), "{service} is no service name");
            }
            anyhow::ensure!(
                voice.contains_key("provider") == voice.contains_key("brain"),
                "both or neither"
            );
            Ok(voice)
        };
        let voice = |own: &str, shared: &str| {
            let raw = format!("[coordinator]\nurl = 'https://c'\n[plugins.app]\n{own}\n");
            std::fs::write(
                shared_path(&path),
                format!("[plugins.app.voice]\n{shared}\n"),
            )
            .unwrap();
            read_plugin(&path, &raw, "app", read)
        };
        let good = "max_minutes = 5\n";
        let pair = "provider = 'p'\nbrain = 'b'\n";
        assert_eq!(
            voice("", &format!("{good}{pair}")).unwrap(),
            table(&format!("{good}{pair}"))
        );
        // One bad name takes the other with it, and nothing else.
        assert_eq!(
            voice("", &format!("{good}provider = 'Bad Name'\nbrain = 'b'\n")).unwrap(),
            table(good)
        );
        // Fine alone; beside this worker's own, one too many.
        assert_eq!(
            voice("", &format!("{good}brain = 'b'\n")).unwrap(),
            table(good)
        );
        assert_eq!(
            voice("voice.provider = 'mine'", "provider = 'p'\nbrain = 'b'\n").unwrap(),
            table("provider = 'mine'\nbrain = 'b'\n")
        );
        // Its own broken alone: its own error.
        let error = voice("voice.provider = 'Bad Name'", pair).unwrap_err();
        assert_eq!(error.to_string(), "provider is no service name");
    }

    /// Two settings only right together stay when a third is bad.
    #[test]
    fn a_pair_only_right_together_survives_a_bad_setting() {
        let loads = |table: &toml::Table| {
            anyhow::ensure!(table.contains_key("a") == table.contains_key("b"), "a pair");
            anyhow::ensure!(!table.contains_key("bad"), "bad");
            Ok(())
        };
        let settings = ["a", "b", "bad", "c"]
            .map(|key| (vec![key.to_owned()], toml::Value::Integer(1)))
            .to_vec();
        let (kept, ignored) = fitting(toml::Table::new(), settings, loads);
        assert_eq!(kept, table("a = 1\nb = 1\nc = 1\n"));
        assert_eq!(ignored, ["bad does not apply here: bad"]);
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
        std::fs::write(shared_path(&path), "icons = [").unwrap();
        assert!(layered_text(&path, raw).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
