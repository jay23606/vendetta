//! A chat's current plan as one line of its message box.
use serde::Serialize;
use vendetta_app_wire::{PlanStatus, Progress, ProgressItem};

/// Where the step in hand stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Blocked,
    Pending,
}

/// What it shows: done of total, the step in hand, and how far that is.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBar {
    pub done: u32,
    pub total: u32,
    /// The step in progress, else the first blocked one, else the next; none when the plan is done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// That step's status: `running`, `blocked` or `pending`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_status: Option<StepStatus>,
    /// The step in words, "Plan finished" once there is none.
    pub says: String,
    /// Done over total, 0 to 1.
    pub fraction: f64,
    /// Every step is done.
    pub finished: bool,
    /// A step is blocked.
    pub blocked: bool,
}

/// The bar for a plan; none for one without steps.
pub fn bar(plan: &Progress) -> Option<PlanBar> {
    let summary = &plan.summary;
    if summary.total == 0 {
        return None;
    }
    let finished = summary.done >= summary.total;
    let named = |item: &&ProgressItem| !item.text.trim().is_empty();
    let focus = if finished {
        None
    } else {
        summary
            .now
            .as_ref()
            .filter(named)
            .or_else(|| {
                plan.phases
                    .iter()
                    .flat_map(|phase| &phase.items)
                    .find(|item| item.status == PlanStatus::Blocked && named(item))
            })
            .or(summary.next.as_ref().filter(named))
    };
    let step = focus.map(|item| item.text.trim().to_owned());
    let step_status = focus.and_then(|item| match item.status {
        PlanStatus::Active => Some(StepStatus::Running),
        PlanStatus::Blocked => Some(StepStatus::Blocked),
        PlanStatus::Pending => Some(StepStatus::Pending),
        PlanStatus::Done | PlanStatus::Abandoned => None,
    });
    Some(PlanBar {
        done: summary.done,
        total: summary.total,
        says: step.clone().unwrap_or_else(|| "Plan finished".to_owned()),
        step,
        step_status,
        fraction: f64::from(summary.done.min(summary.total)) / f64::from(summary.total),
        finished,
        blocked: summary.blocked > 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plan(summary: serde_json::Value) -> Progress {
        serde_json::from_value(json!({"id": "p", "rev": 1, "phases": [], "summary": summary}))
            .unwrap()
    }

    #[test]
    fn the_bar_shows_progress_and_the_step_in_hand() {
        let item = |text: &str| json!({"id": "i", "text": text, "status": "active"});
        let bar = bar(&plan(json!({
            "done": 3, "total": 5, "active": 1, "pending": 1, "blocked": 0, "abandoned": 0,
            "now": item("Wire the limiter into AuthLayer"), "next": item("Tests")
        })))
        .unwrap();
        assert_eq!((bar.done, bar.total), (3, 5));
        assert_eq!(bar.step.as_deref(), Some("Wire the limiter into AuthLayer"));
        assert_eq!(bar.says, "Wire the limiter into AuthLayer");
        assert_eq!(bar.fraction, 0.6);
        assert!(!bar.finished);
    }

    #[test]
    fn an_empty_plan_has_no_bar_and_a_finished_one_no_step() {
        let none =
            json!({"done": 0, "total": 0, "active": 0, "pending": 0, "blocked": 0, "abandoned": 0});
        assert!(bar(&plan(none)).is_none());
        let done =
            json!({"done": 2, "total": 2, "active": 0, "pending": 0, "blocked": 0, "abandoned": 0});
        let bar = bar(&plan(done)).unwrap();
        assert!(bar.finished && bar.step.is_none());
        assert_eq!(bar.step_status, None);
        assert_eq!(bar.says, "Plan finished");
    }

    #[test]
    fn a_finished_plan_has_no_step_even_with_a_stale_blocked_item() {
        let mut stale = plan(json!({
            "done": 2, "total": 2, "active": 0, "pending": 0, "blocked": 0, "abandoned": 0,
            "now": {"id": "1", "text": "Old step", "status": "active"}
        }));
        stale.phases = serde_json::from_value(json!([{"name": "p", "items": [
            {"id": "2", "text": "Stuck", "status": "blocked"}
        ]}]))
        .unwrap();
        let bar = bar(&stale).unwrap();
        assert!(bar.finished);
        assert_eq!((bar.step, bar.step_status), (None, None));
    }

    #[test]
    fn a_blank_now_falls_back_to_the_next_candidate() {
        let blank = json!({"id": "1", "text": "  ", "status": "active"});
        let next = json!({"id": "2", "text": "Tests", "status": "pending"});
        let mut blocked = plan(json!({
            "done": 1, "total": 3, "active": 1, "pending": 0, "blocked": 1, "abandoned": 0,
            "now": blank, "next": next
        }));
        blocked.phases = serde_json::from_value(json!([{"name": "p", "items": [
            {"id": "3", "text": "Waiting on review", "status": "blocked"}
        ]}]))
        .unwrap();
        let bar = bar(&blocked).unwrap();
        assert_eq!(bar.step.as_deref(), Some("Waiting on review"));
        assert_eq!(bar.step_status, Some(StepStatus::Blocked));
        let plain = plan(json!({
            "done": 1, "total": 3, "active": 1, "pending": 1, "blocked": 0, "abandoned": 0,
            "now": blank, "next": next
        }));
        let bar = super::bar(&plain).unwrap();
        assert_eq!(bar.step.as_deref(), Some("Tests"));
        assert_eq!(bar.step_status, Some(StepStatus::Pending));
    }
}
