//! Where a tapped push leads among the chats listed, and which shown notices
//! a read or an answer makes stale. As the iOS app did it.
use crate::models::Topic;
use serde::Serialize;
use std::collections::BTreeMap;

/// Where a push leads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum PushOpen {
    /// Open this chat; none is the root chat.
    Open { topic: Option<String> },
    /// The chat is not listed here yet.
    Wait,
}

/// The chat a push names. Each endpoint of a coordinator's fleet numbers its
/// chats itself and the coordinator pushes for the whole fleet, so `topic` may
/// be another endpoint's ID: its `fleet_key`, the same on every endpoint,
/// finds the chat first.
pub fn resolve<'a, I>(topic: Option<&str>, fleet_key: Option<&str>, topics: I) -> PushOpen
where
    I: IntoIterator<Item = (&'a str, Option<&'a str>)> + Clone,
{
    if topic.is_none() && fleet_key.is_none() {
        return PushOpen::Open { topic: None };
    }
    let open = |id: &str| PushOpen::Open {
        topic: Some(id.to_owned()),
    };
    if let Some(key) = fleet_key
        && let Some((id, _)) = topics.clone().into_iter().find(|(_, k)| *k == Some(key))
    {
        return open(id);
    }
    match topic.and_then(|wanted| topics.into_iter().find(|(id, _)| *id == wanted)) {
        // The same ID names another conversation when its key differs.
        Some((id, key)) if fleet_key.is_none() || key.is_none() => open(id),
        _ => PushOpen::Wait,
    }
}

/// [`resolve`] among an engine's chats.
pub fn resolve_in(
    topic: Option<&str>,
    fleet_key: Option<&str>,
    topics: &BTreeMap<String, Topic>,
) -> PushOpen {
    resolve(
        topic,
        fleet_key,
        topics
            .values()
            .map(|t| (t.id.as_str(), t.fleet_key.as_deref())),
    )
}

/// Whether a shown notice (its chat and message) is one a clear removes: a
/// chat's notices up to `upto`, or the one for `message`. A notice that names
/// no message, or none a number, is the chat's older kind: it goes with the chat.
pub fn cleared(
    topic: Option<&str>,
    message: Option<&str>,
    clear_topic: Option<&str>,
    upto: Option<&str>,
    clear_message: Option<&str>,
) -> bool {
    if topic != clear_topic {
        return false;
    }
    if let Some(wanted) = clear_message {
        return message == Some(wanted);
    }
    let Some(upto) = upto.and_then(|u| u.parse::<u64>().ok()) else {
        return false;
    };
    message
        .and_then(|m| m.parse::<u64>().ok())
        .is_none_or(|m| m <= upto)
}
