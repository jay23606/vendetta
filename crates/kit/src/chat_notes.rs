//! What else holds for a chat, a sentence each, as its info window lists them: muted, kept, shared,
//! declared, about to go, or waiting for something.
use serde::Deserialize;

/// The chat as its window's notes read it.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(default, rename_all = "camelCase")]
pub struct ChatHolds {
    pub muted: bool,
    pub kept: bool,
    pub ephemeral: bool,
    /// When auto-delete removes it, only while it would.
    pub deletes_ms: Option<i64>,
    /// Who shares it with this person.
    pub shared_by: Option<String>,
    /// Who this person shares it with.
    pub shares: Vec<String>,
    pub declared: Option<HeldDeclared>,
    pub reload_pending: bool,
    /// When its status was last reported, once that is too long ago.
    pub stale_ms: Option<i64>,
}

/// How a project file's agent stands.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(default, rename_all = "camelCase")]
pub struct HeldDeclared {
    pub paused: bool,
    pub idle_stopped: bool,
    pub failed: Option<String>,
}

/// Each note that holds, the owner's own choices first.
pub fn chat_notes(chat: &ChatHolds, now_ms: i64) -> Vec<String> {
    let shares: Vec<&str> = chat.shares.iter().map(String::as_str).collect();
    let said = |holds: bool, words: &str| holds.then(|| words.to_owned());
    [
        said(chat.muted, "Muted: only its own alerts reach you"),
        said(chat.kept, "Kept: never deleted automatically"),
        said(
            chat.ephemeral && !chat.kept && chat.deletes_ms.is_none(),
            "Ephemeral: deleted once idle for a while",
        ),
        chat.deletes_ms
            .map(|at| crate::words::deletes_in(at, now_ms)),
        chat.shared_by
            .as_ref()
            .map(|by| format!("Shared by {by}"))
            .or_else(|| crate::names::shared_with(&shares)),
        chat.declared.as_ref().map(declared_note),
        said(chat.reload_pending, "Loads its new tools when it is idle"),
        chat.stale_ms.map(|at| crate::words::stale_for(at, now_ms)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn declared_note(declared: &HeldDeclared) -> String {
    let state = crate::files::declared_line(
        declared.paused,
        declared.idle_stopped,
        declared.failed.as_deref(),
    );
    match state {
        None => "Always runs: its project’s vendetta.toml declares it".to_owned(),
        Some(state) if declared.idle_stopped && declared.failed.is_none() && !declared.paused => {
            format!("{state}: a prompt, a schedule or a team update starts it")
        }
        Some(state) => format!("{state}: Start runs it again"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_chat_has_no_notes() {
        assert!(chat_notes(&ChatHolds::default(), 0).is_empty());
    }

    #[test]
    fn each_thing_that_holds_is_a_sentence() {
        let chat = ChatHolds {
            muted: true,
            kept: true,
            ephemeral: true,
            shares: vec!["Ana".into(), "Bo".into()],
            declared: Some(HeldDeclared::default()),
            reload_pending: true,
            stale_ms: Some(1),
            ..ChatHolds::default()
        };
        assert_eq!(
            chat_notes(&chat, 3 * 3_600_000 + 1),
            [
                "Muted: only its own alerts reach you",
                "Kept: never deleted automatically",
                "Shared with Ana and Bo",
                "Always runs: its project’s vendetta.toml declares it",
                "Loads its new tools when it is idle",
                "Status stale for 3h",
            ]
        );
    }

    #[test]
    fn one_that_goes_says_when_and_another_persons_who_shares_it() {
        let chat = ChatHolds {
            ephemeral: true,
            deletes_ms: Some(25 * 60_000),
            shared_by: Some("Ana".into()),
            shares: vec!["Bo".into()],
            ..ChatHolds::default()
        };
        assert_eq!(chat_notes(&chat, 0), ["Deletes in 25m", "Shared by Ana"]);
        let waiting = ChatHolds {
            ephemeral: true,
            ..ChatHolds::default()
        };
        assert_eq!(
            chat_notes(&waiting, 0),
            ["Ephemeral: deleted once idle for a while"]
        );
    }

    #[test]
    fn a_declared_agent_that_stands_says_what_starts_it() {
        let note = |paused, idle_stopped, failed: Option<&str>| {
            let declared = Some(HeldDeclared {
                paused,
                idle_stopped,
                failed: failed.map(str::to_owned),
            });
            chat_notes(
                &ChatHolds {
                    declared,
                    ..ChatHolds::default()
                },
                0,
            )
            .remove(0)
        };
        assert_eq!(note(true, false, None), "Paused: Start runs it again");
        assert_eq!(
            note(false, true, None),
            "Stopped while idle: a prompt, a schedule or a team update starts it"
        );
        assert_eq!(
            note(false, false, Some("crash_loop")),
            "Failed · kept exiting: Start runs it again"
        );
    }
}
