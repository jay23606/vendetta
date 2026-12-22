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
    /// Its own place's: as the app names it once it has read this worker's id,
    /// or that it has none, and before.
    exact: [String; 2],
    /// The one links name it by, which its copies elsewhere share.
    link: String,
}

impl KeyNames {
    /// `own_worker` is this worker's id in its fleet, while it has one.
    pub(crate) fn of(key: &str, own_worker: Option<&str>) -> Self {
        use vendetta_protocol::reference::{conversation_hash, place_hash};
        Self {
            exact: [place_hash(key, own_worker), place_hash(key, None)],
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

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_protocol::reference::{conversation_hash, place_hash};

    /// The app names a chat by its worker's id as it reads it; a chooser started
    /// after each change reads the same, and one still open the id before.
    #[test]
    fn an_agent_keeps_its_own_chat_as_its_worker_joins_leaves_and_joins_again() {
        let key = vendetta_protocol::serialized_key("conversation", &["claude", "s"]);
        let boxed = vendetta_protocol::sandbox_key("shop", &key).unwrap();
        let away = vendetta_protocol::worker_key("55e5406ca6170074", &key).unwrap();
        let chat = |key: &str, joined| ChatName {
            conversation: Some(conversation_hash(key)),
            fleet_key: Some(place_hash(key, joined)),
        };
        let (first, again) = (Some("90f3161ee73892d5"), Some("0f1e2d3c4b5a6978"));
        for (app, chooser) in [
            (None, None),
            (first, first),
            (None, first),
            (None, None),
            (again, again),
        ] {
            for of in [&key, &boxed, &away] {
                let mut by = ByChat::default();
                for agent in [&key, &boxed, &away] {
                    let is = KeyNames::of(agent, chooser).is(&chat(of, app));
                    assert_eq!(is, agent == of, "{app:?} {chooser:?} {agent} {of}");
                    by.insert(chat(agent, app), agent.clone());
                }
                let found = by.get(&KeyNames::of(of, chooser));
                assert_eq!(found, Some(of), "{app:?} {chooser:?}");
            }
        }
    }
}
