//! Which agent a chat is of. One session can run in several places (a host
//! and its sandboxes, two workers), each with its own chat and agent, and all
//! share the hash links name them by. So a chat is matched by its `fleet_key`,
//! which only its own place has; the links' hash names one without it.
use std::collections::HashMap;
use vendetta_kit::models::Topic;

/// What the app names a chat's agent by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChatName {
    pub conversation: Option<String>,
    pub fleet_key: Option<String>,
}

impl ChatName {
    pub(crate) fn of(topic: &Topic) -> Self {
        Self {
            conversation: topic.conversation.clone(),
            fleet_key: topic.fleet_key.clone(),
        }
    }
}

/// The hashes an agent's chat can have, by its conversation key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeyNames {
    /// Its key's as the fleet sees it and as this worker does.
    exact: Vec<String>,
    /// The one links name it by, which its copies elsewhere share.
    link: String,
}

impl KeyNames {
    /// `own_worker` is this worker's id in its fleet, which wraps its own keys there.
    pub(crate) fn of(key: &str, own_worker: Option<&str>) -> Self {
        use vendetta_protocol::reference::{conversation_hash, key_hash};
        let fleet = own_worker
            .filter(|_| vendetta_protocol::worker_identity(key).is_none())
            .and_then(|own| vendetta_protocol::worker_key(own, key));
        Self {
            exact: fleet
                .iter()
                .map(|key| key_hash(key))
                .chain([key_hash(key)])
                .collect(),
            link: conversation_hash(key),
        }
    }

    /// Whether `chat` is this very agent's, never a copy's elsewhere.
    pub(crate) fn is(&self, chat: &ChatName) -> bool {
        match &chat.fleet_key {
            Some(key) => self.exact.contains(key),
            None => chat.conversation.as_ref() == Some(&self.link),
        }
    }

    pub(crate) fn is_topic(&self, topic: &Topic) -> bool {
        self.is(&ChatName::of(topic))
    }
}

/// Something kept for each chat, found by its agent as [`KeyNames::is`] does.
#[derive(Clone, Debug)]
pub(crate) struct ByChat<T> {
    exact: HashMap<String, T>,
    link: HashMap<String, T>,
}

impl<T> Default for ByChat<T> {
    fn default() -> Self {
        Self {
            exact: HashMap::new(),
            link: HashMap::new(),
        }
    }
}

impl<T> ByChat<T> {
    pub(crate) fn insert(&mut self, chat: ChatName, value: T) {
        if let Some(key) = chat.fleet_key {
            self.exact.insert(key, value);
        } else if let Some(hash) = chat.conversation {
            self.link.insert(hash, value);
        }
    }

    pub(crate) fn get(&self, names: &KeyNames) -> Option<&T> {
        names
            .exact
            .iter()
            .find_map(|key| self.exact.get(key))
            .or_else(|| self.link.get(&names.link))
    }
}
