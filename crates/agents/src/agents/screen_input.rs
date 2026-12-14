//! Typed control of a harness that tells of its input only on its screen
//! (agy): an interrupt typed step by step as its harness reads the screen
//! after each key, and a typed prompt confirmed on the screen, so neither is
//! reported done when the agent never took it.

use crate::agents::discovery::Agent;
use crate::terminals::terminal::{Input, Pane, Terminal};
use anyhow::{Result, bail};
use std::{
    collections::HashSet,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use vendetta_harness::native::{InterruptStep, Typed};
use vendetta_terminal::KeyPress;

/// How long an interrupt may take in all: a turn's end, then each task killed.
const INTERRUPT_WAIT: Duration = Duration::from_secs(20);
/// How long one key's effect may take to show.
const STEP_WAIT: Duration = Duration::from_secs(3);
/// How long a typed prompt may take to show where it went.
const TYPED_WAIT: Duration = Duration::from_secs(8);
/// How long a prompt may sit unsent in the prompt box before Enter again.
const UNSENT_GRACE: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(100);
/// How long a typed command's changed screen shows no answer before it counts
/// as taken.
const COMMAND_SETTLE: Duration = Duration::from_secs(2);

fn harness(agent: &Agent) -> Option<crate::agents::harness_link::HarnessLink> {
    crate::agents::harness::capabilities(agent.provider.as_str())
        .screen_prompts
        .then(|| crate::agents::harness_link::link(agent.provider.as_str()).ok())
        .flatten()
}

fn press(key: &str) -> KeyPress {
    KeyPress {
        key: key.into(),
        ctrl: false,
        alt: false,
        shift: false,
    }
}

/// What [`interrupt`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// Its harness leaves the interrupt to Ctrl+C.
    Leaves,
    /// Nothing was typed: why the screen allows no stop.
    Refused(String),
    /// Its first key went; the rest go on their own thread.
    Sent,
}

/// Per-pane typing locks (`(server, pane_id)`): held from the first key of a
/// screen interrupt until its `screen-interrupt` thread finishes, and taken by
/// every path that types into a pane so no prompt, command, dialog answer, or
/// second interrupt interleaves with `/tasks`, `k`, or `Esc`.
#[derive(Default)]
struct PaneLocks {
    held: Mutex<HashSet<(String, String)>>,
    freed: Condvar,
}

vendetta_instance::instance_local! {
    static PANE_LOCKS: Arc<PaneLocks> = Arc::new(PaneLocks::default());
}

/// Owned RAII guard for one pane's typing lock; dropping it wakes any waiter.
pub struct TypingLock {
    locks: Arc<PaneLocks>,
    key: (String, String),
}

impl Drop for TypingLock {
    fn drop(&mut self) {
        self.locks
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.key);
        self.locks.freed.notify_all();
    }
}

fn pane_key(pane: &Pane) -> (String, String) {
    (pane.server.clone(), pane.id.clone())
}

/// Acquires `pane`'s typing lock, waiting until any in-flight typing sequence
/// on the same pane finishes.
pub fn lock_pane(pane: &Pane) -> TypingLock {
    let locks = PANE_LOCKS.clone();
    let key = pane_key(pane);
    let mut held = locks
        .held
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    while !held.insert(key.clone()) {
        held = locks
            .freed
            .wait(held)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    drop(held);
    TypingLock { locks, key }
}

/// Acquires `pane`'s typing lock if no other typing sequence holds it now.
pub fn try_lock_pane(pane: &Pane) -> Option<TypingLock> {
    let locks = PANE_LOCKS.clone();
    let key = pane_key(pane);
    let inserted = locks
        .held
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key.clone());
    inserted.then(|| TypingLock { locks, key })
}

/// Acquires `pane`'s typing lock into `slot` if not already held by the caller.
pub fn ensure_pane_lock(slot: &mut Option<TypingLock>, pane: &Pane) {
    if slot.is_none() {
        *slot = Some(lock_pane(pane));
    }
}

/// Interrupts `agent` as its harness reads its screen, step by step. Only
/// the first key is typed before this returns, so no caller waits on a stop
/// that kills background tasks one by one; the steps after it run on their
/// own thread until its harness reads nothing running, holding the pane's
/// typing lock until it finishes. A screen whose first step types nothing, or
/// a pane already locked by another typing sequence, refuses the stop.
pub fn interrupt(
    agent: &Agent,
    pane: &Pane,
    host: std::sync::Arc<dyn Terminal>,
    input: Box<dyn Input>,
) -> Result<Stop> {
    let Some(link) = harness(agent).filter(|_| crate::agents::dialogs::in_tmux(Some(pane))) else {
        return Ok(Stop::Leaves);
    };
    let Some(lock) = try_lock_pane(pane) else {
        return Ok(Stop::Refused(
            "the pane is busy with another key sequence".into(),
        ));
    };
    let step_of = move |screen: &str| link.get().interrupt_step(screen).ok().flatten();
    let (id, pane) = (
        format!("{} pid {}", agent.provider.as_str(), agent.pid),
        pane.clone(),
    );
    interrupt_locked(
        id,
        lock,
        move || host.capture(&pane, 0),
        step_of,
        input,
        (INTERRUPT_WAIT, STEP_WAIT, POLL),
    )
}

fn interrupt_locked(
    id: String,
    lock: TypingLock,
    capture: impl Fn() -> Result<String> + Send + 'static,
    step_of: impl Fn(&str) -> Option<InterruptStep> + Send + 'static,
    input: Box<dyn Input>,
    waits: (Duration, Duration, Duration),
) -> Result<Stop> {
    let screen = capture()?;
    let Some(step) = step_of(&screen) else {
        return Ok(Stop::Leaves);
    };
    match &step {
        InterruptStep::Done => return Ok(Stop::Refused("nothing runs on its screen".into())),
        InterruptStep::Stuck { reason } => return Ok(Stop::Refused(reason.clone())),
        InterruptStep::Key { .. } | InterruptStep::Submit { .. } => {}
    }
    type_step(&*input, &step)?;
    vendetta_instance::Builder::new()
        .name("screen-interrupt".into())
        .spawn(move || {
            let _lock = lock;
            let left = finish(
                screen,
                step,
                capture,
                step_of,
                |step| type_step(&*input, step),
                waits,
            );
            if let Err(error) = left {
                eprintln!("vendetta: interrupting {id} left it running: {error:#}");
            }
        })?;
    Ok(Stop::Sent)
}

fn type_step(input: &dyn Input, step: &InterruptStep) -> Result<()> {
    match step {
        InterruptStep::Key { key } => input.key(press(key)),
        InterruptStep::Submit { text } => input.submit(text),
        InterruptStep::Done | InterruptStep::Stuck { .. } => Ok(()),
    }
}

/// The steps after `step`, just typed on `screen`, until the screen reads
/// nothing running; an error says what is left running and why. Waits are
/// (in all, for one key's effect, between reads).
fn finish(
    mut screen: String,
    mut step: InterruptStep,
    capture: impl Fn() -> Result<String>,
    step_of: impl Fn(&str) -> Option<InterruptStep>,
    type_step: impl Fn(&InterruptStep) -> Result<()>,
    (total, step_wait, poll): (Duration, Duration, Duration),
) -> Result<()> {
    let deadline = Instant::now() + total;
    let mut unanswered = 0;
    loop {
        // Its effect shows as a new screen.
        let typed_at = Instant::now();
        let mut next = capture()?;
        while next == screen && typed_at.elapsed() < step_wait {
            std::thread::sleep(poll);
            next = capture()?;
        }
        // Each key gets the screen a moment to settle.
        std::thread::sleep(poll * 3);
        next = capture()?;
        unanswered = if next == screen { unanswered + 1 } else { 0 };
        let Some(following) = step_of(&next) else {
            bail!("its harness no longer reads the screen");
        };
        if unanswered >= 2 {
            bail!("the agent did not answer {step:?}");
        }
        match &following {
            InterruptStep::Done => return Ok(()),
            InterruptStep::Stuck { reason } => bail!("{reason}"),
            _ if Instant::now() >= deadline => bail!("out of time: {following:?} was next"),
            _ => type_step(&following)?,
        }
        (screen, step) = (next, following);
    }
}

/// Whether `agent`'s screen shows something an interrupt stops, though its
/// status says it is not running: a background task its last turn left.
pub fn runs_on_screen(agent: &Agent, pane: Option<&Pane>, host: &dyn Terminal) -> bool {
    let Some(pane) = pane.filter(|pane| crate::agents::dialogs::in_tmux(Some(pane))) else {
        return false;
    };
    let Some(link) = harness(agent) else {
        return false;
    };
    host.capture(pane, 0)
        .ok()
        .and_then(|screen| link.get().interrupt_step(&screen).ok().flatten())
        .is_some_and(|step| {
            matches!(
                step,
                InterruptStep::Key { .. } | InterruptStep::Submit { .. }
            )
        })
}

/// Whether a queued reading is the prompt just typed: more queued rows could
/// be it than before it was typed, so an earlier queued send sharing its
/// start, or rows a narrow pane cuts short, never confirm a lost one.
fn queued_now(typed: &Typed, was: &Typed) -> bool {
    let rows = |typed: &Typed| match typed {
        Typed::Queued { rows } => *rows,
        _ => 0,
    };
    rows(typed) > rows(was)
}

/// Where a typed prompt was before it was typed, for [`confirm`] to tell
/// an identical earlier one from it.
pub fn before(
    agent: &Agent,
    pane: Option<&Pane>,
    host: &dyn Terminal,
    text: &str,
) -> Option<(String, Typed)> {
    let pane = pane.filter(|pane| crate::agents::dialogs::in_tmux(Some(pane)))?;
    let link = harness(agent)?;
    let screen = host.capture(pane, 0).ok()?;
    let typed = link.get().typed(&screen, text).ok().flatten()?;
    Some((screen, typed))
}

/// Confirms `text`, just typed into `agent`'s prompt and submitted, was
/// taken: its screen shows it queued or as its newest prompt. Still in its
/// prompt, it is submitted once more; still there, or nowhere, the error
/// says so. `before` is [`before`]'s reading; without one nothing is checked.
pub fn confirm(
    agent: &Agent,
    pane: Option<&Pane>,
    host: &dyn Terminal,
    input: &dyn Input,
    text: &str,
    before: Option<(String, Typed)>,
) -> Result<()> {
    let (Some((earlier, was)), Some(pane), Some(link)) = (before, pane, harness(agent)) else {
        return Ok(());
    };
    let command = text.trim_start().starts_with('/');
    let started = Instant::now();
    let mut unsent_since: Option<Instant> = None;
    let mut unshown_since: Option<Instant> = None;
    let mut entered = false;
    loop {
        let screen = host.capture(pane, 0)?;
        // A screen it no longer reads (a picker the prompt opened) took it; a
        // failed reading is no answer.
        let Some(typed) = link.get().typed(&screen, text)? else {
            return Ok(());
        };
        let new = typed != was || screen != earlier;
        match &typed {
            // Queued rows that could be it, cut short or sharing its start
            // with an earlier one: one more than before it was typed is it.
            Typed::Queued { .. } if queued_now(&typed, &was) => {
                return Ok(());
            }
            // An identical earlier prompt shows the same: a new screen is this one.
            Typed::Submitted if new => {
                return Ok(());
            }
            Typed::Rejected(why) if new => {
                let name = text.split_whitespace().next().unwrap_or(text);
                bail!("The agent refused {name}: {why}");
            }
            // A command that redraws its screen (`/clear`) leaves no line of
            // its own: a changed screen that shows none for a while took it.
            Typed::Absent if command && screen != earlier => {
                if unshown_since.get_or_insert_with(Instant::now).elapsed() >= COMMAND_SETTLE {
                    return Ok(());
                }
            }
            Typed::InPrompt => {
                let since = *unsent_since.get_or_insert_with(Instant::now);
                if !entered && since.elapsed() >= UNSENT_GRACE {
                    input.key(press("enter"))?;
                    entered = true;
                    unsent_since = None;
                }
            }
            _ => unsent_since = None,
        }
        if started.elapsed() >= TYPED_WAIT {
            // Echoed, its answer slow: it took the command.
            if typed == Typed::Answering {
                return Ok(());
            }
            let what = if command {
                text.split_whitespace().next().unwrap_or(text)
            } else {
                "the message"
            };
            bail!(
                "The agent did not take {what}: {}",
                if typed == Typed::InPrompt {
                    "it sits unsent in its prompt"
                } else {
                    "its screen shows no sign of it"
                }
            );
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const QUICK: (Duration, Duration, Duration) = (
        Duration::from_secs(5),
        Duration::from_millis(20),
        Duration::from_millis(1),
    );

    #[test]
    fn a_queued_send_is_confirmed_only_by_one_more_row_that_could_be_it() {
        let queued = |rows| Typed::Queued { rows };
        assert!(queued_now(&queued(1), &Typed::Absent));
        // An earlier queued send with the same start: still one row, lost.
        assert!(!queued_now(&queued(1), &queued(1)));
        assert!(queued_now(&queued(2), &queued(1)));
        assert!(!queued_now(&Typed::Absent, &Typed::Absent));
    }

    fn key(key: &str) -> InterruptStep {
        InterruptStep::Key { key: key.into() }
    }

    /// Each key typed moves the screen on; the steps after the first run
    /// until it reads nothing running, and one it cannot finish says what
    /// was left.
    #[test]
    fn the_steps_after_the_first_run_until_nothing_runs() {
        let at = RefCell::new(0usize);
        let typed = RefCell::new(Vec::new());
        let screens = ["turn", "task list", "task killed", "idle"];
        let steps = |screen: &str| {
            Some(match screen {
                "turn" => key("escape"),
                "task list" => key("k"),
                "task killed" => key("escape"),
                _ => InterruptStep::Done,
            })
        };
        finish(
            "turn".into(),
            key("escape"),
            || Ok(screens[(*at.borrow() + 1).min(3)].to_owned()),
            steps,
            |step| {
                typed.borrow_mut().push(format!("{step:?}"));
                *at.borrow_mut() += 1;
                Ok(())
            },
            QUICK,
        )
        .unwrap();
        assert_eq!(typed.borrow().len(), 2, "k, then Esc closing the list");
        // A screen that cannot go on says why.
        let stuck = finish(
            "turn".into(),
            key("escape"),
            || Ok("draft".to_owned()),
            |_| {
                Some(InterruptStep::Stuck {
                    reason: "a draft sits in its prompt".into(),
                })
            },
            |_| Ok(()),
            QUICK,
        );
        assert_eq!(stuck.unwrap_err().to_string(), "a draft sits in its prompt");
        // A screen that never answers is no stop.
        let deaf = finish(
            "turn".into(),
            key("escape"),
            || Ok("turn".to_owned()),
            |_| Some(key("escape")),
            |_| Ok(()),
            QUICK,
        );
        assert!(deaf.unwrap_err().to_string().contains("did not answer"));
    }

    fn test_pane(server: &str, id: &str) -> Pane {
        Pane {
            server: server.into(),
            session: "$0".into(),
            session_name: "work".into(),
            managed_project: None,
            attached: false,
            activity: 0,
            window: "@0".into(),
            window_index: 0,
            window_name: "agy".into(),
            window_active: true,
            id: id.into(),
            index: 0,
            active: true,
            pid: 42,
            command: "agy".into(),
            title: "agy".into(),
            cwd: "/tmp".into(),
            dead: false,
            program: None,
            agents: Vec::new(),
        }
    }

    struct LogInput {
        log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        stage: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Input for LogInput {
        fn submit(&self, text: &str) -> Result<()> {
            self.log.lock().unwrap().push(format!("submit:{text}"));
            Ok(())
        }
        fn key(&self, key: KeyPress) -> Result<()> {
            self.log.lock().unwrap().push(format!("key:{}", key.key));
            self.stage.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn paste(&self, text: &str) -> Result<()> {
            self.log.lock().unwrap().push(format!("paste:{text}"));
            Ok(())
        }
    }

    #[test]
    fn a_pane_typing_lock_is_held_until_screen_interrupt_finishes_and_spares_other_panes() {
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc,
        };
        let pane_a = test_pane("/tmp/t.sock,1,1,boot", "%1");
        let pane_b = test_pane("/tmp/t.sock,1,1,boot", "%2");
        let log = Arc::new(Mutex::new(Vec::new()));
        let stage = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let screens = ["turn", "task list", "task killed", "idle"];
        let capture = {
            let stage = stage.clone();
            let release = release.clone();
            let first = AtomicBool::new(true);
            move || -> Result<String> {
                if !first.swap(false, Ordering::SeqCst) {
                    let _ = entered_tx.send(());
                    let (done, cv) = &*release;
                    let mut done = done.lock().unwrap();
                    while !*done {
                        done = cv.wait(done).unwrap();
                    }
                }
                let out = screens[stage.load(Ordering::SeqCst).min(3)].to_owned();
                Ok(out)
            }
        };
        let lock = try_lock_pane(&pane_a).expect("initial pane lock");
        let stop = interrupt_locked(
            "agy pid 42".into(),
            lock,
            capture,
            |screen| {
                Some(match screen {
                    "turn" => key("escape"),
                    "task list" => key("k"),
                    "task killed" => key("escape"),
                    _ => InterruptStep::Done,
                })
            },
            Box::new(LogInput {
                log: log.clone(),
                stage,
            }),
            (
                Duration::from_secs(5),
                Duration::from_millis(20),
                Duration::from_millis(1),
            ),
        )
        .unwrap();
        assert_eq!(stop, Stop::Sent);

        // Wait until the background screen-interrupt thread is actively running.
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            try_lock_pane(&pane_a).is_none(),
            "same pane stays locked while screen-interrupt runs"
        );
        assert!(
            try_lock_pane(&pane_b).is_some(),
            "another pane is not blocked by pane A's lock"
        );

        let (waiter_started_tx, waiter_started_rx) = mpsc::channel();
        let waiter_acquired = Arc::new(AtomicBool::new(false));
        let waiter = {
            let pane_a = pane_a.clone();
            let log = log.clone();
            let waiter_acquired = waiter_acquired.clone();
            std::thread::spawn(move || {
                waiter_started_tx.send(()).unwrap();
                let _guard = lock_pane(&pane_a);
                waiter_acquired.store(true, Ordering::SeqCst);
                log.lock().unwrap().push("submit:follow-up".into());
            })
        };
        waiter_started_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(
            !waiter_acquired.load(Ordering::SeqCst),
            "typed send waits until screen-interrupt finishes"
        );

        // Let the screen-interrupt thread finish /tasks, k, Esc.
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        waiter.join().unwrap();

        let recorded = log.lock().unwrap().clone();
        assert_eq!(
            recorded,
            ["key:escape", "key:k", "key:escape", "submit:follow-up"]
        );
        // Once both finish, the lock is free again.
        assert!(try_lock_pane(&pane_a).is_some());
    }

    #[test]
    fn a_refused_or_delegated_interrupt_releases_the_pane_lock_at_once() {
        let pane = test_pane("/tmp/t.sock,1,1,boot", "%9");
        for step in [
            None,
            Some(InterruptStep::Done),
            Some(InterruptStep::Stuck {
                reason: "draft".into(),
            }),
        ] {
            let lock = try_lock_pane(&pane).unwrap();
            let result = interrupt_locked(
                "agy pid 9".into(),
                lock,
                || Ok("screen".into()),
                move |_| step.clone(),
                Box::new(LogInput {
                    log: Default::default(),
                    stage: Default::default(),
                }),
                QUICK,
            )
            .unwrap();
            assert_ne!(result, Stop::Sent);
            assert!(
                try_lock_pane(&pane).is_some(),
                "lock released immediately when no thread spawned"
            );
        }
    }
}
