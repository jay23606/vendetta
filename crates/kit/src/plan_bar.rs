//! The pinned plan above the composer: a chat's current plan as one bar.
use serde::Serialize;
use vendetta_app_wire::{PlanStatus, Progress};

/// Where the step in hand stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Blocked,
    Pending,
}

/// What the bar shows: done of total, the step in hand, and the bar's fill.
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
    let focus = summary
        .now
        .as_ref()
        .or_else(|| {
            plan.phases
                .iter()
                .flat_map(|phase| &phase.items)
                .find(|item| item.status == PlanStatus::Blocked)
        })
        .or(summary.next.as_ref())
        .filter(|item| !item.text.trim().is_empty());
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
        step,
        step_status,
        fraction: f64::from(summary.done.min(summary.total)) / f64::from(summary.total),
        finished: summary.done >= summary.total,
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
    }
}
