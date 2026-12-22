//! A permission dialog where it is answered outside its chat: every part of
//! its call as plain lines, and the one line that says it all when one can.
//! It is allowed only once all of it has been on screen.

use vendetta_kit::{approval, chat_row};
use vendetta_protocol::relayed::Approval;

/// An open dialog, as an agent's card, a peek and a confirmation say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub id: String,
    pub tool: String,
    /// All it asks, when a line can say it.
    pub line: Option<String>,
    /// What it is for, its file, command, changed lines and other arguments,
    /// and why the provider asks.
    pub lines: Vec<String>,
    /// Not all of the call is known here, in words: its terminal answers it.
    pub partial: Option<String>,
}

impl Request {
    pub fn of(open: &Approval) -> Request {
        let wire = open.card();
        let card = approval::card(&wire);
        let headline = wire.title.is_some().then_some(card.title);
        let changed = card
            .diff
            .iter()
            .map(|line| format!("{} {}", line.sign, line.text));
        let parts = headline
            .into_iter()
            .chain(card.path)
            .chain(card.code)
            .chain(changed)
            .chain(card.args)
            .chain(card.reason);
        Request {
            id: open.id.clone(),
            tool: card.tool,
            line: chat_row::asks(&wire).filter(|_| chat_row::says_all(&wire)),
            lines: parts
                .flat_map(|part| {
                    let part = part.replace('\t', "    ");
                    part.split('\n').map(str::to_owned).collect::<Vec<_>>()
                })
                .collect(),
            partial: card.partial.map(|partial| partial.note),
        }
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
        let line = command.line.unwrap();
        assert!(
            line.contains("rm x") && line.contains("cwd: /etc"),
            "{line}"
        );
        assert_eq!(command.partial, None);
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
}
