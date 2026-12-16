//! The lists' iOS exports where the apps' types differ (`ffi.rs`'s
//! pattern): times as `i64` milliseconds, structures as records.
use crate::chat::Pinned;
use crate::ffi_chat::{ChatEngine, KitChatList, KitPinned};
use crate::tree::KitBand;
use crate::{list_view, overview, pins};
use vendetta_app_wire as wire;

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

/// What the list view reads of a chat (`list_view::ViewChat`).
#[derive(uniffi::Record)]
pub struct KitViewChat {
    pub topic: String,
    pub title: String,
    /// Where it runs (`place::full`), empty when unnamed.
    pub place: String,
    /// Its project's name, as its section is titled.
    pub project: String,
    pub group: Option<String>,
    pub exited: bool,
    /// A new agent's start, or a resume this device asked for.
    pub starting: bool,
    pub muted: bool,
    pub unread: u32,
}

/// How a view shows the list (`list_view::ViewOptions`).
#[derive(uniffi::Record)]
pub struct KitViewOptions {
    pub query: String,
    pub exited: bool,
    /// Only these sections, by ID, as a project's page shows its own.
    pub sections: Option<Vec<String>>,
    pub once: bool,
    pub drop_empty: bool,
}

/// The list as a view shows it: hidden chats, a project's section, a
/// search, and each chat once, as the kit decides them.
#[uniffi::export]
pub fn list_view(
    list: KitChatList,
    chats: Vec<KitViewChat>,
    options: KitViewOptions,
) -> KitChatList {
    let viewed: Vec<list_view::ViewChat> = chats
        .iter()
        .map(|c| list_view::ViewChat {
            topic: &c.topic,
            title: &c.title,
            place: &c.place,
            project: &c.project,
            group: c.group.as_deref(),
            exited: c.exited,
            starting: c.starting,
            muted: c.muted,
            unread: c.unread as usize,
        })
        .collect();
    let ids: Option<Vec<&str>> = options
        .sections
        .as_ref()
        .map(|s| s.iter().map(String::as_str).collect());
    let view = list_view::ViewOptions {
        query: &options.query,
        exited: options.exited,
        sections: ids.as_deref(),
        once: options.once,
        drop_empty: options.drop_empty,
    };
    KitChatList::from(&list_view::view(
        &wire::ChatList::from(&list),
        &viewed,
        &view,
    ))
}

/// The pins after pinning or unpinning an agent, as the server makes them.
#[uniffi::export]
pub fn pins_with_agent(pins: KitPinned, topic: String, pinned: bool) -> KitPinned {
    kit_pins(pins::with_pin(
        &held(pins),
        &pins::PinChange::Agent {
            topic: &topic,
            pinned,
        },
    ))
}

/// The pins after pinning, moving, or unpinning a project, as the server makes them.
#[uniffi::export]
pub fn pins_with_project(
    pins: KitPinned,
    project: String,
    pinned: bool,
    before: Option<String>,
) -> KitPinned {
    let change = pins::PinChange::Project {
        project: &project,
        pinned,
        before: before.as_deref(),
    };
    kit_pins(pins::with_pin(&held(pins), &change))
}

fn held(pins: KitPinned) -> Pinned {
    Pinned {
        agents: pins.agents,
        projects: pins.projects,
    }
}

fn kit_pins(pins: Pinned) -> KitPinned {
    KitPinned {
        agents: pins.agents,
        projects: pins.projects,
    }
}

/// The list as a pin or unpin of `topic` shows it before the server's comes back.
#[uniffi::export]
pub fn list_pin_moved(
    list: KitChatList,
    topic: String,
    pinned: bool,
    band: KitBand,
) -> KitChatList {
    let band = match band {
        KitBand::Pinned => wire::ListBand::Pinned,
        KitBand::Declared => wire::ListBand::Declared,
        KitBand::Live => wire::ListBand::Live,
        KitBand::Exited => wire::ListBand::Exited,
    };
    KitChatList::from(&pins::pin_moved(
        &wire::ChatList::from(&list),
        &topic,
        pinned,
        band,
    ))
}

/// A chat's unread count.
#[derive(uniffi::Record)]
pub struct KitUnread {
    pub topic: String,
    pub count: u32,
}

/// A message a search found.
#[derive(uniffi::Record)]
pub struct KitSearchHit {
    pub topic: Option<String>,
    pub id: String,
    /// Its text around the query, plain, as the list previews it.
    pub snippet: String,
}

#[uniffi::export]
impl ChatEngine {
    /// A chat's unread messages, as the badge counts them.
    pub fn unread(&self, topic: Option<String>) -> u32 {
        self.with(|chat| chat.unread(topic.as_deref()) as u32)
    }

    /// The marker that marks a chat read, when its newest agent message is past the current one.
    pub fn unread_upto(&self, topic: Option<String>) -> Option<u64> {
        self.with(|chat| chat.unread_upto(topic.as_deref()))
    }

    /// Every chat's unread count, those with any, in one call.
    pub fn unread_counts(&self) -> Vec<KitUnread> {
        self.with(|chat| {
            chat.unread_counts()
                .into_iter()
                .map(|(topic, count)| KitUnread {
                    topic,
                    count: count as u32,
                })
                .collect()
        })
    }

    /// Unread across the chats that notify.
    pub fn total_unread(&self) -> u32 {
        self.with(|chat| chat.total_unread() as u32)
    }

    /// The chats Mark as Read would mark: of `among`, or every chat.
    pub fn markable(&self, among: Option<Vec<String>>) -> Vec<String> {
        let ids: Option<Vec<&str>> = among
            .as_ref()
            .map(|a| a.iter().map(String::as_str).collect());
        self.with(|chat| chat.markable(ids.as_deref()))
    }

    /// Messages a search finds, ranked: with `scoped`, only `topic`'s chat
    /// (none: the root chat).
    pub fn search_messages(
        &self,
        query: String,
        scoped: bool,
        topic: Option<String>,
        limit: u32,
    ) -> Vec<KitSearchHit> {
        let scope = scoped.then_some(topic.as_deref());
        self.with(|chat| {
            chat.search(&query, scope, limit as usize)
                .into_iter()
                .map(|h| KitSearchHit {
                    topic: h.topic,
                    id: h.id,
                    snippet: h.snippet,
                })
                .collect()
        })
    }
}
