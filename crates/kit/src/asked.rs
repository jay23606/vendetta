//! What a resolved question's card says of what was asked: each question as
//! last shown, with the owner's typed replies while it showed, and each one's
//! title, for both apps' resolved and answered cards.
use crate::models::{Message, Sender};
use crate::rows::QuestionThread;
use vendetta_app_wire as wire;

/// One question as it was last shown, and the owner's replies made while it showed.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked<'a> {
    pub question: &'a wire::Question,
    pub replies: Vec<&'a Message>,
}

/// Which page a card is: a numbered question's step, an unnumbered one's
/// prompt, or the review.
#[derive(PartialEq)]
enum Page<'a> {
    Step(u32),
    Prompt(&'a str),
    Review,
}

fn page(card: &wire::Question) -> Page<'_> {
    match (card.review, card.step) {
        (true, _) => Page::Review,
        (false, Some(step)) => Page::Step(step),
        (false, None) => Page::Prompt(&card.prompt),
    }
}

/// A question's title: its header, or else its first line; a card's prompt
/// is its header and question, a line apart.
pub fn title(card: &wire::Question) -> String {
    card.prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

impl QuestionThread {
    /// Each question as last shown, in order: the newest page of each step,
    /// else every unnumbered question, else (review pages alone) the last
    /// page. Replies go with the page that showed last before them; those on
    /// the review page, with the last question.
    pub fn asked(&self) -> Vec<Asked<'_>> {
        let cards: Vec<&wire::Question> =
            self.menus().filter_map(|m| m.question.as_ref()).collect();
        let mut numbered: Vec<&wire::Question> = Vec::new();
        for card in cards.iter().filter(|c| !c.review && c.step.is_some()) {
            numbered.retain(|c| c.step != card.step);
            numbered.push(card);
        }
        numbered.sort_by_key(|c| c.step);
        let questions: Vec<&wire::Question> = if !numbered.is_empty() {
            numbered
        } else if cards.iter().any(|c| !c.review) {
            cards.iter().copied().filter(|c| !c.review).collect()
        } else {
            cards.last().copied().into_iter().collect()
        };
        let mut asked: Vec<Asked> = questions
            .into_iter()
            .map(|question| Asked {
                question,
                replies: Vec::new(),
            })
            .collect();
        let mut showing: Option<Page> = None;
        for message in &self.run {
            if let Some(card) = message.question.as_ref() {
                showing = Some(page(card));
            } else if message.from == Sender::Owner
                && let Some(showing) = &showing
            {
                let own = asked.iter().rposition(|a| page(a.question) == *showing);
                let to = own.or_else(|| {
                    (*showing == Page::Review)
                        .then(|| asked.len().checked_sub(1))
                        .flatten()
                });
                if let Some(to) = to {
                    asked[to].replies.push(message);
                }
            }
        }
        asked
    }

    /// What each question asked, as one line each.
    pub fn titles(&self) -> Vec<String> {
        self.asked()
            .iter()
            .map(|a| title(a.question))
            .filter(|t| !t.is_empty())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::Ending;
    use serde_json::json;

    fn menu(id: &str, step: Option<u32>, review: bool, prompt: &str) -> Message {
        let mut value = json!({
            "id": id, "topic": "t", "from": "agent", "ts": 0, "kind": "text", "text": prompt,
            "format": "question",
            "question": {"step": step, "steps": 2, "review": review, "prompt": prompt, "multi": false,
                         "freeform": true, "options": [], "actions": [], "extras": [],
                         "submits_on_pick": false, "resolved": true}
        });
        crate::chat::strip_nulls(&mut value);
        Message::from_json(value).unwrap()
    }

    fn reply(id: &str, text: &str) -> Message {
        Message::from_json(
            json!({"id": id, "topic": "t", "from": "owner", "ts": 0, "kind": "text",
                                  "text": text, "format": "plain"}),
        )
        .unwrap()
    }

    fn thread(run: Vec<Message>) -> QuestionThread {
        QuestionThread {
            id: run[0].id.clone(),
            run,
            ending: Ending::Answered,
            receipt: None,
        }
    }

    fn shown(thread: &QuestionThread) -> Vec<(String, Vec<String>)> {
        thread
            .asked()
            .iter()
            .map(|a| {
                (
                    a.question.prompt.clone(),
                    a.replies.iter().map(|r| r.text.clone()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn each_step_shows_as_last_asked_with_its_replies() {
        let thread = thread(vec![
            menu("1", Some(1), false, "Target\nWhich one?"),
            reply("2", "staging, but ask"),
            menu("3", Some(2), false, "\n  Date \nWhen?"),
            menu("4", Some(1), false, "Target\nWhich one, again?"),
            reply("5", "prod"),
            menu("6", None, true, "Review"),
            reply("7", "looks good"),
        ]);
        assert_eq!(
            shown(&thread),
            vec![
                (
                    "Target\nWhich one, again?".to_owned(),
                    vec!["staging, but ask".to_owned(), "prod".to_owned()]
                ),
                ("\n  Date \nWhen?".to_owned(), vec!["looks good".to_owned()]),
            ]
        );
        assert_eq!(thread.titles(), vec!["Target", "Date"]);
    }

    #[test]
    fn unnumbered_questions_show_each_and_a_review_alone_shows_itself() {
        let unnumbered = thread(vec![
            menu("1", None, false, "A"),
            menu("2", None, false, "B"),
        ]);
        assert_eq!(unnumbered.titles(), vec!["A", "B"]);
        let review = thread(vec![
            menu("1", None, true, "Review answers"),
            reply("2", "ok"),
        ]);
        assert_eq!(
            shown(&review),
            vec![("Review answers".to_owned(), vec!["ok".to_owned()])]
        );
    }

    #[test]
    fn a_resolved_question_names_its_first_lines_and_counts_its_steps() {
        let thread = thread(vec![
            menu("1", Some(1), false, "\nPick a colour\nmore"),
            reply("2", "teal"),
            menu("3", Some(2), false, "Pick a size"),
            menu("4", None, true, "Review"),
            reply("5", "looks good"),
        ]);
        assert_eq!(thread.titles(), vec!["Pick a colour", "Pick a size"]);
        assert_eq!(
            shown(&thread),
            vec![
                ("\nPick a colour\nmore".to_owned(), vec!["teal".to_owned()]),
                ("Pick a size".to_owned(), vec!["looks good".to_owned()]),
            ]
        );
    }
}
