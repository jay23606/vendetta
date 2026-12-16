//! The lists' web exports where the apps' types differ (`wasm.rs`'s
//! pattern): times as `f64` milliseconds, structures as JSON.
use crate::overview;
use wasm_bindgen::prelude::*;

/// A coming time as the overview words it; offsets are the zone's, in
/// milliseconds east of UTC, at `ms` and at `now`.
#[wasm_bindgen(js_name = overviewWhen)]
pub fn overview_when(ms: f64, now: f64, offset: f64, now_offset: f64) -> String {
    overview::when(ms as i64, now as i64, offset as i64, now_offset as i64)
}

/// When a task of today is due, from its wire `OverviewTask` fields.
#[wasm_bindgen(js_name = overviewTaskDue)]
#[allow(clippy::too_many_arguments)]
pub fn overview_task_due(
    overdue: bool,
    deadline: bool,
    all_day: bool,
    due_ms: Option<f64>,
    now: f64,
    offset: f64,
    now_offset: f64,
) -> String {
    let due = overview::Due {
        overdue,
        deadline,
        all_day,
        due_ms: due_ms.map(|ms| ms as i64),
    };
    overview::task_due(due, now as i64, offset as i64, now_offset as i64)
}
