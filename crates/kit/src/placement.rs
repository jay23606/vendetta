//! What placement rules deny a harness on a place, from `agents options`'
//! `placement` (docs/app-protocol.md, "Options"), as every app grays it, and
//! which of a project's places a chat runs on (`fixtures/kit/placement.json`).

use serde::Deserialize;
use vendetta_app_wire::{LaunchOptions, PlaceKind, ProjectPlace};

use crate::launch::HOST;

/// Where a chat's agent runs, as its topic says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitChatPlace {
    /// Its worker's id and name; none where the app's server names none.
    #[serde(default)]
    pub worker: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Its worker is the one the app talks to.
    #[serde(default)]
    pub own: bool,
    /// Its sandbox, by its own name.
    #[serde(default)]
    pub sandbox: Option<String>,
}

/// The one of a project's `places` a chat at `chat` runs on, by the name
/// `create` takes; none when the project has no place there.
pub fn place_of_chat(places: &[ProjectPlace], chat: &KitChatPlace) -> Option<String> {
    let own = chat.own || chat.worker.is_none();
    let on_worker = |named: &str| {
        (own && named == HOST)
            || chat.worker.as_deref() == Some(named)
            || chat.name.as_deref() == Some(named)
    };
    places
        .iter()
        .find(|place| {
            let sandbox = place.kind == Some(PlaceKind::Sandbox);
            match chat.sandbox.as_deref().filter(|name| !name.is_empty()) {
                None => !sandbox && on_worker(&place.place),
                Some(name) => {
                    sandbox
                        && place.place.rsplit('/').next() == Some(name)
                        && place.on.as_deref().map_or(own, on_worker)
                }
            }
        })
        .map(|place| place.place.clone())
}

/// Why placement rules keep `provider` off `place`; none where it may start.
pub fn denied(options: &LaunchOptions, place: &str, provider: &str) -> Option<String> {
    crate::logins::verdict_of(options, place, provider)?
        .reason
        .clone()
}
