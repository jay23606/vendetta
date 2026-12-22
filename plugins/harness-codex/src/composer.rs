//! What Codex's composer holds, read off its screen as 0.179 draws it: a `›`
//! line and what follows it, between two rules. No menu, question or approval
//! draws one, and one that has no keys says nothing, so the text shown there
//! is what Enter takes.

use unicode_width::UnicodeWidthChar;
use vendetta_harness::native::Typed;

/// What stands between a conversation and what is open beside it: the agents
/// overview, a diff, a side chat.
const DIVIDER: char = '\u{2502}';
const RULE: char = '\u{2500}';
/// What an empty composer says while it has the keys.
const EMPTY: &[&str] = &["Ask Codex to do anything", "Ask a follow-up question"];
/// What stands for a paste too long to show.
const LONG_PASTE: &str = "[Pasted Content ";
/// The rows the composer shows at least before it scrolls.
const SCROLLS: usize = 3;

/// A composer, and what is under it.
pub(crate) struct Composer<'a> {
    /// Its rows, the first without its `›`.
    rows: Vec<&'a str>,
    pub(crate) under: Vec<&'a str>,
}

impl<'a> Composer<'a> {
    /// The one on the lines of `pane`.
    fn of(pane: &[&'a str]) -> Option<Self> {
        let bottom = pane.iter().rposition(|line| ruled(line))?;
        let top = pane[..bottom].iter().rposition(|line| ruled(line))?;
        let mut rows = pane[top + 1..bottom].to_vec();
        let first = rows.first_mut()?;
        *first = first.trim_start().strip_prefix('\u{203a}')?;
        let under = pane[bottom + 1..].to_vec();
        Some(Self { rows, under })
    }
}

/// The composers `screen` shows, one for each conversation side by side.
pub(crate) fn composers(screen: &str) -> Vec<Composer<'_>> {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    let panes = panes(&lines);
    panes.iter().filter_map(|pane| Composer::of(pane)).collect()
}

/// `lines` cut where a divider goes down all of them, without those that are
/// empty then.
fn panes<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let dividers = |line: &'a str| {
        let mut cell = 0;
        line.char_indices().filter_map(move |(at, c)| {
            let here = cell;
            cell += c.width().unwrap_or(0);
            (c == DIVIDER).then_some((here, at))
        })
    };
    let Some((first, rest)) = lines.split_first() else {
        return Vec::new();
    };
    let whole: Vec<usize> = dividers(first)
        .map(|(cell, _)| cell)
        .filter(|cell| {
            let mut rest = rest.iter();
            rest.all(|line| dividers(line).any(|(at, _)| at == *cell))
        })
        .collect();
    let mut panes = vec![Vec::new(); whole.len() + 1];
    for line in lines {
        let mut from = 0;
        let cuts = dividers(line).filter(|(cell, _)| whole.contains(cell));
        let ends = cuts.map(|(_, at)| at).chain([line.len()]);
        for (pane, end) in panes.iter_mut().zip(ends) {
            let its = line[from..end].trim_end();
            if !its.is_empty() {
                pane.push(its);
            }
            from = (end + DIVIDER.len_utf8()).min(line.len());
        }
    }
    panes
}

/// Whether `text` is all that the composer with the keys on `screen` holds,
/// unsent, or it holds nothing; none when it holds something else, or none
/// has the keys for certain.
pub(crate) fn typed(screen: &str, text: &str) -> Option<Typed> {
    // Its arrows say it is scrolled.
    let row = |row: &&str| solid(row.trim_end().trim_end_matches(['\u{2191}', '\u{2193}']));
    let holds = |one: &Composer| one.rows.iter().map(row).collect::<String>();
    let composers = composers(screen);
    let mut keyed = composers.iter().filter(|one| !holds(one).is_empty());
    let (Some(one), None) = (keyed.next(), keyed.next()) else {
        return None;
    };
    let (holds, rows) = (holds(one), one.rows.len());
    let (text, length) = (solid(text), text.chars().count());
    if rows == 1 && EMPTY.iter().any(|empty| solid(empty) == holds) {
        return Some(Typed::Absent);
    }
    let long = holds
        .strip_prefix(&solid(LONG_PASTE))
        .and_then(|rest| rest.strip_suffix("chars]")?.parse().ok());
    let whole =
        holds == text || (rows >= SCROLLS && text.ends_with(&holds)) || long == Some(length);
    whole.then_some(Typed::InPrompt)
}

/// Whether `line` is one of the rules around the composer.
fn ruled(line: &str) -> bool {
    let line = line.trim();
    line.chars().count() > 1 && line.chars().all(|c| c == RULE)
}

/// `text` without its spaces, which wrapping changes.
pub(crate) fn solid(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.179's screen with `rows` between its composer's rules, `width` wide.
    fn screen(width: usize, rows: &str) -> String {
        let rule = "─".repeat(width);
        format!(
            "  >_ OpenAI Codex (v0.179.0)\n     ~/app\n\n› hello\n\n• reply to hello\n\n{rule}\n{rows}\n{rule}\n  gpt-6 default · ~/app · hello\n  ← for agents · ? for shortcuts      ⚠ 1 warning · f2 to view\n"
        )
    }

    /// The same beside the agents overview, which has the keys or not.
    fn beside(rows: &str, last: &str) -> String {
        let own = ["  Command Center  by Project  ^g", "   All 1   Needs you 0"];
        let conversation = screen(60, rows);
        let lines = conversation.lines().enumerate().map(|(at, line)| {
            let its = match conversation.lines().count() - 1 == at {
                true => last,
                false => own.get(at).copied().unwrap_or_default(),
            };
            format!("{its:<36}│ {line}\n")
        });
        lines.collect()
    }

    #[test]
    fn an_empty_composer_takes_text_and_one_in_use_does_not() {
        for empty in ["› Ask Codex to do anything", "› Ask a follow-up question"] {
            for screen in [
                screen(60, empty),
                beside(empty, "  ^x a focus Command Center"),
            ] {
                assert_eq!(typed(&screen, "/status"), Some(Typed::Absent), "{screen}");
            }
        }
        for used in ["› half a message", "› Add notes", "› half a message/status"] {
            assert_eq!(typed(&screen(60, used), "/status"), None, "{used}");
        }
    }

    #[test]
    fn text_is_in_the_composer_when_it_is_all_that_stands_there() {
        let lines: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let large = "x".repeat(1500);
        for (rows, text) in [
            ("› /status", "/status"),
            ("› /review the parser", "/review the parser "),
            (
                "› first line\n  second line\n\n  fourth",
                "first line\nsecond line\n\nfourth",
            ),
            ("› 1. one", "1. one"),
            ("› 👍 тест ẞ漢字", "👍 тест ẞ漢字"),
            ("› a long mes\n  sage", "a long message"),
            // It shows its last rows, and an arrow for those above.
            (
                "› line 36                ↑\n  line 37\n  line 38\n  line 39",
                &lines,
            ),
            ("› [Pasted Content 1500\n  chars]", &large),
        ] {
            for screen in [screen(60, rows), beside(rows, "")] {
                assert_eq!(typed(&screen, text), Some(Typed::InPrompt), "{screen}");
            }
        }
        for (rows, text) in [
            ("› /status", "/statusline"),
            ("› /status/status", "/status"),
            ("› status", "/status"),
            ("› [Pasted Content 1499 chars]", large.as_str()),
        ] {
            assert_eq!(typed(&screen(60, rows), text), None, "{rows}");
        }
    }

    /// What Enter would pick from shows no composer, though the conversation
    /// above has the same words.
    #[test]
    fn a_question_or_a_menu_shows_no_composer() {
        let approval = "› /status\n\n  Would you like to run the following command?\n\n  $ touch x\n\n› 1. Yes, proceed (y)\n  2. No, and tell Codex what to do differently (esc)\n\n  Press enter to confirm or esc to cancel\n";
        let menu = "────────\n› hello\n────────\n\n  Select Model\n\n› 1. gpt-6 (default)\n  2. gpt-6-mini\n\n  enter select · esc back\n";
        for screen in [approval, "", "$ \n"] {
            assert_eq!(typed(screen, "/status"), None, "{screen}");
        }
        assert_eq!(typed(menu, "/status"), None);
        // The overview has the keys, or what `/diff` opens does: the composer
        // beside it says nothing, and takes nothing.
        assert_eq!(typed(&beside("›", "  ? help · esc back"), "/status"), None);
        for (rows, its) in [
            ("›", None),
            ("› Ask Codex to do anything", Some(Typed::Absent)),
        ] {
            let diff: String = screen(60, rows)
                .lines()
                .map(|line| format!("{line:<64}│ Diff   ×\n"))
                .collect();
            assert_eq!(typed(&diff, "/status"), its, "{diff}");
        }
        // Two may have them.
        let both: String = screen(60, "› /status")
            .lines()
            .map(|line| format!("{line:<64}│ {line}\n"))
            .collect();
        assert_eq!(typed(&both, "/status"), None, "{both}");
    }
}
