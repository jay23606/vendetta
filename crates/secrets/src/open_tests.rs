//! How many cards wait for the owner at once, and what repeats an open one.
//! Every value here is a fixture.
use super::*;
use crate::requests::{OPEN_MOST, OPEN_TOTAL};
use crate::tests::{Setup, VALUE, agent, decide, save, setup, stop};
use vendetta_protocol::secrets::{KEPT, SecretSaveCheckArgs};

const PAT: &str = "test://Agents/GitHub PAT";

fn read(command: &str) -> Ask {
    Ask {
        references: vec![SecretRef::parse(PAT).unwrap()],
        reason: Some("publish v1.2".into()),
        command: vec![command.into()],
        wait_ms: Some(0),
        ..Ask::default()
    }
}

/// The card `who`'s read by `command` waits on.
fn reads(setup: &Setup, who: &AgentRef, command: &str) -> Result<String> {
    let asked = setup.secrets.ask(who, &read(command), &stop())?;
    assert_eq!(asked.state, RequestState::Pending);
    Ok(asked.request.unwrap())
}

fn types(setup: &Setup, who: &AgentRef, label: &str) -> String {
    let ask = asks::AskValue {
        label: label.into(),
        wait_ms: Some(0),
        ..asks::AskValue::default()
    };
    let asked = setup.secrets.ask_value(who, &ask, &stop());
    format!("{:#}", asked.unwrap_err())
}

fn saves(setup: &Setup, ask: SaveAsk) -> String {
    let saved = setup.secrets.save(&Who::Agent(agent("c1")), ask, &stop());
    format!("{:#}", saved.unwrap_err())
}

fn runs(setup: &Setup, who: &AgentRef, hash: &str) -> Result<Option<String>> {
    let command = Command {
        title: "running trust_project".into(),
        hash: hash.into(),
        changes: Vec::new(),
    };
    let asked = setup
        .secrets
        .command_request(who, &command, Some(0), None, &stop())?;
    Ok(asked.request)
}

fn ahead(title: &str, note: Option<&str>) -> SecretSaveCheckArgs {
    SecretSaveCheckArgs {
        scheme: None,
        vault: "Agents".into(),
        title: title.into(),
        username: None,
        urls: Vec::new(),
        fields: vec!["password".into()],
        note: note.map(str::to_owned),
        reason: None,
        ask: true,
        wait_ms: Some(0),
        request: None,
    }
}

fn cards(setup: &Setup) -> usize {
    setup.secrets.requests(&Who::Owner).len()
}

fn refused(text: &str) {
    assert!(
        text.starts_with("secrets_failed: ") && text.contains("wait for the owner's answer"),
        "{text}"
    );
}

#[test]
fn one_requesters_open_cards_are_few_and_a_repeat_waits_on_its_own() {
    let setup = setup();
    let me = agent("c1");
    let first = reads(&setup, &me, "0").unwrap();
    for n in 1..OPEN_MOST {
        reads(&setup, &me, &n.to_string()).unwrap();
    }
    let alerts = setup.alerts.lock().unwrap().len();
    // Every kind of card is refused past the limit, and the owner hears of none.
    refused(&reads(&setup, &me, "more").unwrap_err().to_string());
    refused(&types(&setup, &me, "2FA code"));
    refused(&runs(&setup, &me, "h1").unwrap_err().to_string());
    let checked = setup
        .secrets
        .save_check(&Who::Agent(me.clone()), ahead("New", None), &stop());
    refused(&checked.unwrap_err().to_string());
    // A value made already is not lost with the refusal.
    let text = saves(&setup, save("Agents", "New"));
    refused(&text);
    assert!(text.contains(KEPT), "{text}");
    // A repeat of an open one is that one.
    assert_eq!(reads(&setup, &me, "0").unwrap(), first);
    assert_eq!(cards(&setup), OPEN_MOST);
    assert_eq!(setup.alerts.lock().unwrap().len(), alerts);
    // Another agent has a limit of its own, and an answer makes room.
    reads(&setup, &agent("c2"), "0").unwrap();
    decide(&setup, &first, false, None);
    let next = reads(&setup, &me, "0").unwrap();
    assert_ne!(next, first);
    assert!(reads(&setup, &me, "more").is_err());
    // So does their time.
    setup.secrets.upkeep(now_ms() + REQUEST_LIFETIME_MS + 1);
    reads(&setup, &me, "more").unwrap();
}

#[test]
fn a_sandboxs_agents_share_a_limit_and_all_requesters_have_one() {
    let setup = setup();
    let sandboxed = |key: usize| AgentRef {
        sandbox: Some("pinebox".into()),
        ..agent(&format!("sandbox:pinebox:{key}"))
    };
    let run = |who: &AgentRef| runs(&setup, who, "h1").map(|id| id.unwrap());
    for key in 0..OPEN_MOST {
        run(&sandboxed(key)).unwrap();
    }
    refused(&run(&sandboxed(OPEN_MOST)).unwrap_err().to_string());
    for key in OPEN_MOST..OPEN_TOTAL {
        run(&agent(&format!("other-{key}"))).unwrap();
    }
    assert_eq!(cards(&setup), OPEN_TOTAL);
    refused(&run(&agent("last")).unwrap_err().to_string());
    // One with a card open still waits on it.
    run(&sandboxed(0)).unwrap();
    assert_eq!(cards(&setup), OPEN_TOTAL);
}

#[test]
fn only_what_shows_the_same_card_is_a_repeat() {
    let setup = setup();
    let me = agent("c1");
    let first = reads(&setup, &me, "gh").unwrap();
    // The agent's title may change meanwhile; the card is still its own.
    let renamed = AgentRef {
        title: Some("Publish".into()),
        ..me.clone()
    };
    assert_eq!(reads(&setup, &renamed, "gh").unwrap(), first);
    // The owner decides by the command, the reason, and who asks.
    assert_ne!(reads(&setup, &me, "curl").unwrap(), first);
    assert_ne!(reads(&setup, &agent("c2"), "gh").unwrap(), first);
    let why = Ask {
        reason: Some("something else".into()),
        ..read("gh")
    };
    let other = setup.secrets.ask(&me, &why, &stop()).unwrap();
    assert_ne!(other.request.unwrap(), first);

    let typed = types(&setup, &me, "2FA code");
    assert_eq!(types(&setup, &me, "2FA code"), typed);
    assert_ne!(types(&setup, &me, "PIN"), typed);

    let check = |title: &str, note: Option<&str>| {
        let who = Who::Agent(me.clone());
        let checked = setup.secrets.save_check(&who, ahead(title, note), &stop());
        checked.unwrap_err().to_string()
    };
    let asked = check("Deploy", None);
    assert_eq!(check("Deploy", None), asked);
    assert_ne!(check("Deploy", Some("repo:read")), asked);
}

#[test]
fn a_save_repeats_only_with_the_same_value() {
    let setup = setup();
    let saved = saves(&setup, save("Agents", "Deploy"));
    assert_eq!(ErrorCode::of(&saved), Some(ErrorCode::Pending), "{saved}");
    assert_eq!(saves(&setup, save("Agents", "Deploy")), saved);
    // Another value would be lost on the first one's card.
    let mut other = save("Agents", "Deploy");
    other.held.fields = [("password".to_owned(), SecretValue::new(format!("{VALUE}4")))].into();
    assert_ne!(saves(&setup, other), saved);
    assert_eq!(cards(&setup), 2);
}

#[test]
fn values_kept_twice_go_on_one_card_and_both_requests_name_it() {
    let setup = setup();
    let hold = SaveAsk {
        hold: true,
        ..save("Agents", "Deploy")
    };
    let [one, two] = [(), ()].map(|()| {
        let text = saves(&setup, hold.clone());
        text.split_once(KEPT).unwrap().1.to_owned()
    });
    assert_ne!(one, two);
    let again = |request: &str| {
        let ask = SaveAsk {
            request: Some(request.to_owned()),
            held: Held::default(),
            ..save("Agents", "Deploy")
        };
        saves(&setup, ask)
    };
    let pending = again(&one);
    let card = pending.strip_prefix("secrets_pending: request ").unwrap();
    assert_eq!(again(&two), pending);
    for request in [&one, &two] {
        assert!(again(request).contains(card), "{request}");
    }
}
