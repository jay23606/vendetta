//! The lists' iOS exports where the apps' types differ (`ffi.rs`'s
//! pattern): times as `i64` milliseconds, structures as records.
use crate::overview;

/// A coming time as the overview words it; offsets are the zone's, in
/// milliseconds east of UTC, at `ms` and at `now_ms`.
#[uniffi::export]
pub fn overview_when(ms: i64, now_ms: i64, offset_ms: i64, now_offset_ms: i64) -> String {
    overview::when(ms, now_ms, offset_ms, now_offset_ms)
}

/// When a task of today is due, from its wire `OverviewTask` fields.
#[uniffi::export]
pub fn overview_task_due(
    overdue: bool,
    deadline: bool,
    all_day: bool,
    due_ms: Option<i64>,
    now_ms: i64,
    offset_ms: i64,
    now_offset_ms: i64,
) -> String {
    overview::task_due(
        overview::Due {
            overdue,
            deadline,
            all_day,
            due_ms,
        },
        now_ms,
        offset_ms,
        now_offset_ms,
    )
}
