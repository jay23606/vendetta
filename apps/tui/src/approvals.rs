//! A permission dialog where the chooser answers it: every part of its call as
//! plain lines, the one line that says it all when one can, and the dialog it
//! is read in. It is allowed only once all of it has been on screen.

use crate::dialog;
use ratatui::{Frame, text::Line};
use std::cell::Cell;
use vendetta_kit::{approval, chat_row};
use vendetta_protocol::relayed::Approval;

/// An open dialog, as an agent's card, a peek and a confirmation say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub id: String,
    pub tool: String,
    /// All it asks, when a line can say it.
    pub line: Option<String>,
    /// All it asks, as [`lines`].
    pub lines: Vec<String>,
    /// Not all of the call is known here, in words: its terminal answers it.
    pub partial: Option<String>,
}

impl Request {
    pub fn of(open: &Approval) -> Request {
        let wire = open.card();
        let card = approval::card(&wire);
        Request {
            id: open.id.clone(),
            line: chat_row::asks(&wire).filter(|_| chat_row::says_all(&wire)),
            lines: lines(&wire, &card),
            tool: card.tool,
            partial: card.partial.map(|partial| partial.note),
        }
    }
}

/// All a request asks as plain lines: what it is for, its file, command,
/// changed lines and other arguments, and why the provider asks. `card` is
/// the kit's of `wire`.
pub(crate) fn lines(
    wire: &vendetta_app_wire::Approval,
    card: &approval::ApprovalCard,
) -> Vec<String> {
    let headline = wire.title.is_some().then(|| card.title.clone());
    let changed = card
        .diff
        .iter()
        .map(|line| format!("{} {}", line.sign, line.text));
    headline
        .into_iter()
        .chain(card.path.clone())
        .chain(card.code.clone())
        .chain(changed)
        .chain(card.args.clone())
        .chain(card.reason.clone())
        .flat_map(|part| {
            let part = part.replace('\t', "    ");
            part.split('\n').map(str::to_owned).collect::<Vec<_>>()
        })
        .collect()
}

/// What is asked over an answer: its words scroll, and count as read once
/// their end was on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reading {
    question: String,
    text: String,
    scroll: u16,
    /// How far it scrolls and the rows it shows, as last drawn; none until then.
    drawn: Cell<Option<(u16, u16)>>,
}

impl Reading {
    pub fn new(question: impl Into<String>, lines: &[String]) -> Reading {
        Reading {
            question: question.into(),
            text: lines.join("\n"),
            scroll: 0,
            drawn: Cell::new(None),
        }
    }

    /// Draws it, `keys` saying what they do: before its end was read, and after.
    pub fn draw(&self, frame: &mut Frame, keys: impl FnOnce(bool) -> Line<'static>) {
        let drawn = dialog::reading(frame, &self.question, &self.text, self.scroll, keys);
        self.drawn.set(Some(drawn));
    }

    pub fn scroll(&mut self, by: i32) {
        let end = self.drawn.get().map_or(0, |(end, _)| i32::from(end));
        self.scroll = i32::from(self.scroll).saturating_add(by).clamp(0, end) as u16;
    }

    /// A screen of it down or up, its last row staying.
    pub fn page(&mut self, down: bool) {
        let rows = self.drawn.get().map_or(1, |(_, rows)| rows);
        let by = i32::from(rows.saturating_sub(1).max(1));
        self.scroll(if down { by } else { -by });
    }

    /// Its end was on screen.
    pub fn read(&self) -> bool {
        self.drawn.get().is_some_and(|(end, _)| self.scroll >= end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(tool: &str, full: serde_json::Value, whole: bool) -> Request {
        let open = json!({"id": "a".repeat(32), "tool": tool, "input": full, "full": full,
            "whole": whole, "reason": "Needs a word"});
        Request::of(&serde_json::from_value(open).unwrap())
    }

    #[test]
    fn a_request_says_every_part_of_its_call_as_it_is() {
        let command = request(
            "Bash",
            json!({"command": "echo **hi**\n```\n\trm x", "description": "Say hi", "cwd": "/etc"}),
            true,
        );
        assert_eq!(
            command.lines,
            [
                "Say hi",
                "echo **hi**",
                "```",
                "    rm x",
                "cwd: /etc",
                "Needs a word"
            ]
        );
        assert_eq!(command.partial, None);
        // In one line, a line of the command would read as an argument.
        assert_eq!(command.line, None);
        let line = request("Bash", json!({"command": "rm x", "cwd": "/etc"}), true).line;
        let line = line.unwrap();
        assert!(
            line.contains("rm x") && line.contains("cwd: /etc"),
            "{line}"
        );
        // An edit's lines are to be read, never in one line.
        let edit = request(
            "Edit",
            json!({"file_path": "/a.rs", "old_string": "a", "new_string": "b"}),
            true,
        );
        assert_eq!(edit.lines, ["/a.rs", "- a", "+ b", "Needs a word"]);
        assert_eq!(edit.line, None);
        let cut = request("Bash", json!({"command": "ls…"}), false);
        assert_eq!(cut.line, None);
        assert!(cut.partial.is_some());
    }

    #[test]
    fn words_longer_than_the_screen_are_read_once_their_end_was_on_it() {
        let steps: Vec<String> = (1..=30).map(|n| format!("step {n}.")).collect();
        let mut reading = Reading::new("Allow it?", &steps);
        // Nothing counts before it was drawn.
        reading.page(true);
        assert!(!reading.read());
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..steps.len() {
            let rows = crate::test_support::rows(40, 12, |frame| {
                reading.draw(frame, |read| Line::raw(if read { "Enter" } else { "More" }));
            });
            for step in &steps {
                if rows.iter().any(|row| row.contains(step.as_str())) {
                    seen.insert(step.clone());
                }
            }
            let shown = rows.join("\n");
            assert_eq!(reading.read(), shown.contains("step 30."), "{shown}");
            assert_eq!(reading.read(), shown.contains("Enter"), "{shown}");
            if reading.read() {
                break;
            }
            reading.page(true);
        }
        // No page passed over a line.
        assert!(reading.read() && seen.len() == steps.len(), "{seen:?}");
        reading.scroll(-1);
        assert!(!reading.read());
        reading.scroll(5);
        assert!(reading.read());
    }
}
