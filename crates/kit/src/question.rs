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

/// An option as its card draws it: its number, the key that picks it, and its flags.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberedOption {
    pub number: u32,
    /// The digit key that picks it (1–9); later options have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<char>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub recommended: bool,
    pub selected: bool,
    /// The button data that picks it.
    pub data: String,
}

/// A card's options in order, numbered; a resolved card's none.
pub fn options(question: &Question) -> Vec<NumberedOption> {
    if question.resolved {
        return Vec::new();
    }
    question
        .options
        .iter()
        .map(|option| NumberedOption {
            number: option.number,
            key: char::from_digit(option.number, 10).filter(|d| *d != '0'),
            label: option.label.clone(),
            detail: option.detail.clone(),
            recommended: option.recommended,
            selected: option.selected,
            data: option.data.clone(),
        })
        .collect()
}

/// What a digit key does on a card: the button data to send for the option it
/// numbers, and whether that sends the answer (`submits_on_pick`) or only picks.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyAnswer {
    pub data: String,
    pub submits: bool,
}

pub fn answer_for_digit(question: &Question, digit: u32) -> Option<KeyAnswer> {
    options(question)
        .into_iter()
        .find(|option| option.number == digit && option.key.is_some())
        .map(|option| KeyAnswer {
            data: option.data,
            submits: question.submits_on_pick,
        })
}

/// The line an answered question leaves in the chat: "You answered *Question* · Answer".
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    /// "You answered" or "You cancelled".
    pub lead: String,
    /// What was asked and answered, one pair per question.
    pub items: Vec<ReceiptItem>,
    /// As one plain line.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(rename_all = "camelCase")]
pub struct ReceiptItem {
    pub question: String,
    /// The picked options and typed answer, joined; none for a cancelled question.
    pub answer: Option<String>,
}

/// An answer's receipt line, from its `Answered`; a question's title is its
/// header, else its first line.
pub fn receipt(answered: &vendetta_app_wire::Answered) -> Receipt {
    let items: Vec<ReceiptItem> = answered
        .items
        .iter()
        .map(|item| {
            let question = item
                .question
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .or(item.header.as_deref())
                .unwrap_or_default()
                .to_owned();
            let mut picked: Vec<&str> = item.choices.iter().map(String::as_str).collect();
            picked.extend(item.custom.as_deref());
            let answer = (!answered.cancelled && !picked.is_empty()).then(|| picked.join(", "));
            ReceiptItem { question, answer }
        })
        .collect();
    let lead = if answered.cancelled {
        "You cancelled"
    } else {
        "You answered"
    };
    let body: Vec<String> = items
        .iter()
        .map(|item| match &item.answer {
            Some(answer) => format!("{} \u{b7} {answer}", item.question),
            None => item.question.clone(),
        })
        .collect();
    Receipt {
        lead: lead.to_owned(),
        text: format!("{lead} {}", body.join("; ")).trim_end().to_owned(),
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card(value: serde_json::Value) -> Question {
        serde_json::from_value(value).unwrap()
    }

    fn two_options(resolved: bool, submits: bool) -> Question {
        card(json!({
            "review": false, "prompt": "Per key or per IP?", "multi": false, "freeform": false,
            "options": [
                {"number": 1, "label": "Per key", "recommended": true, "selected": false, "data": "q:1:0"},
                {"number": 2, "label": "Per IP", "recommended": false, "selected": false, "data": "q:1:1"}
            ],
            "actions": [], "extras": [], "submits_on_pick": submits, "resolved": resolved
        }))
    }

    #[test]
    fn options_are_numbered_with_their_keys() {
        let options = options(&two_options(false, true));
        assert_eq!(options[0].key, Some('1'));
        assert!(options[0].recommended && !options[1].recommended);
        assert_eq!(
            answer_for_digit(&two_options(false, true), 2),
            Some(KeyAnswer {
                data: "q:1:1".into(),
                submits: true
            })
        );
        assert_eq!(answer_for_digit(&two_options(false, true), 3), None);
        assert!(
            !answer_for_digit(&two_options(false, false), 1)
                .unwrap()
                .submits
        );
        assert!(super::options(&two_options(true, true)).is_empty());
    }

    #[test]
    fn a_receipt_is_one_line() {
        let answered = vendetta_app_wire::Answered {
            cancelled: false,
            items: vec![vendetta_app_wire::AnsweredItem {
                header: Some("Limits".into()),
                question: "Per key or per IP?".into(),
                choices: vec!["Per key".into()],
                custom: None,
                note: None,
            }],
        };
        let line = receipt(&answered);
        assert_eq!(line.text, "You answered Per key or per IP? \u{b7} Per key");
        let cancelled = vendetta_app_wire::Answered {
            cancelled: true,
            ..answered
        };
        assert_eq!(receipt(&cancelled).text, "You cancelled Per key or per IP?");
    }
}
