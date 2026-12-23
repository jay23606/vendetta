//! The owner's app devices and the hosts their workers make: the coordinator
//! lists no app address for such a host, takes no devices from it, and sends
//! it none.

use super::*;

/// A paired device's record, as a worker's app keeps it.
fn device(id: &str, digit: &str) -> Value {
    json!({"id": id, "name": id, "token_sha256": digit.repeat(64), "created_ms": 1,
        "last_seen_ms": 1, "push": {"token": digit.repeat(64), "sandbox": true}})
}

/// The device lists a link was sent.
fn devices_heard(link: &Linked) -> Vec<Value> {
    link.heard
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|own| match own {
            Own::Devices { devices, .. } => Some(devices.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_made_host_has_no_part_in_the_apps_devices() {
    timers(&[("COORDINATOR_POLL", "100")]);
    let coordinator = Coordinator::start("");
    // Named after the host: each round of the devices reaches the host first.
    let owner = StandIn::join(&coordinator, "owner");
    let owner_link = owner.link(&coordinator, refuse_all());
    let code = owner_link
        .call(
            "coordinator_invite_for",
            json!({"name": "lab", "provisioned_by": owner.id}),
        )
        .unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned();
    let lab = StandIn::join_with(&coordinator, &code, "other");
    let lab_link = lab.link(&coordinator, refuse_all());

    // Both tell devices; the call after it is answered once the line was read.
    for (link, told) in [
        (&lab_link, device("hosts", "b")),
        (&owner_link, device("phone", "a")),
    ] {
        link.link
            .send(&Line::Other(Own::Paired {
                devices: vec![told],
                web_push: None,
            }))
            .unwrap();
        link.call("list_workers", json!({})).unwrap();
    }
    let kept = coordinator
        .world
        .run(vendetta_coordinator::coordinator::plugins::state_home)
        .join("vendetta/notifications/app-devices.json");
    let kept: Value = serde_json::from_slice(&std::fs::read(kept).unwrap()).unwrap();
    let ids: Vec<&str> = kept["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["id"].as_str().unwrap())
        .collect();
    owner_link.heard(|own| match own {
        Own::Devices { devices, .. } => devices.to_string().contains("phone").then_some(()),
        _ => None,
    });
    lab_link.call("list_workers", json!({})).unwrap();
    let host_heard = devices_heard(&lab_link);

    // Each names an app address, as a hello does.
    for (stand_in, url) in [
        (&owner, "wss://owner.example/v1"),
        (&lab, "wss://lab.example/v1"),
    ] {
        let welcome = stand_in.instance.run(|| {
            client::one_exchange(
                &coordinator.direct,
                Own::Hello(LinkHello {
                    worker_id: stand_in.id.clone(),
                    token: stand_in.token.clone(),
                    protocol: LINK_PROTOCOL,
                    version: "0".into(),
                    revision: None,
                    build: "stand-in".into(),
                    app_url: Some(url.into()),
                    master_harness: None,
                    master_logins: None,
                    plugins_state: None,
                }),
            )
        });
        assert!(matches!(welcome, Ok(Own::Welcome { .. })), "{welcome:?}");
    }
    // What the coordinator's app reads and gives the devices.
    let listed: Vec<(String, Option<String>)> = coordinator
        .world
        .workers()
        .unwrap()
        .into_iter()
        .map(|worker| (worker.name, worker.app_url))
        .collect();
    assert_eq!(
        (ids, host_heard, listed),
        (
            vec!["phone"],
            Vec::<Value>::new(),
            vec![
                ("lab".to_owned(), None),
                (
                    "owner".to_owned(),
                    Some("wss://owner.example/v1".to_owned())
                )
            ]
        ),
        "the devices kept, those the host was sent, and the addresses listed"
    );
}
