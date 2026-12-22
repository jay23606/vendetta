//! A reply held back for its links shows in a chat that reads again only once
//! its worker reports a change, as the router's do: an agent's of this
//! worker, one's in a sandbox, and one's on another worker of the fleet.

use super::*;
use crate::{control::server::held_events, world::sandbox::Host};
use vendetta_protocol::{Event, Topic};

/// How long the links hold a reply back here (ms).
const HELD: i64 = 500;

/// Shortens what a reply waits for, before any thread starts.
fn begin() {
    timers(&[("LINKS_WAIT", &HELD.to_string())]);
}

/// An agent's chat on one worker.
struct Chat {
    worker: vendetta_protocol_rt::Client,
    agent: Value,
    cursor: Value,
}

impl Chat {
    /// Opens the chat of the agent `is` finds in `worker`'s listing, whose
    /// transcripts are in `home`.
    fn open(
        worker: &crate::world::worker::Worker,
        home: &std::path::Path,
        is: impl Fn(&Value) -> bool,
    ) -> Self {
        // The fixture harness is served once per process, outside any worker's
        // instance: it finds the transcripts through the process's own.
        // SAFETY: this test's process alone, set before any harness reads it.
        unsafe { std::env::set_var("FIXTURE_AGENT_DIR", home) };
        let worker = worker.subscribed(&[Topic::Transcripts]);
        let agent = wait(
            || "the worker lists the agent".into(),
            || {
                worker.call("list_agents", json!({})).unwrap()["agents"]
                    .as_array()?
                    .iter()
                    .find(|agent| agent["session_id"] != "" && is(agent))
                    .cloned()
            },
        );
        let mut chat = Self {
            worker,
            agent,
            cursor: Value::Null,
        };
        assert_eq!(chat.read(), [""; 0]);
        chat
    }

    /// The replies past those it read.
    fn read(&mut self) -> Vec<String> {
        let read = self
            .worker
            .call(
                "read_agent_messages",
                json!({"id": self.agent["id"], "cursor": self.cursor}),
            )
            .unwrap();
        self.cursor = read["cursor"].clone();
        read["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["text"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The next replies: read now, and again after each change reported.
    fn next(&mut self) -> Vec<String> {
        let deadline = Instant::now() + WAIT;
        loop {
            let read = self.read();
            if !read.is_empty() {
                return read;
            }
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.worker.next_event(left).unwrap() {
                    Some(Event::Transcript { process_key })
                        if self.agent["process_key"] == process_key.as_str() =>
                    {
                        break;
                    }
                    Some(_) => {}
                    None => panic!("no change was reported for the reply"),
                }
            }
        }
    }

    /// It shows a reply that `reply` writes for its agent on worker `its`: at
    /// once with no link, and with one once the wait is over.
    fn shows(&mut self, its: &crate::world::worker::Worker, reply: impl Fn(&str)) {
        reply("Done.");
        assert_eq!(self.next(), ["Done."]);
        // Nothing was held back: nothing is reported later.
        assert_eq!(its.run(|| held_events(i64::MAX)), []);
        let now = || chrono::Utc::now().timestamp_millis();
        let (linked, written) = ("See [it](vendetta://conversation/00).", now());
        reply(linked);
        assert_eq!(self.next(), [linked]);
        assert!(now() >= written + HELD, "shown before its wait was over");
    }
}

#[test]
fn a_held_reply_shows_in_its_chat_once_its_wait_is_over() {
    begin();
    let worker = Worker::start("solo", "").0;
    let agent = worker.start_agent(&worker.dir, "solo");
    let home = worker.agents_dir().join("fixture-home");
    let mut chat = Chat::open(&worker, &home, |listed| listed["pid"] == agent.pid);
    chat.shows(&worker, |text| worker.reply(&agent, text));
}

/// Its agent exits while its reply is held back: the next read, by its handle
/// or by its history entry, gives it with nothing to wait for.
#[test]
fn a_reply_still_held_back_as_its_agent_exits_is_given_at_once() {
    timers(&[("LINKS_WAIT", "600000")]);
    let worker = Worker::start("solo", "").0;
    let agent = worker.start_agent(&worker.dir, "solo");
    let home = worker.agents_dir().join("fixture-home");
    let mut chat = Chat::open(&worker, &home, |listed| listed["pid"] == agent.pid);
    let linked = "See [it](vendetta://conversation/00).";
    worker.reply(&agent, linked);
    let before = chat.cursor.clone();
    assert_eq!(chat.read(), [""; 0], "its agent still runs");
    let past_prompt = chat.cursor.clone();
    agent.kill();
    wait(
        || "the agent exits".into(),
        || (!agent.alive_as_started()).then_some(()),
    );
    assert_eq!(chat.read(), [linked]);
    // As a chat that opens again after the exit reads it.
    let entry = wait(
        || "the history lists the exit".into(),
        || {
            chat.worker.call("list_history", json!({})).unwrap()["entries"]
                .as_array()?
                .iter()
                .find(|entry| {
                    entry["process_key"] == chat.agent["process_key"] && entry["exited"] == true
                })
                .cloned()
        },
    );
    for cursor in [before, past_prompt] {
        chat.agent = entry.clone();
        chat.cursor = cursor;
        assert_eq!(chat.read(), [linked]);
    }
}

#[test]
fn a_held_reply_shows_on_another_worker_of_the_fleet() {
    begin();
    let coordinator = Coordinator::start("");
    let (a, b) = (Worker::start("a", ""), Worker::start("b", ""));
    a.join(&coordinator, "a");
    let id = b.join(&coordinator, "b");
    let agent = b.0.start_agent(&b.0.dir, "there");
    let home = b.0.agents_dir().join("fixture-home");
    let mut chat = Chat::open(&a.0, &home, |listed| listed["worker"]["id"] == id.as_str());
    chat.shows(&b.0, |text| b.0.reply(&agent, text));
}

#[test]
fn a_held_reply_of_a_sandboxs_agent_shows_on_its_host() {
    begin();
    let host = Host::start("host", &["box"], "");
    host.create("box");
    let cwd = &host.repos["box"];
    host.worker
        .call(
            "create_agent",
            json!({"project": "box", "provider": "fixture", "cwd": cwd}),
        )
        .unwrap();
    let home = host.home("box").join(".local/state/world/fixture-home");
    let mut chat = Chat::open(&host.worker, &home, |listed| {
        listed["sandbox"]["name"] == "box" && listed["state"] == "idle"
    });
    let inside = host.inside("box");
    let agent = inside.agent_at(chat.agent["sandbox"]["pid"].as_u64().unwrap() as u32);
    chat.shows(&inside, |text| {
        crate::world::worker::Worker::reply_in(&home.join("sessions/fixture"), &agent, text);
    });
}
