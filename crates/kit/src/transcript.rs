//! What a chat shows of an agent's work, decided once for iOS and web: the view
//! modes (Reply, Normal, All) and the folded runs of tool calls between two
//! pieces of agent text, with the line each says ("Worked 9m · 17 tools · +14 −2").
use crate::models::Message;
use serde::{Deserialize, Serialize};
use vendetta_app_wire::{Part, PartKind, ToolRun};

/// How much of the agent's work a chat shows. Each device keeps its own choice
/// and hands it to the kit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    /// The owner's prompts, final replies, questions and approvals only.
    Reply,
    /// Agent text, tool calls folded into runs, live edits as cards.
    #[default]
    Normal,
    /// Everything, every tool call expanded (`opens_tools`).
    All,
}

impl ViewMode {
    /// A stored name; anything else is Normal.
    pub fn parse(name: &str) -> ViewMode {
        match name {
            "reply" => ViewMode::Reply,
            "all" => ViewMode::All,
            _ => ViewMode::Normal,
        }
    }

    /// Every tool call shows expanded, its input and output (`tool_detail`).
    pub fn opens_tools(self) -> bool {
        self == ViewMode::All
    }

    pub fn name(self) -> &'static str {
        match self {
            ViewMode::Reply => "reply",
            ViewMode::Normal => "normal",
            ViewMode::All => "all",
        }
    }
}

/// Whether Reply keeps a message: the agent's in-between responses, thinking
/// and progress go; everything else stays.
pub fn reply_keeps(message: &Message) -> bool {
    !message.is_in_between()
}

/// A run's time as its line says it: `45s`, `9m`, `1h 05m`, `2h`.
pub fn duration(seconds: u32) -> String {
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m", seconds / 60),
        _ => {
            let (hours, minutes) = (seconds / 3600, seconds % 3600 / 60);
            if minutes == 0 {
                format!("{hours}h")
            } else {
                format!("{hours}h {minutes:02}m")
            }
        }
    }
}

/// A run's line.
pub fn label(tools: u32, seconds: Option<u32>, added: u32, removed: u32, working: bool) -> String {
    let mut line = String::from(if working { "Working" } else { "Worked" });
    if let Some(seconds) = seconds.filter(|s| *s > 0) {
        line.push(' ');
        line.push_str(&duration(seconds));
    }
    line.push_str(&format!(
        " · {tools} tool{}",
        if tools == 1 { "" } else { "s" }
    ));
    if added + removed > 0 {
        line.push_str(&format!(" · +{added} \u{2212}{removed}"));
    }
    line
}

fn text_part(text: String) -> Part {
    Part {
        kind: PartKind::Text,
        text,
        key: None,
        edit: None,
        run: None,
    }
}

/// A shown response's parts with each unkeyed tool line of its text a `Tool`
/// part of its own, as a keyed one already is.
fn expand(parts: &[Part]) -> Vec<Part> {
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        if part.kind != PartKind::Text {
            out.push(part.clone());
            continue;
        }
        for piece in crate::markdown::split_tool_lines(&part.text) {
            out.push(match piece {
                Ok(line) => Part {
                    kind: PartKind::Tool,
                    text: line,
                    key: None,
                    edit: None,
                    run: None,
                },
                Err(text) => text_part(text),
            });
        }
    }
    out
}

/// Tool lines left unfolded are text again; neighbouring text joins.
fn settle(parts: Vec<Part>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::with_capacity(parts.len());
    for mut part in parts {
        if part.kind == PartKind::Tool && part.key.is_none() {
            part = text_part(part.text);
        }
        match out.last_mut() {
            Some(last) if last.kind == PartKind::Text && part.kind == PartKind::Text => {
                last.text.push_str("\n\n");
                last.text.push_str(&part.text);
            }
            _ => out.push(part),
        }
    }
    out
}

/// A run being gathered: where its line goes, and what it folds.
struct Open {
    /// The message and place of its placeholder.
    at: (usize, usize),
    tools: Vec<Part>,
    /// Edit cards met while it was open stay where they are; they count.
    edits: u32,
    added: u32,
    removed: u32,
    /// The message holding its newest call.
    last: usize,
}

fn eligible(message: &Message) -> bool {
    message.step && !message.is_thinking
}

/// Folds each run of tool calls (two or more, live edits counted) between two
/// pieces of agent text into one `Run` part, over all of a turn's responses
/// and the in-between messages of history; a message left with nothing drops.
/// Live edit cards stay visible, after their run's line. `running`: the newest
/// run, when nothing follows it, is still going.
pub fn fold_runs(shown: Vec<Message>, running: bool) -> Vec<Message> {
    let mut parts: Vec<Vec<Part>> = shown.iter().map(|m| expand(&m.parts)).collect();
    let mut touched = vec![0u32; shown.len()];
    let mut open: Option<Open> = None;
    // Where a run's time starts: the message before its first.
    let mut before: Option<i64> = None;
    let mut start_ts: Option<i64> = None;
    let close = |open: &mut Option<Open>,
                 parts: &mut Vec<Vec<Part>>,
                 touched: &mut Vec<u32>,
                 start_ts: Option<i64>,
                 working: bool| {
        let Some(run) = open.take() else { return };
        let calls = run.tools.len() as u32 + run.edits;
        let (msg, at) = run.at;
        if calls < 2 || run.tools.is_empty() {
            touched[msg] -= run.tools.len() as u32;
            parts[msg].splice(at..=at, run.tools);
            return;
        }
        // Only a transcript's times tell: a running turn's responses share one.
        let seconds = start_ts
            .filter(|_| shown[run.last].history)
            .map(|start| (shown[run.last].ts - start) / 1000)
            .filter(|s| *s > 0)
            .map(|s| s.min(i64::from(u32::MAX)) as u32);
        parts[msg][at] = Part {
            kind: PartKind::Run,
            text: String::new(),
            key: None,
            edit: None,
            run: Some(ToolRun {
                label: label(calls, seconds, run.added, run.removed, working),
                tools: calls,
                seconds,
                added: run.added,
                removed: run.removed,
                working,
                parts: run.tools,
            }),
        };
        // Its line stands in this message, whatever message its calls were in.
        touched[msg] += 1;
    };
    for (index, message) in shown.iter().enumerate() {
        if message.is_status() {
            continue;
        }
        if !eligible(message) {
            close(&mut open, &mut parts, &mut touched, start_ts, false);
            before = Some(message.ts);
            continue;
        }
        let own = std::mem::take(&mut parts[index]);
        let mut kept: Vec<Part> = Vec::with_capacity(own.len());
        for part in own {
            match part.kind {
                PartKind::Tool | PartKind::Edit => {
                    let gathering = open.get_or_insert_with(|| {
                        // The run began after this message's own text, or after the message before.
                        let after_text = kept.iter().any(|p| p.kind == PartKind::Text);
                        start_ts = Some(if after_text {
                            message.ts
                        } else {
                            before.unwrap_or(message.ts)
                        });
                        kept.push(text_part(String::new()));
                        Open {
                            at: (index, kept.len() - 1),
                            tools: Vec::new(),
                            edits: 0,
                            added: 0,
                            removed: 0,
                            last: index,
                        }
                    });
                    gathering.last = index;
                    if part.kind == PartKind::Tool {
                        gathering.tools.push(part);
                        touched[index] += 1;
                    } else {
                        // A live edit's card stays where it is, after the run's line.
                        gathering.edits += 1;
                        for file in part.edit.iter().flat_map(|e| e.files.iter()) {
                            gathering.added += file.added;
                            gathering.removed += file.removed;
                        }
                        kept.push(part);
                    }
                }
                _ => {
                    if open.is_some() {
                        // Closing writes into `parts`: this message is there first.
                        parts[index] = std::mem::take(&mut kept);
                        close(&mut open, &mut parts, &mut touched, start_ts, false);
                        kept = std::mem::take(&mut parts[index]);
                    }
                    kept.push(part);
                }
            }
        }
        parts[index] = kept;
        before = Some(message.ts);
    }
    if open.is_some() {
        close(&mut open, &mut parts, &mut touched, start_ts, running);
    }
    let mut out = Vec::with_capacity(shown.len());
    for (index, mut message) in shown.into_iter().enumerate() {
        let emptied = eligible(&message) && parts[index].is_empty() && !message.parts.is_empty();
        if touched[index] == 0 && !emptied {
            out.push(message);
            continue;
        }
        let settled = settle(std::mem::take(&mut parts[index]));
        if settled.is_empty() {
            continue;
        }
        message.text = settled
            .iter()
            .filter(|p| p.kind == PartKind::Text)
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        message.parts = settled;
        out.push(message);
    }
    out
}
