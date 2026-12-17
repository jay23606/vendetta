//! A question's card as the apps show it: which buttons show and to whom,
//! how an action is weighted, and its heading. What a resolved question
//! asked is `asked.rs`.
use vendetta_app_wire::{AnswerBy, Answerable, Question};

/// Whether a question's or approval's buttons show: it has some, its agent's
/// live session takes an answer from here now, and this person may give it.
/// `shared` is the chat's share, `Some(linked)` for another person's chat:
/// they answer questions while the sharer answers; approvals stay the owner's.
pub fn shows_buttons(
    has_buttons: bool,
    answerable: Option<&Answerable>,
    shared: Option<bool>,
    approval: bool,
) -> bool {
    let now = answerable.is_none_or(|answerable| answerable.by == AnswerBy::Now);
    let action = if approval { "approve" } else { "answer" };
    has_buttons && now && crate::sharing::allows(shared, action)
}

/// An action that ends the card's page, drawn as its main button: Submit or Done.
pub fn is_primary(action: &str) -> bool {
    matches!(action, "Submit" | "Done")
}

/// The card's header: "Question", "Review answers", with "2 of 3" when it has pages.
pub fn heading(question: &Question) -> (String, Option<String>) {
    let label = if question.review {
        "Review answers"
    } else {
        "Question"
    };
    let step = match (question.step, question.steps) {
        (Some(step), Some(steps)) if steps > 1 => Some(format!("{step} of {steps}")),
        _ => None,
    };
    (label.to_owned(), step)
}

/// The hint under a multi-select's prompt.
pub const MULTI_HINT: &str = "Choose any, then Done.";
