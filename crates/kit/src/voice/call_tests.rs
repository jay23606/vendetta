//! The call session as the server and a transport play it, and the nudges' fixture.
use super::*;

const KIND: &str = "elevenlabs-websocket";

fn sends(actions: &[VoiceCallAction]) -> Vec<Value> {
    actions
        .iter()
        .filter_map(|a| match a {
            VoiceCallAction::Send { frame } => Some(serde_json::from_str(frame).unwrap()),
            _ => None,
        })
        .collect()
}

/// A call that started and opened its transport.
fn live() -> VoiceCallSession {
    let mut call = VoiceCallSession::new(Some("t1".into()), vec![KIND.into()]);
    call.start();
    let actions = call.started(
        Some(json!({"request": "r", "ok": true, "session": "s1", "transport": {"kind": KIND, "url": "wss://x"}}).to_string()),
        None,
    );
    assert!(matches!(&actions[..], [VoiceCallAction::Open { transport, .. }] if transport == KIND));
    call.opened(true);
    call.voice(&json!({"session": "s1", "phase": "live"}).to_string());
    call
}

#[test]
fn offers_its_transports_and_asks_for_the_agent() {
    let mut call = VoiceCallSession::new(Some("t1".into()), vec![KIND.into()]);
    let actions = call.start();
    let VoiceCallAction::Request { fields } = &actions[0] else {
        panic!()
    };
    let fields: Value = serde_json::from_str(fields).unwrap();
    assert_eq!(
        fields,
        json!({"type": "voice_start", "topic": "t1", "transports": [KIND]})
    );
    let mut master = VoiceCallSession::new(None, vec![KIND.into()]);
    let VoiceCallAction::Request { fields } = &master.start()[0] else {
        panic!()
    };
    assert!(!fields.contains("topic"));
}

#[test]
fn a_refused_start_says_why_and_ends() {
    let mut call = VoiceCallSession::new(None, vec![KIND.into()]);
    call.start();
    let actions = call.started(None, Some("Voice is off.".into()));
    assert_eq!(
        actions,
        vec![
            VoiceCallAction::Toast {
                text: "Voice is off.".into(),
                error: true
            },
            VoiceCallAction::Ended
        ]
    );
    assert_eq!(call.view().ending.as_deref(), Some("failed"));
}

#[test]
fn a_kind_it_has_no_module_for_ends_it() {
    let mut call = VoiceCallSession::new(None, vec![KIND.into()]);
    call.start();
    let actions = call.started(
        Some(
            json!({"request": "r", "ok": true, "session": "s", "transport": {"kind": "other"}})
                .to_string(),
        ),
        None,
    );
    assert!(actions.contains(&VoiceCallAction::Toast {
        text: NOT_STARTED.into(),
        error: true
    }));
}

#[test]
fn follows_the_servers_phase_and_plays_and_hears_over_it() {
    let mut call = live();
    assert_eq!(call.phase(), VoiceCallStage::Listening);
    call.voice(&json!({"session": "other", "phase": "thinking"}).to_string());
    assert_eq!(call.phase(), VoiceCallStage::Listening);
    call.voice(
        &json!({"session": "s1", "phase": "thinking", "topic": "t2", "agent": "running"})
            .to_string(),
    );
    assert_eq!(call.phase(), VoiceCallStage::Thinking);
    assert_eq!(call.view().topic.as_deref(), Some("t2"));
    assert_eq!(call.view().agent.as_deref(), Some("running"));
    call.tick(0.5, 0.0, true);
    assert_eq!(call.phase(), VoiceCallStage::Hearing);
    call.speaking(true);
    assert_eq!(call.phase(), VoiceCallStage::Speaking);
    let actions = call.tick(0.5, 0.8, true);
    assert!(actions.contains(&VoiceCallAction::Changed));
    assert_eq!(call.view().level, 0.8);
    call.interrupted();
    assert_eq!(call.view().interruptions, 1);
}

#[test]
fn events_before_the_starts_reply_are_held() {
    let mut call = VoiceCallSession::new(None, vec![KIND.into()]);
    call.start();
    call.voice(&json!({"session": "s1", "phase": "live"}).to_string());
    call.provider("s1", &json!({"kind": "nudge"}).to_string());
    call.started(
        Some(
            json!({"request": "r", "ok": true, "session": "s1", "transport": {"kind": KIND}})
                .to_string(),
        ),
        None,
    );
    let actions = call.opened(true);
    assert!(actions.contains(&VoiceCallAction::Provider {
        event: json!({"kind": "nudge"}).to_string()
    }));
    assert_eq!(call.phase(), VoiceCallStage::Listening);
}

#[test]
fn mutes_focuses_and_stops() {
    let mut call = live();
    assert_eq!(
        call.set_muted(true),
        vec![VoiceCallAction::Mute { on: true }]
    );
    call.tick(0.9, 0.0, true);
    assert_eq!(call.phase(), VoiceCallStage::Muted);
    assert_eq!(
        sends(&call.focus(None)),
        vec![json!({"type": "voice_focus", "session": "s1"})]
    );
    let actions = call.stop();
    assert_eq!(
        sends(&actions),
        vec![json!({"type": "voice_stop", "session": "s1"})]
    );
    assert!(actions.contains(&VoiceCallAction::EndLink));
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, VoiceCallAction::Toast { .. }))
    );
}

#[test]
fn the_server_ending_it_says_why_and_a_hang_up_is_quiet() {
    let mut call = live();
    let actions =
        call.voice(&json!({"session": "s1", "phase": "ended", "reason": "limit"}).to_string());
    assert!(actions.contains(&VoiceCallAction::Toast {
        text: ending_text("limit").unwrap().into(),
        error: false
    }));
    let mut call = live();
    let actions =
        call.voice(&json!({"session": "s1", "phase": "ended", "reason": "hangup"}).to_string());
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, VoiceCallAction::Toast { .. }))
    );
    let mut call = live();
    call.voice(&json!({"session": "s1", "phase": "ended", "reason": "something-new"}).to_string());
    assert_eq!(call.view().ending.as_deref(), Some("stopped"));
}

#[test]
fn a_closed_transport_ends_it_unless_the_server_said_why() {
    let mut call = live();
    assert_eq!(call.closed(), vec![VoiceCallAction::CloseLater]);
    let actions = call.close_grace();
    assert_eq!(
        sends(&actions),
        vec![json!({"type": "voice_stop", "session": "s1"})]
    );
    assert_eq!(call.view().ending.as_deref(), Some("connection"));
    let mut call = live();
    call.closed();
    call.voice(&json!({"session": "s1", "phase": "ended", "reason": "provider"}).to_string());
    assert!(call.close_grace().is_empty());
    assert_eq!(call.view().ending.as_deref(), Some("provider"));
}

#[test]
fn a_transport_that_opens_after_the_end_is_closed() {
    let mut call = VoiceCallSession::new(None, vec![KIND.into()]);
    call.start();
    call.started(
        Some(
            json!({"request": "r", "ok": true, "session": "s1", "transport": {"kind": KIND}})
                .to_string(),
        ),
        None,
    );
    call.stop();
    assert_eq!(call.opened(true), vec![VoiceCallAction::EndLink]);
}

#[test]
fn nudges_wait_as_the_apps_waited() {
    let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../fixtures/kit/voice_nudges.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut nudges = VoiceNudges::new();
        for step in case["steps"].as_array().unwrap() {
            let at = step["at"].as_f64().unwrap();
            if let Some(event) = step.get("event") {
                nudges.event(&event.to_string(), at);
            } else if let Some(text) = step.get("owner") {
                let forwarded = nudges.transcript(true, text.as_str().unwrap(), at);
                assert_eq!(
                    forwarded,
                    step.get("forwarded")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    "{name}"
                );
            } else if let Some(on) = step.get("playing") {
                nudges.playing(on.as_bool().unwrap());
            } else if let Some(held) = step.get("held") {
                assert_eq!(
                    nudges.held() as u64,
                    held.as_u64().unwrap(),
                    "{name} at {at}"
                );
            } else {
                let flag = |k: &str| step["tick"][k].as_bool().unwrap();
                let tick = nudges.tick(
                    at,
                    flag("playing"),
                    flag("hearing"),
                    flag("thinking"),
                    flag("ready"),
                );
                assert_eq!(
                    tick.send.as_deref(),
                    step["send"].as_str(),
                    "{name} at {at}"
                );
            }
        }
    }
}

#[test]
fn a_nudge_is_its_nonce_in_brackets() {
    let nonce = "0123456789abcdef0123456789abcdef";
    assert_eq!(nudge_text(nonce), format!("⟦vt {nonce}⟧"));
    assert!(is_nudge(&format!("well ⟦vt {nonce}⟧ then")));
    assert!(!is_nudge("⟦vt 0123⟧"));
    assert!(!is_nudge(&format!("⟦vt {}⟧", nonce.to_uppercase())));
}
