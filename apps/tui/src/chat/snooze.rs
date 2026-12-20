//! Snooze's picker (Alt+. on a chat): the kit's choices, and a time typed for
//! "Pick a time…".
use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeZone, Utc};
use vendetta_kit::snooze::{self, Choice};

/// The open picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snooze {
    pub topic: String,
    pub choices: Vec<Choice>,
    pub at: usize,
    /// While a time is typed: what is typed so far.
    pub typed: Option<String>,
}

/// What a key in the picker decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Picked {
    Stay,
    /// Wake the chat at this time.
    Until(i64),
    /// A typed time that is not one.
    Refused(String),
}

/// The owner's minutes east of UTC now.
pub(crate) fn local_offset_min() -> i32 {
    Local::now().offset().fix().local_minus_utc() / 60
}

impl Snooze {
    pub fn new(topic: &str, now_ms: i64, offset_min: i32) -> Self {
        Snooze {
            topic: topic.to_owned(),
            choices: snooze::choices(now_ms, offset_min),
            at: 0,
            typed: None,
        }
    }

    pub fn key(&mut self, key: crossterm::event::KeyEvent, now_ms: i64, offset_min: i32) -> Picked {
        use crossterm::event::{KeyCode, KeyModifiers};
        if let Some(typed) = self.typed.as_mut() {
            return match key.code {
                KeyCode::Enter => match parse_when(typed, now_ms, offset_min) {
                    Some(until) => Picked::Until(until),
                    None => Picked::Refused(
                        "Type a time as 18:30 or 2026-12-24 09:00, ahead of now.".into(),
                    ),
                },
                KeyCode::Backspace => {
                    typed.pop();
                    Picked::Stay
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    typed.clear();
                    Picked::Stay
                }
                KeyCode::Char(c) if crate::keys::plain(&key) => {
                    typed.push(c);
                    Picked::Stay
                }
                _ => Picked::Stay,
            };
        }
        let last = self.choices.len().saturating_sub(1);
        let index = match key.code {
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                self.at = (self.at + 1).min(last);
                return Picked::Stay;
            }
            KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                self.at = self.at.saturating_sub(1);
                return Picked::Stay;
            }
            KeyCode::Home => {
                self.at = 0;
                return Picked::Stay;
            }
            KeyCode::End => {
                self.at = last;
                return Picked::Stay;
            }
            KeyCode::Enter => self.at,
            KeyCode::Char(c) if crate::keys::plain(&key) => match c.to_digit(10) {
                Some(d) if (1..=self.choices.len()).contains(&(d as usize)) => d as usize - 1,
                _ => return Picked::Stay,
            },
            _ => return Picked::Stay,
        };
        self.at = index;
        match self.choices[index].until_ms {
            Some(until) => Picked::Until(until),
            None => {
                self.typed = Some(String::new());
                Picked::Stay
            }
        }
    }

    /// The picker's words.
    pub fn body(&self) -> String {
        let mut out = String::new();
        if let Some(typed) = &self.typed {
            out.push_str(&format!(
                "{typed}▏\n\n18:30 for today (tomorrow once past), or 2026-12-24 09:00.\n\nEnter snooze · Esc cancel"
            ));
            return out;
        }
        for (i, choice) in self.choices.iter().enumerate() {
            out.push_str(&format!(
                "{} {}. {}\n",
                if i == self.at { "›" } else { " " },
                i + 1,
                choice.title
            ));
        }
        out.push_str("\n1-9 or Enter snooze · Esc cancel");
        out
    }
}

/// A typed time in the owner's clock: `HH:MM` (today, else tomorrow) or
/// `YYYY-MM-DD HH:MM`; none unless it is ahead of `now_ms`.
pub(crate) fn parse_when(text: &str, now_ms: i64, offset_min: i32) -> Option<i64> {
    let text = text.trim();
    let offset = i64::from(offset_min) * 60_000;
    let local_now = Utc
        .timestamp_millis_opt(now_ms + offset)
        .single()?
        .naive_utc();
    let local: NaiveDateTime =
        if let Ok(full) = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M") {
            full
        } else {
            let time = NaiveTime::parse_from_str(text, "%H:%M").ok()?;
            let today: NaiveDate = local_now.date();
            let at = today.and_time(time);
            if at > local_now {
                at
            } else {
                at + chrono::Duration::days(1)
            }
        };
    let until = local.and_utc().timestamp_millis() - offset;
    (until > now_ms).then_some(until)
}

#[cfg(test)]
mod tests {
    use super::*;
    // 2026-12-19 10:00 UTC; an owner two hours ahead reads 12:00.
    const NOW: i64 = 1_797_674_400_000;

    #[test]
    fn a_typed_time_is_the_owners_clock_and_ahead() {
        let hour = 3_600_000;
        assert_eq!(
            parse_when("18:30", NOW, 120),
            Some(NOW + 6 * hour + hour / 2)
        );
        // Past today: tomorrow.
        assert_eq!(parse_when("08:00", NOW, 120), Some(NOW + 20 * hour));
        assert_eq!(
            parse_when("2026-12-24 09:00", NOW, 120),
            Some(NOW + 5 * 24 * hour - 3 * hour)
        );
        assert_eq!(parse_when("2026-12-18 09:00", NOW, 120), None);
        assert_eq!(parse_when("soon", NOW, 120), None);
    }
}
