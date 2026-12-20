//! What Snooze offers: 1 hour, tonight, tomorrow, and a time of the owner's
//! choosing, which each app asks for with its own picker. The kit has no
//! time-zone database, so the app passes its UTC offset now.
use serde::Serialize;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// Tonight is 8 pm, offered until 6 pm.
const TONIGHT_HOUR: i64 = 20;
const TONIGHT_LAST_HOUR: i64 = 18;
/// Tomorrow is 8 am.
const MORNING_HOUR: i64 = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// `hour`, `tonight`, `tomorrow`, or `custom`.
    pub id: &'static str,
    pub title: String,
    /// When it comes back; none for `custom`, which the app asks for.
    pub until_ms: Option<i64>,
}

/// The choices at `now_ms`, for an owner whose clock is `offset_min` minutes
/// from UTC. Tonight is left out from 6 pm on.
pub fn choices(now_ms: i64, offset_min: i32) -> Vec<Choice> {
    let offset = i64::from(offset_min) * 60_000;
    let local = now_ms + offset;
    let today = local.div_euclid(DAY_MS) * DAY_MS;
    let at = |day_start: i64, hour: i64| day_start + hour * HOUR_MS - offset;
    let mut out = vec![Choice {
        id: "hour",
        title: "In 1 hour".into(),
        until_ms: Some(now_ms + HOUR_MS),
    }];
    if local - today < TONIGHT_LAST_HOUR * HOUR_MS {
        out.push(Choice {
            id: "tonight",
            title: "Tonight".into(),
            until_ms: Some(at(today, TONIGHT_HOUR)),
        });
    }
    out.push(Choice {
        id: "tomorrow",
        title: "Tomorrow morning".into(),
        until_ms: Some(at(today + DAY_MS, MORNING_HOUR)),
    });
    out.push(Choice {
        id: "custom",
        title: "Pick a time…".into(),
        until_ms: None,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_follow_the_owners_clock() {
        // 2026-12-19 10:00 UTC, an owner two hours ahead: 12:00 local.
        let now = 1_797_674_400_000;
        let ids = |c: &[Choice]| c.iter().map(|c| c.id).collect::<Vec<_>>();
        let list = choices(now, 120);
        assert_eq!(ids(&list), ["hour", "tonight", "tomorrow", "custom"]);
        assert_eq!(list[0].until_ms, Some(now + HOUR_MS));
        // 20:00 local is 18:00 UTC; 08:00 tomorrow local is 06:00 UTC the next day.
        assert_eq!(list[1].until_ms, Some(now + 8 * HOUR_MS));
        assert_eq!(list[2].until_ms, Some(now + 20 * HOUR_MS));
        assert_eq!(list[3].until_ms, None);
        // 19:00 local: tonight is gone.
        let late = choices(now + 7 * HOUR_MS, 120);
        assert_eq!(ids(&late), ["hour", "tomorrow", "custom"]);
        assert_eq!(late[1].until_ms, Some(now + 20 * HOUR_MS));
    }
}
