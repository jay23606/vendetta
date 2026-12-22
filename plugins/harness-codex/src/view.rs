//! What has Codex's terminal while its composer does not: a menu, a question,
//! an approval, a list. Read off its cells for the owner to answer, never to
//! tell whether something is open: the composer alone says that
//! (`composer.rs`), as Codex rewords its views from version to version.

use crate::composer::Screen;
use vendetta_harness::native::{Blocker, DialogOption, Drawn, Holds};

/// The lines a view spans at most.
const VIEW_LINES: usize = 30;
/// The most a screen's text says in a chat, in characters.
const MAX_TEXT: usize = 1800;
/// The most options a chat offers of one.
const MAX_OPTIONS: usize = 6;
/// The most lines above its options that are its question.
const QUESTION_LINES: usize = 8;
/// The fewest rows a rule between two panes is drawn down.
const PANE_ROWS: usize = 5;
/// The last lines of a view, where it lists its keys.
const KEYS_LINES: usize = 2;
/// What marks the row its keys act on.
const CURSOR: &str = "\u{203a}";
const DIVIDER: &str = "\u{2502}";
const RULE: &str = "\u{2500}";
/// How the first choice of every approval ends: its key.
const APPROVES: &str = "(y)";
/// A choice its digit only points at.
const POINTED: &str = "Trust all";

type Row<'a> = Vec<&'a str>;

/// The view on `drawn`; none for a screen that shows none it knows.
pub(crate) fn view(drawn: &Drawn) -> Option<Holds> {
    let rows = Screen::of(drawn).texts();
    if let Some(floating) = floating(&rows) {
        return Some(read(&floating));
    }
    // Beside another pane, the one whose keys are listed has them.
    let panes = panes(&rows);
    let listed = panes.iter().find(|pane| lists_keys(pane));
    let whole = listed.or(panes.first().filter(|_| panes.len() == 1))?;
    (listed.is_some() || choice(whole).is_some()).then(|| read(whole))
}

fn line(row: &Row) -> String {
    row.concat().trim_end().to_owned()
}

fn cut<'a>(rows: &[Row<'a>], from: usize, to: usize) -> Vec<Row<'a>> {
    let cut = |row: &Row<'a>| row[from.min(row.len())..to.min(row.len())].to_vec();
    rows.iter().map(cut).collect()
}

/// The panes from left to right, between the rules drawn down all of them.
fn panes<'a>(rows: &[Row<'a>]) -> Vec<Vec<Row<'a>>> {
    let last = rows.iter().rposition(|row| !line(row).is_empty());
    let rows = &rows[..last.map_or(0, |last| last + 1)];
    let width = rows.iter().map(Vec::len).min().unwrap_or(0);
    let ruled = |x: &usize| rows.len() >= PANE_ROWS && rows.iter().all(|row| row[*x] == DIVIDER);
    let mut from = 0;
    let mut panes = Vec::new();
    for x in (1..width).filter(ruled).chain([usize::MAX]) {
        panes.push(cut(rows, from, x));
        from = x.saturating_add(1);
    }
    panes
}

/// Whether `line` says what Enter or Esc does in a view, not in a turn that
/// runs (`Working (3s • esc to interrupt)`).
fn keys(line: &str) -> bool {
    let line = line.trim().to_lowercase();
    let mut words = line.split(|c: char| !c.is_alphanumeric());
    !line.ends_with(')') && words.any(|word| ["esc", "enter"].contains(&word))
}

/// Whether the last lines of `rows` list a view's keys.
fn lists_keys(rows: &[Row]) -> bool {
    let lines = rows.iter().rev().map(line).filter(|line| !line.is_empty());
    lines.take(KEYS_LINES).any(|line| keys(&line))
}

/// The dialog or panel drawn over the rest, which stays on the screen: its
/// title or the row its keys act on, and those two columns further in below.
fn floating<'a>(rows: &[Row<'a>]) -> Option<Vec<Row<'a>>> {
    for (top, row) in rows.iter().enumerate() {
        for x in 2..row.len().saturating_sub(1) {
            let alone = row[x - 1] == " " && row[x + 1] == " ";
            let titled = alone && row[x] == RULE;
            if !titled && !(alone && row[x] == CURSOR) {
                continue;
            }
            let below = cut(&rows[top..], x, usize::MAX);
            let listed = |row: &Row| {
                let line = line(row);
                let own = line.strip_prefix("  ");
                own.is_some_and(|line| !line.starts_with(' ') && keys(line))
            };
            let Some(end) = below.iter().take(VIEW_LINES).position(listed) else {
                continue;
            };
            let from = if titled {
                top
            } else {
                top.saturating_sub(VIEW_LINES)
            };
            let dialog = cut(&rows[from..=top + end], x, usize::MAX);
            // What it covers runs on through its margin.
            let covered = |row: &Row| !row.iter().take(2).all(|cell| *cell == " ");
            let start = dialog[..top - from].iter().rposition(covered);
            return Some(dialog[start.map_or(0, |at| at + 1)..].to_vec());
        }
    }
    None
}

/// What the view `rows` asks: its numbered options where a chat can offer
/// them, else its text.
fn read(rows: &[Row]) -> Holds {
    let lines: Vec<String> = rows.iter().map(line).collect();
    match choice(rows) {
        Some((_, options)) if options[0].label.ends_with(APPROVES) => return Holds::Approval,
        Some((question, options))
            if options.len() <= MAX_OPTIONS
                && !options.iter().any(|one| one.label.starts_with(POINTED)) =>
        {
            return Holds::View(Blocker::Choice { question, options });
        }
        _ => {}
    }
    let lines: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.chars().any(char::is_alphanumeric))
        .collect();
    let lines = &lines[lines.len().saturating_sub(VIEW_LINES)..];
    // Its own lines are indented; of the conversation's above it, only the one
    // a turn ends with is.
    let own = |line: &&str| {
        !line.trim_start().starts_with("Worked for ")
            && (line.starts_with([' ', '\u{203a}', '\u{258c}', '\u{2500}']) || keys(line))
    };
    let start = lines.iter().rposition(|line| !own(line));
    let start = start.map_or(0, |at| at + 1);
    let shown = if start < lines.len() {
        &lines[start..]
    } else {
        lines
    };
    Holds::View(Blocker::Unknown { text: text(shown) })
}

/// A numbered option: `› 1. Label  description`, its cursor optional.
fn option(line: &str) -> Option<(usize, DialogOption)> {
    let line = line.trim_start();
    let line = line.strip_prefix(CURSOR).unwrap_or(line).trim_start();
    let (number, rest) = line.split_once(". ")?;
    let number: usize = number.parse().ok()?;
    let rest = rest.trim();
    let (label, description) = match rest.split_once("  ") {
        Some((label, description)) => (label.trim(), Some(description.trim())),
        None => (rest, None),
    };
    if label.is_empty() {
        return None;
    }
    let clip = |text: &str, limit: usize| text.chars().take(limit).collect::<String>();
    Some((
        number,
        DialogOption {
            label: clip(label, 200),
            description: description
                .filter(|d| !d.is_empty())
                .map(|d| clip(&d.split_whitespace().collect::<Vec<_>>().join(" "), 500)),
        },
    ))
}

/// The options numbered from 1 at the end of `rows`, the cursor on one, and
/// the lines just above the first, their question.
fn choice(rows: &[Row]) -> Option<(Option<String>, Vec<DialogOption>)> {
    let lines: Vec<String> = rows.iter().map(line).collect();
    let is_first = |line: &String| option(line).is_some_and(|(number, _)| number == 1);
    let first = lines.iter().rposition(is_first)?;
    let mut options: Vec<DialogOption> = Vec::new();
    let mut chosen = false;
    let mut ended = false;
    for line in &lines[first..] {
        let marked = line.trim_start().starts_with(CURSOR);
        if let Some((number, option)) = option(line)
            && number == options.len() + 1
        {
            options.push(option);
            chosen |= marked;
            ended = false;
        } else if marked {
            // A field under them takes the digits.
            return None;
        } else if line.is_empty() || keys(line) {
            ended = true;
        } else if let Some(last) = options.last_mut().filter(|_| !ended) {
            // Too long for one line.
            let text = last.description.as_mut().unwrap_or(&mut last.label);
            *text = format!("{text} {}", line.trim());
        }
    }
    if !chosen {
        return None;
    }
    let mut question: Vec<&str> = Vec::new();
    let mut gap = 0;
    for line in lines[..first].iter().rev() {
        let text = line.trim_start();
        if text.is_empty() {
            gap += 1;
            continue;
        }
        let conversation = [
            '\u{26a0}', '\u{2022}', '\u{25a0}', '\u{2570}', '\u{256d}', '\u{2502}', '\u{2500}',
            '\u{203a}', '\u{25b8}',
        ];
        if question.len() == QUESTION_LINES
            || (gap > 1 && !question.is_empty())
            || text.starts_with(conversation)
        {
            break;
        }
        gap = 0;
        question.push(line);
    }
    question.reverse();
    let question = text(&question);
    Some(((!question.is_empty()).then_some(question), options))
}

/// Lines as a chat shows them: each line's words, the last of them where too long.
fn text(lines: &[&str]) -> String {
    let words = |line: &&str| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines: Vec<String> = lines.iter().map(words).collect();
    let mut kept = Vec::new();
    let mut size = 0;
    for line in lines.iter().rev() {
        size += line.chars().count() + 1;
        if size > MAX_TEXT {
            break;
        }
        kept.push(line.as_str());
    }
    kept.reverse();
    kept.join("\n")
}

#[cfg(test)]
mod tests;
