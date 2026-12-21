//! A link to another worker's agent, as that worker, this one, and one
//! written before links read the same everywhere name it.

use super::*;
use vendetta_protocol::reference::{conversation_hash, key_hash, link};

#[test]
fn a_link_written_on_another_worker_names_its_agent_here() {
    timers(&[("COORDINATOR_POLL", "200"), ("AGENT_SCAN", "250")]);
    let coordinator = Coordinator::start("");
    let (a, b) = (Worker::start("a", ""), Worker::start("b", ""));
    a.join(&coordinator, "a");
    b.join(&coordinator, "b");
    let _agent = b.0.start_agent(&b.0.dir, "linked");
    let named = |worker: &Worker, other: bool| {
        worker.call("list_agents", json!({}))["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["session_id"] != "" && agent["worker"].is_object() == other)
            .map(|agent| agent["conversation_key"].as_str().unwrap().to_owned())
    };
    let there = wait(|| "B names its agent".into(), || named(&b, false));
    let here = wait(|| "A lists B's agent".into(), || named(&a, true));
    assert_ne!(there, here);
    assert_eq!(conversation_hash(&there), conversation_hash(&here));

    let broken = |worker: &Worker, hash: &str| {
        worker.call("check_links", json!({"text": link(hash, None)}))["unresolved"]
            .as_array()
            .unwrap()
            .len()
    };
    for worker in [&a, &b] {
        assert_eq!(broken(worker, &conversation_hash(&there)), 0);
        assert_eq!(broken(worker, &conversation_hash("another")), 1);
    }
    // As A wrote it before.
    assert_eq!(broken(&a, &key_hash(&here)), 0);
}
