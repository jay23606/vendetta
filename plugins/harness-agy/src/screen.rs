//! agy's screen as it draws it at its prompt, from the bottom: its footer
//! under a rule (`esc to cancel` while a turn runs, `press ctrl+c again to
//! exit` after one Ctrl+C, `N task(s)` while background tasks run), the
//! panel listing those tasks between rules, its prompt box (`> ` and what is
//! typed, between rules), and above it the conversation, prompts as `> `
//! lines, prompts waiting behind the turn as `▸ ` lines, and a spinner while
//! it works. `/tasks` replaces the panel and footer with a list whose
//! selected row starts with `>`. What the worker cannot learn from agy's
//! hooks it reads here: whether anything runs, how an interrupt stops it,
//! and whether a prompt typed into it was taken.
use vendetta_harness::native::{InterruptStep, ScreenStatus, Typed};

/// The lines under the prompt box at most: the task panel, a rule, the footer.
const BELOW: usize = 16;
/// What agy draws under a turn it cut short: Esc or Ctrl+C, which runs no hook.
const INTERRUPTED: &str = "Interrupted \u{b7} What should";
/// The `/tasks` list's keys line.
const TASKS_KEYS: &str = "k Kill Task";
/// How much of a prompt's start is matched on the screen.
const MATCHED: usize = 40;

/// agy at its prompt, as its screen draws it.
pub(crate) struct Shown<'a> {
    above: &'a [&'a str],
    prompt: &'a [&'a str],
    /// Its background tasks still running, as the panel names them.
    running: Vec<&'a str>,
    /// The footer names tasks the panel does not show.
    footer_tasks: bool,
    footer: &'a str,
}

/// The screen's lines with text, each without trailing blanks.
pub(crate) fn lines(screen: &str) -> Vec<&str> {
    screen
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// agy's prompt layout on `lines`; `None` when its prompt box is not at the
/// bottom (starting, a picker, the `/tasks` list).
pub(crate) fn parse<'a>(lines: &'a [&'a str]) -> Option<Shown<'a>> {
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let last = *rules.last()?;
    // The footer: one line under the last rule.
    if lines.len() - last > 2 {
        return None;
    }
    let footer = lines.get(last + 1).copied().unwrap_or_default();
    // The prompt box ends at the last rule, or at the one above the task panel.
    for bottom in rules.iter().rev().take(2).copied() {
        let Some(top) = rules.iter().rev().copied().find(|&rule| rule < bottom) else {
            continue;
        };
        if top + 1 >= bottom || !lines[top + 1].trim_start().starts_with('>') {
            continue;
        }
        let panel = lines.get(bottom + 1..last).unwrap_or_default();
        if lines.len() - bottom > BELOW || !panel.iter().all(|line| is_task(line)) {
            continue;
        }
        return Some(Shown {
            above: &lines[..top],
            prompt: &lines[top + 1..bottom],
            running: panel
                .iter()
                .filter(|line| line.trim_end().ends_with(" running"))
                .map(|line| task_name(line))
                .collect(),
            footer_tasks: panel.is_empty() && footer.contains(" task(s)"),
            footer,
        });
    }
    None
}

impl Shown<'_> {
    /// A turn runs: its footer says Esc cancels it, or prompts wait behind
    /// it, or its spinner shows above the prompt.
    fn working(&self) -> bool {
        self.footer.trim_start().starts_with("esc to cancel")
            || self.footer.contains("edit queued messages")
            || self.above.iter().rev().take(4).any(|line| is_spinner(line))
    }

    fn exit_confirm(&self) -> bool {
        self.footer.trim_start().starts_with("press ctrl+c again")
    }

    fn tasks_running(&self) -> bool {
        !self.running.is_empty() || self.footer_tasks
    }

    /// What is typed into its prompt, without the `>`.
    fn typed(&self) -> String {
        let mut text = String::new();
        for (index, line) in self.prompt.iter().enumerate() {
            let line = if index == 0 {
                line.trim_start().strip_prefix('>').unwrap_or(line)
            } else {
                line
            };
            text.push_str(line.trim());
            text.push(' ');
        }
        text.trim().to_owned()
    }
}

/// What the screen says of agy that no hook does: idle at its prompt once no
/// turn and no background task runs (an interrupt, or tasks it was waiting
/// on stopped, run none), or the background tasks it still runs.
pub(crate) fn screen_status(screen: &str) -> Option<ScreenStatus> {
    let lines = lines(screen);
    let shown = parse(&lines)?;
    if shown.working() {
        return None;
    }
    if shown.tasks_running() {
        let detail = match shown.running.as_slice() {
            [] => "Background tasks running".to_owned(),
            [one] => format!("Background task: {one}"),
            [one, rest @ ..] => format!("Background task: {one} (+{} more)", rest.len()),
        };
        return Some(ScreenStatus {
            idle: false,
            detail: detail.chars().take(200).collect(),
        });
    }
    let interrupted = shown
        .above
        .iter()
        .rev()
        .take(2)
        .any(|line| line.contains(INTERRUPTED));
    Some(ScreenStatus {
        idle: true,
        detail: if interrupted {
            "Interrupted"
        } else {
            "Ready for a prompt"
        }
        .into(),
    })
}

/// The next key that stops what agy runs: Esc ends a turn (Ctrl+C would leave
/// it asking to press it again to exit) and clears that question; `/tasks`
/// then kills each background task with `k`, and Esc closes its list.
pub(crate) fn interrupt_step(screen: &str) -> InterruptStep {
    let key = |key: &str| InterruptStep::Key { key: key.into() };
    let lines = lines(screen);
    if let Some(step) = tasks_list_step(&lines) {
        return step;
    }
    let Some(shown) = parse(&lines) else {
        return InterruptStep::Stuck {
            reason: "its screen shows neither its prompt nor its task list".into(),
        };
    };
    if shown.working() || shown.exit_confirm() {
        return key("escape");
    }
    if !shown.tasks_running() {
        return InterruptStep::Done;
    }
    if !shown.typed().is_empty() {
        return InterruptStep::Stuck {
            reason: "its background tasks run, and its prompt holds unsent text".into(),
        };
    }
    InterruptStep::Submit {
        text: "/tasks".into(),
    }
}

/// In the `/tasks` list: `k` on a running task, else the arrow to the next
/// one, else Esc to close it.
fn tasks_list_step(lines: &[&str]) -> Option<InterruptStep> {
    let bottom = &lines[lines.len().saturating_sub(BELOW + 4)..];
    let keys = bottom.iter().rposition(|line| line.contains(TASKS_KEYS))?;
    let rows: Vec<&str> = bottom[..keys]
        .iter()
        .copied()
        .filter(|line| is_task(line.trim_start().strip_prefix('>').unwrap_or(line)))
        .collect();
    let running = |line: &&str| line.trim_end().ends_with(" running");
    let key = |key: &str| Some(InterruptStep::Key { key: key.into() });
    let Some(cursor) = rows
        .iter()
        .position(|line| line.trim_start().starts_with('>'))
    else {
        return key("escape");
    };
    if running(&rows[cursor]) {
        key("k")
    } else if rows[cursor + 1..].iter().any(running) {
        key("down")
    } else if rows[..cursor].iter().any(running) {
        key("up")
    } else {
        key("escape")
    }
}

/// Where `text`, typed into agy's prompt and submitted, is: still in its
/// prompt, queued behind its turn (`▸ `), or its newest prompt (`> `).
pub(crate) fn typed(screen: &str, text: &str) -> Option<Typed> {
    let wanted: String = compact(text.lines().find(|line| !line.trim().is_empty())?)
        .chars()
        .take(MATCHED)
        .collect();
    if wanted.is_empty() {
        return None;
    }
    let lines = lines(screen);
    let shown = parse(&lines)?;
    if compact(&shown.typed()).starts_with(&wanted) {
        return Some(Typed::InPrompt);
    }
    let above = shown.above;
    // A line with `mark`, and the indented lines it wraps onto.
    let starts = |at: usize, mark: &str| {
        let Some(first) = above[at].strip_prefix(mark) else {
            return false;
        };
        let mut text = compact(first);
        for line in above[at + 1..]
            .iter()
            .take_while(|line| line.starts_with("  "))
        {
            if text.len() >= wanted.len() {
                break;
            }
            text.push_str(&compact(line));
        }
        text.starts_with(&wanted)
    };
    if (0..above.len()).any(|at| starts(at, "\u{25b8} ")) {
        return Some(Typed::Queued);
    }
    let newest = (0..above.len())
        .rev()
        .find(|&at| above[at].starts_with("> "));
    if newest.is_some_and(|at| starts(at, "> ")) {
        return Some(Typed::Submitted);
    }
    Some(Typed::Absent)
}

/// Text without its whitespace, which agy's wrapping moves.
fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// A rule across the screen: box-drawing dashes only.
pub(crate) fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.chars().count() >= 8 && line.chars().all(|c| c == '\u{2500}')
}

/// A background task's row: `● [time] command state`.
fn is_task(line: &str) -> bool {
    line.trim_start().starts_with("\u{25cf} [")
}

/// A task's command and since when, as its row names them.
fn task_name(line: &str) -> &str {
    let row = line.trim_start().trim_start_matches('\u{25cf}').trim();
    row.strip_suffix("running").unwrap_or(row).trim()
}

/// agy's spinner, a braille glyph before what it does (`⣷  Working...`).
fn is_spinner(line: &str) -> bool {
    let mut chars = line.trim_start().chars();
    chars
        .next()
        .is_some_and(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
        && chars.next().is_some_and(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "────────────────────────────────────────";

    fn screen(above: &str, prompt: &str, tasks: &[&str], footer: &str) -> String {
        let mut screen = format!("{above}\n{RULE}\n{prompt}\n{RULE}\n");
        if !tasks.is_empty() {
            for task in tasks {
                screen.push_str(&format!("  \u{25cf} [01:38:10] {task}\n"));
            }
            screen.push_str(&format!("{RULE}\n"));
        }
        screen.push_str(footer);
        screen.push('\n');
        screen
    }

    const IDLE: &str = "? for shortcuts                         auto · Gemini 4 Hydrogen · low";
    const TASKS: &str = "? for shortcuts       auto · Gemini 4 Hydrogen · low · 1 task(s) · /tasks";
    const WORKING: &str = "esc to cancel     auto · Gemini 4 Hydrogen · low · 1 task(s) · /tasks";
    const CONFIRM: &str =
        "press ctrl+c again to exit     auto · Gemini 4 Hydrogen · low · 1 task(s) · /tasks";

    #[test]
    fn idle_only_with_no_turn_and_no_task() {
        let status = |screen: &str| screen_status(screen).map(|s| (s.idle, s.detail));
        assert_eq!(
            status(&screen("> hi\n  hi", ">", &[], IDLE)),
            Some((true, "Ready for a prompt".into()))
        );
        let interrupted = "> Write an essay\n  \u{23bf}  Interrupted \u{b7} What should Antigravity CLI do instead?";
        assert_eq!(
            status(&screen(interrupted, ">", &[], IDLE)),
            Some((true, "Interrupted".into()))
        );
        // Text typed into the prompt is the owner's: still nothing runs.
        assert!(status(&screen("> hi", "> next", &[], IDLE)).unwrap().0);
        assert_eq!(
            status(&screen("> hi", ">", &["sleep 300 running"], TASKS)),
            Some((false, "Background task: [01:38:10] sleep 300".into()))
        );
        assert_eq!(
            status(&screen(
                "> hi",
                ">",
                &["sleep 300 running", "node x.js running", "ls cancelled"],
                TASKS
            ))
            .unwrap()
            .1,
            "Background task: [01:38:10] sleep 300 (+1 more)"
        );
        // A task done is no work.
        assert!(
            status(&screen("> hi", ">", &["sleep 300 cancelled"], IDLE))
                .unwrap()
                .0
        );
        assert_eq!(
            status(&screen("> essay\n\u{28f7}  Working...", ">", &[], WORKING)),
            None
        );
        assert_eq!(
            status(&screen(
                "> essay\n\u{28bf}  Generating...\n\u{2514} Tip: Press ?\n\u{25b8} more (alt+m to send immediately)",
                ">",
                &[],
                "  Press up to edit queued messages     auto · Gemini 4 Hydrogen · low"
            )),
            None
        );
        assert_eq!(status("Signing in..."), None);
    }

    #[test]
    fn an_interrupt_escapes_a_turn_then_kills_each_task() {
        let key = |key: &str| InterruptStep::Key { key: key.into() };
        assert_eq!(
            interrupt_step(&screen(
                "> essay\n\u{28f7}  Working...",
                ">",
                &["sleep 300 running"],
                WORKING
            )),
            key("escape")
        );
        assert_eq!(
            interrupt_step(&screen("> hi", ">", &["sleep 300 running"], CONFIRM)),
            key("escape")
        );
        assert_eq!(
            interrupt_step(&screen("> hi", ">", &["sleep 300 running"], TASKS)),
            InterruptStep::Submit {
                text: "/tasks".into()
            }
        );
        assert!(matches!(
            interrupt_step(&screen("> hi", "> draft", &["sleep 300 running"], TASKS)),
            InterruptStep::Stuck { .. }
        ));
        assert_eq!(
            interrupt_step(&screen("> hi", ">", &[], IDLE)),
            InterruptStep::Done
        );
        let list = |rows: &[&str]| {
            format!(
                "> hi\n{RULE}\n>\n{RULE}\nTasks\nAgent Backgrounded\n{}\nKeyboard: ↑/↓ Navigate  ←/→ Page  enter View output  k Kill Task  x Remove Task From List\n                 auto · Gemini 4 Hydrogen · low · 1 task(s) · /tasks\n",
                rows.join("\n")
            )
        };
        assert_eq!(
            interrupt_step(&list(&[
                "> ● [01:38:10] sleep 300     running",
                "  ● [01:36:46] sleep 600     running"
            ])),
            key("k")
        );
        assert_eq!(
            interrupt_step(&list(&[
                "> ● [01:38:10] sleep 300     cancelled",
                "  ● [01:36:46] sleep 600     running"
            ])),
            key("down")
        );
        assert_eq!(
            interrupt_step(&list(&[
                "  ● [01:38:10] sleep 300     running",
                "> ● [01:36:46] sleep 600     cancelled"
            ])),
            key("up")
        );
        assert_eq!(
            interrupt_step(&list(&[
                "  ● [01:38:10] sleep 300     cancelled",
                "> ● [01:36:46] sleep 600     cancelled"
            ])),
            key("escape")
        );
        assert!(matches!(
            interrupt_step("Signing in..."),
            InterruptStep::Stuck { .. }
        ));
    }

    #[test]
    fn a_typed_prompt_is_found_where_it_went() {
        let text = "Reply with the word BANANA";
        assert_eq!(
            typed(
                &screen("> hi", "> Reply with the word BANANA", &[], IDLE),
                text
            ),
            Some(Typed::InPrompt)
        );
        assert_eq!(
            typed(
                &screen(
                    "> hi\n> Reply with the word BANANA\n  BANANA",
                    ">",
                    &[],
                    IDLE
                ),
                text
            ),
            Some(Typed::Submitted)
        );
        // An older prompt is not this one.
        assert_eq!(
            typed(
                &screen(
                    "> Reply with the word BANANA\n  BANANA\n> other",
                    ">",
                    &[],
                    IDLE
                ),
                text
            ),
            Some(Typed::Absent)
        );
        assert_eq!(
            typed(
                &screen(
                    "> essay\n\u{28bf}  Generating...\n\u{25b8} Reply with the word BANANA (alt+m to send immediately)",
                    ">",
                    &[],
                    "  Press up to edit queued messages"
                ),
                text
            ),
            Some(Typed::Queued)
        );
        assert_eq!(
            typed(&screen("> hi", ">", &["sleep 300 running"], CONFIRM), text),
            Some(Typed::Absent)
        );
        // Wrapped and multi-line prompts match by their first line's start.
        let long = "Line one of a multi line message that goes on and on\nline two";
        assert_eq!(
            typed(
                &screen(
                    "> Line one of a multi line\n  message that goes on and on\n  line two",
                    ">",
                    &[],
                    IDLE
                ),
                long
            ),
            Some(Typed::Submitted)
        );
        assert_eq!(typed("Signing in...", text), None);
    }
}
