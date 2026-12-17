//! A chat's Stop control as both apps show it: Stop; once a Stop has not
//! ended the agent, Stopping with how long it has been; past
//! [`FORCE_STOP_AFTER_MS`], Force stop, which ends that run (`agents
//! force_stop`).
use serde::Serialize;
pub use vendetta_app_wire::FORCE_STOP_AFTER_MS;

/// What a chat's Stop control shows and does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitStopControl {
    /// `stop`, `stopping`, or `force_stop`.
    pub phase: String,
    /// "Stop", "Stopping 0:07", or "Force stop".
    pub label: String,
    /// The `agents` action it sends: `stop` or `force_stop`; none while stopping.
    pub action: Option<String>,
    /// Shown as destructive: Force stop.
    pub destructive: bool,
    /// Until the label next changes, while stopping: draw it again then.
    pub redraw_in_ms: Option<i64>,
}

/// The Stop control's shapes, for an app to fill as its clock ticks: Stop;
/// Stopping, its label a template (`{m}` whole minutes, `{ss}` the seconds
/// past them, two digits); and Force stop from `force_after_ms` on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitStopShapes {
    pub stop: KitStopControl,
    pub stopping: KitStopControl,
    pub force: KitStopControl,
    pub force_after_ms: i64,
}

pub fn stop_shapes() -> KitStopShapes {
    let control = |phase: &str, label: &str, action: Option<&str>, destructive| KitStopControl {
        phase: phase.to_owned(),
        label: label.to_owned(),
        action: action.map(str::to_owned),
        destructive,
        redraw_in_ms: None,
    };
    KitStopShapes {
        stop: control("stop", "Stop", Some("stop"), false),
        stopping: control("stopping", "Stopping {m}:{ss}", None, false),
        force: control("force_stop", "Force stop", Some("force_stop"), true),
        force_after_ms: FORCE_STOP_AFTER_MS,
    }
}

/// The control for a chat whose `stopping_ms` is as given, at `now_ms`.
pub fn stop_control(stopping_ms: Option<i64>, now_ms: i64) -> KitStopControl {
    let shapes = stop_shapes();
    let Some(since) = stopping_ms else {
        return shapes.stop;
    };
    let elapsed = (now_ms - since).max(0);
    if elapsed >= shapes.force_after_ms {
        return shapes.force;
    }
    let seconds = elapsed / 1000;
    let mut stopping = shapes.stopping;
    stopping.label = stopping
        .label
        .replace("{m}", &(seconds / 60).to_string())
        .replace("{ss}", &format!("{:02}", seconds % 60));
    stopping.redraw_in_ms = Some(1000 - elapsed % 1000);
    stopping
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_then_stopping_with_its_time_then_force_stop() {
        let stop = stop_control(None, 5_000);
        assert_eq!((stop.phase.as_str(), stop.label.as_str()), ("stop", "Stop"));
        assert_eq!(stop.action.as_deref(), Some("stop"));
        let stopping = stop_control(Some(1_000), 8_400);
        assert_eq!(stopping.label, "Stopping 0:07");
        assert_eq!(stopping.action, None);
        assert_eq!(stopping.redraw_in_ms, Some(600));
        // A clock behind the worker's reads no time passed.
        assert_eq!(stop_control(Some(9_000), 8_000).label, "Stopping 0:00");
        let force = stop_control(Some(1_000), 1_000 + FORCE_STOP_AFTER_MS);
        assert_eq!(force.label, "Force stop");
        assert_eq!(force.action.as_deref(), Some("force_stop"));
        assert!(force.destructive && force.redraw_in_ms.is_none());
    }
}
