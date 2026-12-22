//! What reads an agent's screen and types into it does so in any terminal:
//! here one that is not tmux, which can also fail to be read.
use super::discovery::Agent;
use super::{dialogs, screen_input, screen_prompts};
use crate::terminals::terminal::{
    Input, KeyPress, LaunchDestination, LaunchReceipt, Pane, Screen, Session, Terminal, TerminalRef,
};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use vendetta_harness::native::{Blocker, DialogChoice, Typed};
use vendetta_protocol::State;

const DIALOG: &str = "Trust this folder?\n1. Yes\n2. No\n";
const PROMPT: &str = "ready\n";

/// A terminal of one pane showing `screen`, `None` when it cannot be read;
/// a digit or Esc closes its dialog.
#[derive(Clone)]
struct Stub(Arc<Mutex<Shown>>);

struct Shown {
    screen: Option<&'static str>,
    captures: usize,
    typed: Vec<String>,
}

impl Stub {
    fn new(screen: Option<&'static str>) -> Self {
        Self(Arc::new(Mutex::new(Shown {
            screen,
            captures: 0,
            typed: Vec::new(),
        })))
    }
    fn typed(&self) -> Vec<String> {
        self.0.lock().unwrap().typed.clone()
    }
    fn captures(&self) -> usize {
        self.0.lock().unwrap().captures
    }
}

impl Input for Stub {
    fn submit(&self, text: &str) -> Result<()> {
        self.0.lock().unwrap().typed.push(text.into());
        Ok(())
    }
    fn key(&self, key: KeyPress) -> Result<()> {
        let mut shown = self.0.lock().unwrap();
        shown.typed.push(key.key);
        shown.screen = Some(PROMPT);
        Ok(())
    }
    fn paste(&self, _: &str) -> Result<()> {
        unreachable!()
    }
}

impl Terminal for Stub {
    fn socket(&self) -> &Path {
        Path::new("/nonexistent")
    }
    fn server_key(&self) -> Result<String> {
        unreachable!()
    }
    fn panes(&self) -> Result<Vec<Pane>> {
        unreachable!()
    }
    fn sessions(&self) -> Result<(String, Vec<Session>)> {
        unreachable!()
    }
    fn capture(&self, _: &Pane, lines: u32) -> Result<String> {
        assert_eq!(lines, 0, "the screen alone");
        let mut shown = self.0.lock().unwrap();
        shown.captures += 1;
        shown.screen.map(str::to_owned).context("cannot be read")
    }
    fn screen(&self, _: &Pane) -> Result<Screen> {
        unreachable!()
    }
    fn input_activity(&self, _: &str, _: &str, _: &Pane) -> Result<String> {
        unreachable!()
    }
    fn input_revisions(&self) -> String {
        unreachable!()
    }
    fn pin(&self, _: &Pane) -> Result<Box<dyn Input>> {
        Ok(Box::new(self.clone()))
    }
    fn launch_project(&self, _: &LaunchDestination<'_>) -> Result<String> {
        unreachable!()
    }
    fn place(&self, _: &str, _: LaunchDestination<'_>, _: &[&str]) -> Result<LaunchReceipt> {
        unreachable!()
    }
    fn master_receipt(&self, _: &TerminalRef) -> Result<super::master_start::Receipt> {
        unreachable!()
    }
}

/// An agent of the harness that reads its screen, in pane `id` of a terminal
/// that is not tmux.
fn shown_in(id: &str, state: &str) -> Pane {
    vendetta_layers_testing::serve();
    let agent: Agent = serde_json::from_value(serde_json::json!({
        "provider": vendetta_layers_testing::SCREENED, "title": "", "pid": 1, "session_id": "",
        "state": state, "question_pending": false, "detail": "", "updated_ms": 1,
        "source": "hook", "cwd": "/w",
    }))
    .unwrap();
    let mut pane = crate::terminals::terminal::tests::panes().remove(0);
    pane.server = "standin:/tmp/s,1,1,boot".into();
    pane.id = id.into();
    pane.agents = vec![agent];
    pane
}

#[test]
fn a_dialog_holds_typed_input_and_an_unread_screen_is_no_clear_one() {
    let pane = shown_in("held", "idle");
    let agent = &pane.agents[0];
    for check in [
        dialogs::settled_blocker,
        dialogs::settled_undismissible_blocker,
    ] {
        let held = check(agent, Some(&pane), &Stub::new(Some(DIALOG))).unwrap();
        assert!(matches!(held, Some(Blocker::Choice { .. })), "{held:?}");
        let clear = check(agent, Some(&pane), &Stub::new(Some(PROMPT))).unwrap();
        assert_eq!(clear, None);
        assert!(check(agent, Some(&pane), &Stub::new(None)).is_err());
    }
}

#[test]
fn the_owner_answers_the_dialog_the_screen_shows() {
    let pane = shown_in("answered", "idle");
    let agent = &pane.agents[0];
    let host = Stub::new(Some(DIALOG));
    let open = dialogs::open_dialog(agent, "1", Some(&pane), &host)
        .unwrap()
        .expect("a dialog");
    let shown = dialogs::shown(open, agent, Some(&pane), &host);
    assert!(shown.answer.is_some(), "{shown:?}");
    let pick = DialogChoice::Option(1);
    let outcome = dialogs::answer(agent, "1", Some(&pane), &host, &shown.id, &pick).unwrap();
    assert_eq!(outcome, dialogs::Outcome::Answered);
    assert_eq!(host.typed(), ["2"]);
    assert_eq!(
        dialogs::open_dialog(agent, "1", Some(&pane), &host).unwrap(),
        None
    );
}

#[test]
fn a_running_agent_whose_screen_asks_reads_as_input() {
    let mut pane = shown_in("asking", "running");
    screen_prompts::apply(&mut pane, &Stub::new(Some(DIALOG)), &HashMap::new());
    assert_eq!(pane.agents[0].state, State::Input);
    assert_eq!(pane.agents[0].detail, screen_prompts::DETAIL);

    // One that cannot be read keeps its status, and is not asked every pass.
    let mut pane = shown_in("unread", "running");
    let host = Stub::new(None);
    screen_prompts::apply(&mut pane, &host, &HashMap::new());
    screen_prompts::apply(&mut pane, &host, &HashMap::new());
    assert_eq!(pane.agents[0].state, State::Running);
    assert_eq!(host.captures(), 1);
}

#[test]
fn a_typed_prompt_is_looked_for_and_an_interrupt_goes_by_the_screen() {
    let pane = shown_in("typed", "running");
    let agent = &pane.agents[0];
    let host = Stub::new(Some("> hello\n"));
    let before = screen_input::before(agent, Some(&pane), &host, "hello").unwrap();
    assert!(matches!(before, Some((_, Typed::Submitted))), "{before:?}");
    assert!(screen_input::before(agent, Some(&pane), &Stub::new(None), "hello").is_err());

    let stop = |host: &Stub| {
        screen_input::interrupt(agent, &pane, Arc::new(host.clone()), Box::new(host.clone()))
            .unwrap()
    };
    let unread = Stub::new(None);
    assert_eq!(stop(&unread), screen_input::Stop::Unread);
    assert!(unread.typed().is_empty());
    let working = Stub::new(Some("working\n"));
    assert!(screen_input::runs_on_screen(agent, Some(&pane), &working));
    assert_eq!(stop(&working), screen_input::Stop::Sent);
    assert_eq!(working.typed(), ["escape"]);
}
