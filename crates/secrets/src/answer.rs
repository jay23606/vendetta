//! What a failed call of the worker's `secret_*` methods means to the CLI, read once,
//! from the error's own code: words further in may quote another error's.

use vendetta_protocol::WORKER_STARTING;
use vendetta_protocol::secrets::{ErrorCode, KEPT};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// No answer: whether the worker did it is not known.
    Lost,
    /// This worker is stopping (`worker_stopping`).
    Stopping,
    /// It just started, and did nothing yet: the same call again is answered.
    Starting,
    /// Inside a sandbox, its host did not take or answer the call (`host_*`).
    HostAway,
    /// The owner has not decided this request (`secrets_pending: request ID`).
    Undecided(String),
    /// The save failed, and the worker keeps its value as this request ([`KEPT`]).
    Kept(String),
    /// Any other: the worker's last word on the call.
    Final,
}

impl Answer {
    pub(crate) fn of(error: &anyhow::Error) -> Self {
        let Some(vendetta_protocol_rt::Answered(text)) = error.downcast_ref() else {
            return Self::Lost;
        };
        let code = text.split(':').next().unwrap_or_default().trim();
        match code {
            "worker_stopping" => return Self::Stopping,
            WORKER_STARTING => return Self::Starting,
            _ => {}
        }
        if code.starts_with("host_") {
            return Self::HostAway;
        }
        let pending = ErrorCode::Pending.as_str();
        if let Some(request) = text
            .strip_prefix(pending)
            .and_then(|rest| rest.strip_prefix(": request "))
            .and_then(request_id)
        {
            return Self::Undecided(request);
        }
        match text.rsplit_once(KEPT).and_then(|(_, id)| request_id(id)) {
            Some(request) => Self::Kept(request),
            None => Self::Final,
        }
    }
}

/// `text` when it is a request's id and nothing more.
fn request_id(text: &str) -> Option<String> {
    let id = text.trim();
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    (!id.is_empty() && id.chars().all(valid)).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_protocol_rt::{Answered, Uncertain};

    #[test]
    fn an_answer_is_told_by_its_own_code() {
        let of = |text: &str| Answer::of(&Answered(text.to_owned()).into());
        let kept = |text: &str| format!("{text}; {KEPT}r-01");
        assert_eq!(
            of("secrets_pending: request r-01"),
            Answer::Undecided("r-01".into())
        );
        for text in [
            "secrets_failed: the password manager failed",
            "secrets_pending: the password manager refused it",
            "secrets_failed: the owner has not decided request r-02 yet",
            "",
        ] {
            assert_eq!(of(&kept(text)), Answer::Kept("r-01".into()), "{text}");
        }
        // Another error quoted inside changes nothing.
        assert_eq!(
            of(
                "worker_stopping: the worker is restarting (secrets_pending: request r-01); the value it kept is lost"
            ),
            Answer::Stopping
        );
        assert_eq!(of("worker_starting: call again"), Answer::Starting);
        assert_eq!(
            of(&kept("worker_stopping: the worker is restarting")),
            Answer::Stopping
        );
        for text in ["host_gone: x", "host_busy: x", "host_timeout: x"] {
            assert_eq!(of(text), Answer::HostAway, "{text}");
        }
        for text in [
            "owner_only: secret_save is for the owner",
            "Invalid arguments: missing field `scheme`",
            "Unknown tool: secret_save",
            "secrets_denied: the owner said no; the value is dropped",
            "secrets_too_large: a call from a sandbox is at most 1 MiB",
            "secrets_failed: x; the value is lost: no vault takes it",
            "secrets_pending: confirm with vendetta secret confirm",
            "secrets_pending",
            "a host_gone: x",
        ] {
            assert_eq!(of(text), Answer::Final, "{text}");
        }
        // Context a caller adds hides nothing, and no answer is none.
        let error = anyhow::Error::from(Answered("secrets_pending: request r-01".into()));
        assert_eq!(
            Answer::of(&error.context("secret_save")),
            Answer::Undecided("r-01".into())
        );
        for lost in [
            Uncertain("Control request secret_save timed out".into()).into(),
            anyhow::anyhow!("secrets_pending: request r-01"),
            anyhow::anyhow!("Control connection is closed"),
        ] {
            assert_eq!(Answer::of(&lost), Answer::Lost, "{lost}");
        }
    }
}
