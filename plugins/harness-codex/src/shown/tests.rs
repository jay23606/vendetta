//! The tie on titles as Codex 0.179 writes them.

use super::*;
use crate::composer::tests::{FORMS, Form, drawn};
use serde_json::json;
use vendetta_harness::{Plugin, wire::Process};

const MINE: u16 = 41_001;
const OTHERS: u16 = 41_002;

fn loaded(id: &str, name: &str, port: u16) -> Loaded {
    Loaded {
        id: id.into(),
        name: (!name.is_empty()).then(|| name.into()),
        first_prompt: None,
        port: Some(port),
        transcript: None,
        folder: "/src/a project of a very long name/app/docs".into(),
        kind: Kind::Terminal,
    }
}

/// A terminal titled `title`, once its screen was read and before.
fn viewer(title: Option<&str>, screen: Option<Drawn>, known: Option<&str>) -> Viewer {
    Viewer {
        process: Process {
            pid: 1,
            start: "1".into(),
        },
        title: title.map(str::to_owned),
        known: known.map(str::to_owned),
        screen,
    }
}

/// The conversation of `loaded` a terminal on [`MINE`] shows by `title`, when
/// its screen says nothing else.
fn by(title: &str, loaded: &[Loaded], setting: Setting) -> Option<String> {
    let title = crate::Codex
        .declaration()
        .pane_title
        .stripped(title)
        .to_owned();
    let title = (!title.is_empty()).then_some(title);
    let ports = HashSet::from([MINE]);
    match shown(
        &viewer(title.as_deref(), None, None),
        &ports,
        loaded,
        setting,
    ) {
        Shows::Certain(shown) => Some(shown.session_id),
        Shows::Look => titled(title.as_deref(), &ports, loaded, setting).map(|one| one.id.clone()),
        Shows::Unknown => None,
    }
}

fn usual(title: &str, loaded: &[Loaded]) -> Option<String> {
    by(title, loaded, Setting::Usual)
}

fn id(id: &str) -> Option<String> {
    Some(id.to_owned())
}

#[test]
fn a_title_names_the_conversation_whatever_else_it_says() {
    let both = [
        loaded("a", "Fix the parser", MINE),
        loaded("b", "Parser | notes", OTHERS),
    ];
    for title in [
        "Fix the parser | app",
        "⠙ Fix the parser | app",
        "[ ! ] Action Required | Fix the parser | app",
        "[ . ] Action Required | Fix the parser | app",
        "● ⠙ Fix the parser | app",
    ] {
        assert_eq!(usual(title, &both), id("a"), "{title}");
    }
    assert_eq!(usual("Parser | notes | app", &both), id("b"));
    for title in [
        "parser | app",
        "Fix the parser",
        "Fix the parser | notes | app",
        "app",
    ] {
        assert_eq!(usual(title, &both), None, "{title}");
    }
}

/// A program run in the terminal may write any title: one that names another
/// terminal's conversation counts with the name under the composer too.
#[test]
fn another_terminals_conversation_takes_its_name_under_the_composer_too() {
    let all = [
        loaded("a", "ALPHA", MINE),
        loaded("b", "BETA", OTHERS),
        loaded("c", "BETA two", MINE),
    ];
    let screen = |line: &str| {
        format!(
            "\u{203a} ALPHA\n\n\u{2022} It · BETA\n\n≡\n≡\u{203a} on · BETA\0\n≡\n  {line}\n  ← for agents"
        )
    };
    let reads = |title: &str, line: Option<&str>, known: Option<&str>| {
        let screen = line.map(|line| drawn(Form::Shaded, &screen(line)));
        let viewer = viewer(Some(title), screen, known);
        match shown(&viewer, &HashSet::from([MINE]), &all, Setting::Usual) {
            Shows::Certain(shown) => shown.session_id,
            Shows::Look => "look".into(),
            Shows::Unknown => "unknown".into(),
        }
    };
    let beta = "BETA | app";
    assert_eq!(reads("ALPHA | app", None, None), "a", "its own needs none");
    assert_eq!(reads(beta, None, None), "look");
    assert_eq!(reads(beta, None, Some("b")), "look");
    for (line, one) in [
        ("gpt-6 high · ~/app · BETA            ⚠ 1 warning", "b"),
        ("BETA · gpt-6 high · ~/app", "b"),
        ("gpt-6 high · ~/app · ALPHA", "unknown"),
        ("gpt-6 high · ~/app · BETA two", "unknown"),
        // Cut short, it may be either's.
        ("gpt-6 high · ~/app · BET…", "unknown"),
        ("gpt-6 high · ~/app", "unknown"),
    ] {
        assert_eq!(reads(beta, Some(line), None), one, "{line}");
    }
    let two = "BETA two | app";
    let cut = "gpt-6 high · ~/app · BETA t…";
    assert_eq!(reads(two, Some(cut), None), "c");
    let reads_form = |form, known| {
        let screen = drawn(form, &screen("gpt-6 high · ~/app · BETA"));
        // A menu covers it: what it says is not its composer's.
        let menu = drawn(form, "• It\n\n≡\n≡\u{203a} 1. on\n≡\n  gpt-6 · BETA");
        [screen, menu].map(|screen| {
            let viewer = viewer(Some(beta), Some(screen), known);
            shown(&viewer, &HashSet::from([MINE]), &all, Setting::Usual) != Shows::Unknown
        })
    };
    for form in FORMS {
        assert_eq!(reads_form(form, None), [true, false], "{form:?}");
        assert_eq!(reads_form(form, Some("b")), [true, true], "{form:?}");
    }
    // Known by it before, a menu may cover it since.
    assert_eq!(reads(beta, Some("gpt-6 high · ~/app"), Some("b")), "b");
    let other = "gpt-6 high · ~/app · ALPHA";
    assert_eq!(reads(beta, Some(other), Some("b")), "unknown");
}

/// 0.179 wraps the line under the composer as the terminal narrows, and draws
/// it beside the agents overview, over the overview's own last lines.
#[test]
fn the_line_under_the_composer_is_read_wrapped_and_beside_the_overview() {
    let prompt =
        "please look at the long list of parsers in this folder and tell me which one is slowest";
    let long = Loaded {
        name: None,
        first_prompt: Some(prompt.into()),
        ..loaded("long", "", OTHERS)
    };
    let all = [
        loaded("a", "ALPHA", MINE),
        loaded("b", "look at the long list", OTHERS),
        long,
    ];
    let form = std::cell::Cell::new(Form::Ruled);
    let reads = |lines: &str| {
        let screen = format!("≡\n≡› \0~Ask Codex to do anything~\n≡\n{lines}");
        let title = "please look at the long list of parsers in th... | app";
        let screen = drawn(form.get(), &screen);
        let viewer = viewer(Some(title), Some(screen), None);
        shown(&viewer, &HashSet::from([MINE]), &all, Setting::Usual)
    };
    let certain = Shows::Certain(Shown {
        session_id: "long".into(),
        transcript: None,
    });
    let hints = "\n  ← for agents · ? for shortcuts   ⚠ 1 warning · f2 to view";
    for each in FORMS {
        form.set(each);
        for lines in [
            "  gpt-6 default · /tmp/rv-s1-mc9/project · please look at the long list of parsers in this folder and…",
            "  gpt-6 default · /tmp/rv-s1-mc9/project · please look at the long list of parsers in this folder\n  and…",
            "  gpt-6 default · /tmp/rv-s1-mc9/project · please look at the long list\n  of parsers in this folder and…",
            "  gpt-6 default · /tmp/rv-s1-\n  mc9/project · please look at the long\n  list of parsers in this folder and…",
            "  gpt-6 default · /tmp/rv-s1-mc9/project\n  · please look at the long list of parsers\n  in this folder and…",
        ] {
            assert_eq!(reads(lines), certain, "{lines}");
            assert_eq!(reads(&format!("{lines}{hints}")), certain, "{lines}");
        }
        assert_eq!(
            reads("  gpt-6 default · /tmp/rv\n  · ALPHA"),
            Shows::Unknown
        );
    }

    let beside = |last: &str| {
        let row = |own: &str, its: &str| format!("{own:<36}│ {its}\n");
        let screen = [
            row("  › ○ ALPHA", "• reply"),
            row("      Ready", ""),
            row("  ────────────────────────────────  ", "≡"),
            row("", "≡› \0~Ask Codex to do anything~"),
            row("", "≡"),
            row("  /tmp/other · ALPHA", last),
            row(
                "  ^x a focus Command Center",
                "  ← for agents · ? for shortcuts",
            ),
        ];
        let viewer = viewer(
            Some("BETA | app"),
            Some(drawn(form.get(), &screen.concat())),
            None,
        );
        let all = [loaded("a", "ALPHA", MINE), loaded("b", "BETA", OTHERS)];
        shown(&viewer, &HashSet::from([MINE]), &all, Setting::Usual)
    };
    let certain = Shows::Certain(Shown {
        session_id: "b".into(),
        transcript: None,
    });
    for each in FORMS {
        form.set(each);
        assert_eq!(beside("  gpt-6 default · ~/app · BETA"), certain);
        assert_eq!(beside("  gpt-6 default · ~/app · ALPHA"), Shows::Unknown);
    }
}

#[test]
fn a_long_or_odd_name_is_known_as_the_title_shortens_it() {
    let long = "Rewrite the configuration loader so that it reads every file once";
    let odd = "Two\u{200b}  spaces\tand a\u{7} bell";
    let family = "👩‍👩‍👧‍👦".repeat(48);
    let all = [
        loaded("a", long, OTHERS),
        loaded("b", odd, OTHERS),
        loaded("c", &family, OTHERS),
    ];
    let title = "Rewrite the configuration loader so that it r... | app";
    assert_eq!(usual(title, &all), id("a"));
    assert_eq!(usual("Two spaces and a bell | app", &all), id("b"));
    // Its joiners are hidden characters, and it is not too long.
    let shown = "👩👩👧👦".repeat(48);
    assert_eq!(usual(&format!("{shown} | app"), &all), id("c"));
}

/// Until the server has a name, the terminal shows the first prompt's text.
#[test]
fn a_first_prompt_names_a_conversation_until_it_has_a_name() {
    let mut one = loaded("a", "", OTHERS);
    one.first_prompt = Some("## Fix `parse()`\n\nIt **drops** the [last](http://x) line".into());
    let all = [one, loaded("b", "", MINE)];
    assert_eq!(
        usual("Fix parse() It drops the last line | app", &all),
        id("a")
    );

    let prompt = "Please look at why the nightly build takes so long and then fix it";
    let name = first_prompt_name(prompt).unwrap();
    assert_eq!(
        name,
        "Please look at why the nightly build takes so long and then…"
    );
    assert_eq!(first_prompt_name(" \n"), None);
}

/// `/fork`, until the new one has a name of its own.
#[test]
fn two_conversations_of_one_name_leave_the_terminal_unknown() {
    let forked = [loaded("a", "Same", MINE), loaded("b", "Same", MINE)];
    assert_eq!(usual("Same | app", &forked), None);
    assert_eq!(usual("Same | app", &forked[..1]), id("a"));
}

#[test]
fn a_new_conversation_is_the_one_its_terminal_opened() {
    let left = loaded("a", "Fix the parser", MINE);
    let new = loaded("b", "", MINE);
    let mut others = loaded("c", "", OTHERS);
    let all = [left.clone(), new.clone(), others.clone()];
    assert_eq!(usual("app", &all), id("b"));
    assert_eq!(usual("⠙ app", &all), id("b"));
    assert_eq!(usual("a project of a very l...", &all), id("b"));
    // Not Codex's: set by hand, or by a program run before it.
    for title in ["~", "Fix the parser", "app | app"] {
        assert_eq!(usual(title, &all), None, "{title}");
    }
    assert_eq!(usual("app", &[left.clone(), others.clone()]), None);
    // Two of its own, or another's that has begun and has no name yet.
    assert_eq!(usual("app", &[new.clone(), loaded("d", "", MINE)]), None);
    others.first_prompt = Some("hi".into());
    assert_eq!(usual("app", &[new, others]), None);
}

#[test]
fn a_side_chat_and_a_sub_agent_leave_the_terminal_unknown() {
    let main = loaded("a", "Fix the parser", MINE);
    let mut side = loaded("s", "Fix the parser", MINE);
    side.kind = Kind::Side {
        of: Some("a".into()),
    };
    // It has its conversation's name until something is asked in it.
    let both = [main.clone(), side.clone()];
    assert_eq!(usual("Fix the parser | app", &both), None);
    side.name = Some("Why a loop".into());
    let both = [main.clone(), side.clone()];
    assert_eq!(usual("Why a loop | app", &both), None);
    assert_eq!(usual("Fix the parser | app", &both), id("a"));
    // One opened again on its own is a conversation as any other.
    assert_eq!(usual("Why a loop | app", &[side]), id("s"));

    let mut sub = loaded("sub", "Search", MINE);
    sub.kind = Kind::Inner;
    assert_eq!(usual("Search | app", &[main, sub]), None);
}

#[test]
fn a_title_set_otherwise_is_known_by_the_name_or_id_in_it() {
    let uuid = "019438f2-7e6a-7000-8000-0123456789ab";
    let named = [loaded(uuid, "Fix", OTHERS), loaded("b", "Other", OTHERS)];
    let by = |title: &str, all: &[Loaded]| by(title, all, Setting::Named);
    for title in [
        "main | Fix | gpt-5",
        "Fix ⠙ app",
        "019438f2-7e6a-7000-8000-01234... | app",
        uuid,
    ] {
        assert_eq!(by(title, &named), id(uuid), "{title}");
    }
    for title in ["main | Fixes | app", "main | app", "Fix | Other"] {
        assert_eq!(by(title, &named), None, "{title}");
    }
    // Its model or branch may read like a name while it shows a new one.
    let mut with_new = named.to_vec();
    with_new.push(loaded("n", "", MINE));
    assert_eq!(by("Fix | app", &with_new), None);
}

#[test]
fn a_terminal_whose_title_says_nothing_shows_the_servers_only_conversation() {
    let one = [loaded("a", "Fix", MINE)];
    for (title, setting) in [("", Setting::Usual), ("gpt-5", Setting::Silent)] {
        assert_eq!(by(title, &one, setting), id("a"));
        assert_eq!(by(title, &[loaded("a", "Fix", OTHERS)], setting), None);
        let two = [one[0].clone(), loaded("b", "", OTHERS)];
        assert_eq!(by(title, &two, setting), None);
    }
}

#[test]
fn the_setting_says_whether_titles_name_the_conversation() {
    for (items, setting) in [
        (json!(null), Setting::Usual),
        (
            json!(["activity", "thread-name", "project-name"]),
            Setting::Usual,
        ),
        (json!(["thread-name", "project"]), Setting::Usual),
        (json!(["project-name", "thread-name"]), Setting::Named),
        (json!(["thread-name"]), Setting::Named),
        (json!(["activity", "thread-id"]), Setting::Named),
        (json!(["model", "project-name"]), Setting::Silent),
        (json!([]), Setting::Silent),
    ] {
        assert_eq!(Setting::of(&items), setting, "{items}");
    }
}
