//! A joined worker's login sockets before the coordinator's first word on
//! them (#417): there from the link on, a connection then waiting for the
//! word and refused with why when it does not come, piped once it does. And
//! the word itself, kept for a target this worker does not know yet: a
//! person's sandbox, until their worker lists it.

use super::*;
use base64::Engine as _;
use std::os::unix::{
    fs::{MetadataExt, PermissionsExt},
    net::UnixStream,
};
use vendetta_base::link::wire::{File, Folder};

/// What a request on `socket` gets back: an HTTP answer, or nothing when
/// the connection just ends.
fn ask(socket: &std::path::Path) -> String {
    let mut stream =
        UnixStream::connect(socket).unwrap_or_else(|error| panic!("{}: {error}", socket.display()));
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream
        .write_all(b"POST /v1/messages HTTP/1.1\r\nhost: x\r\ncontent-length: 0\r\n\r\n")
        .unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).into_owned()
}

#[test]
fn a_joined_workers_login_sockets_wait_for_the_coordinators_word() {
    timers(&[
        ("COORDINATOR_POLL", "200"),
        ("CLAUDE_SOURCES", "100"),
        ("PROXY_TOLD", "1000"),
    ]);
    // A Claude proxy that never asks for its targets: the coordinator never
    // has a word on this worker's folders.
    let coordinator = Coordinator::start("[plugins.claude-proxy]\ncommand = [\"cat\"]\n");
    let worker = Worker::start("w", "");
    worker.join(&coordinator, "w");
    wait(
        || format!("the welcome named no Claude proxy: {}", worker.status()),
        || (worker.status()["proxies"]["claude"] == true).then_some(()),
    );
    let dir = worker.state().join("coordinator/proxies");
    let sockets = ["claude.sock", "codex.sock", "agy.sock"].map(|name| dir.join(name));
    wait(
        || format!("linked, its login sockets are not there: {}", dir.display()),
        || sockets.iter().all(|socket| socket.exists()).then_some(()),
    );

    // No word: refused with why after a while, the socket staying.
    let answer = ask(&sockets[0]);
    assert!(
        answer.starts_with("HTTP/1.1 503 ") && answer.contains("not started serving"),
        "{answer}"
    );
    let answer = ask(&sockets[2]);
    assert!(answer.contains("Antigravity login"), "{answer}");
    assert!(sockets.iter().all(|socket| socket.exists()));

    // The word has claude.sock: its connection goes to the coordinator, which
    // ends it, as its proxy serves no socket there; agy.sock still waits.
    worker.0.run(|| {
        crate::worker::proxies::folders(vec![Folder {
            target: vendetta_base::proxies::HOST.into(),
            sockets: vec!["claude.sock".into()],
            files: None,
        }])
    });
    assert_eq!(ask(&sockets[0]), "");
    assert!(ask(&sockets[2]).contains("not started serving"));
    assert!(sockets.iter().all(|socket| socket.exists()));
}

/// Proxies that never ask for their targets, so the only word is the test's.
const SILENT: &str = "[plugins.claude-proxy]\ncommand = [\"cat\"]\n\
     [plugins.git-proxy]\ncommand = [\"cat\"]\n\
     [plugins.git-proxy.hosts.\"git.example.dev\"]\ntoken = [\"true\"]\n";

/// The coordinator's folder for `target`, its `gitconfig` `text` if told anew.
fn told(target: &str, sockets: &[&str], text: Option<&str>) -> Folder {
    Folder {
        target: target.into(),
        sockets: sockets.iter().map(|&socket| socket.to_owned()).collect(),
        files: text.map(|text| {
            vec![File {
                path: "gitconfig".into(),
                mode: 0o600,
                data: Some(base64::engine::general_purpose::STANDARD.encode(text)),
                link: None,
            }]
        }),
    }
}

/// A worker joined to `coordinator`, whose person ana takes Claude and Git.
fn with_ana(coordinator: &Coordinator) -> Worker {
    let (dir, instance) = crate::world::worker::folders("w");
    let state = instance.run(vendetta_protocol_rt::state_directory);
    crate::world::people::registry(&state, &[("ana", "Ana")]);
    let sharing = state.join("sharing.json");
    let entries = json!({"entries": [{"to": "person:ana", "what": "claude"},
                                     {"to": "person:ana", "what": "git"}]});
    std::fs::write(&sharing, entries.to_string()).unwrap();
    std::fs::set_permissions(&sharing, std::fs::Permissions::from_mode(0o600)).unwrap();
    let path = dir.path().to_path_buf();
    let worker = crate::world::worker::Worker::start_in(
        instance,
        &path,
        Some(dir),
        "[people]\nmaster = false\n",
        None,
    )
    .unwrap();
    let worker = Worker(worker, std::sync::OnceLock::new(), None);
    worker.join(coordinator, "w");
    wait(
        || format!("the welcome named no proxies: {}", worker.status()),
        || {
            let proxies = &worker.status()["proxies"];
            (proxies["claude"] == true && proxies["git"][0] == "git.example.dev").then_some(())
        },
    );
    worker
}

/// Ana's worker comes up on the socket the admin's link calls: its one
/// sandbox, `shop`, is listed from then on.
fn ana_lists_shop(worker: &Worker) {
    let runtime = PathBuf::from(worker.0.instance.var_os("XDG_RUNTIME_DIR").unwrap());
    let admin = crate::world::people::admin();
    crate::world::people_overview::stand_in_peer(
        &runtime.join(format!("vendetta/links/ana/{admin}.sock")),
        crate::world::people_overview::peer_answers(
            "ana",
            "Ana",
            "0000000000000000",
            &[("shop", "running")],
            json!([]),
            "K7Q-2MX",
        ),
    );
}

const SHOP: &str = "instance:ana/sandbox:shop";

#[test]
fn a_target_told_before_it_is_known_is_served_once_it_is_with_its_files() {
    timers(&[("COORDINATOR_POLL", "200"), ("CLAUDE_SOURCES", "100")]);
    let coordinator = Coordinator::start(SILENT);
    let worker = with_ana(&coordinator);
    let ana = worker.state().join("people/ana/targets");
    let (claude, git) = (ana.join("sandboxes/shop"), ana.join("git/shop"));
    let served = [claude.join("claude.sock"), git.join("git.sock")];

    // Told while ana's worker has not listed it, as just after a restart;
    // a target this worker never has, and a path, among them.
    worker.0.run(|| {
        crate::worker::proxies::folders(vec![
            told("host", &["claude.sock", "git.sock"], Some("[host]\n")),
            told(
                SHOP,
                &["claude.sock", "git.sock", "../x.sock"],
                Some("[shop]\n"),
            ),
            told(
                "instance:bo/sandbox:lab",
                &["claude.sock", "git.sock"],
                Some("[lab]\n"),
            ),
        ])
    });
    let host = worker.state().join("coordinator/proxies");
    assert_eq!(
        std::fs::read_to_string(host.join("gitconfig")).unwrap(),
        "[host]\n"
    );
    assert!(host.join("git.sock").exists());
    assert!(!served.iter().any(|socket| socket.exists()));
    assert!(!git.join("gitconfig").exists());

    // A connection handed over from before the restart waits for it.
    let (mut client, handed) = UnixStream::pair().unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    client
        .write_all(b"POST /v1/messages HTTP/1.1\r\nhost: x\r\n\r\n")
        .unwrap();
    worker.0.run(|| {
        crate::worker::proxies::adopt_awaiting(vec![crate::worker::proxies::AwaitingStream {
            target: SHOP.into(),
            socket: "claude.sock".into(),
            remaining_ms: WAIT.as_millis() as u64,
            stream: handed,
        }])
    });

    // Its git listener, handed over too, stays open for it.
    std::fs::create_dir_all(&git).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&served[1]).unwrap();
    let inode = || std::fs::metadata(&served[1]).unwrap().ino();
    let bound = inode();
    let handed = (SHOP.into(), "git.sock".into(), served[1].clone(), listener);
    worker.0.run(|| crate::worker::proxies::adopt(vec![handed]));
    let mut early = UnixStream::connect(&served[1]).unwrap();
    early.set_read_timeout(Some(WAIT)).unwrap();

    // Ana's worker lists it: served, with no new word.
    ana_lists_shop(&worker);
    let serving = || {
        (served.iter().all(|socket| socket.exists())
            && std::fs::read_to_string(git.join("gitconfig")).is_ok_and(|text| text == "[shop]\n"))
        .then_some(())
    };
    wait(
        || format!("listed, {SHOP} is not served in {}", ana.display()),
        serving,
    );
    // Its connections, the waiting one too, go to the coordinator, which
    // ends them, as its proxy serves no socket there: none is refused here.
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap();
    assert_eq!(answer, "");
    assert_eq!(ask(&served[0]), "");
    assert_eq!(inode(), bound);
    assert_eq!(early.read(&mut [0; 8]).unwrap(), 0);

    // Gone from this worker, it is served no more; back, it is again.
    let registry = worker.state().join("instances.json");
    let people = std::fs::read(&registry).unwrap();
    std::fs::write(&registry, r#"{"instances": []}"#).unwrap();
    wait(
        || format!("gone, {SHOP} is still served"),
        || (!served.iter().any(|socket| socket.exists())).then_some(()),
    );
    std::fs::remove_file(git.join("gitconfig")).unwrap();
    std::fs::write(&registry, people).unwrap();
    wait(|| format!("back, {SHOP} is not served"), serving);
    assert!(!worker.state().join("people/bo").exists());
}

#[test]
fn a_config_that_cannot_be_read_takes_no_target_away() {
    timers(&[("COORDINATOR_POLL", "200"), ("CLAUDE_SOURCES", "100")]);
    let coordinator = Coordinator::start(SILENT);
    let worker = with_ana(&coordinator);
    ana_lists_shop(&worker);
    let ana = worker.state().join("people/ana/targets");
    let claude = ana.join("sandboxes/shop/claude.sock");
    wait(
        || format!("{} is not there", claude.display()),
        || claude.exists().then_some(()),
    );
    let word = |text| vec![told(SHOP, &["claude.sock", "git.sock"], Some(text))];
    worker
        .0
        .run(|| crate::worker::proxies::folders(word("[one]\n")));
    let git = ana.join("git/shop");
    assert!(git.join("git.sock").exists());

    // Half-saved, as an editor may leave it for a moment.
    std::fs::write(worker.0.config(), "[people\n").unwrap();
    worker.0.run(|| {
        crate::worker::proxies::folders(word("[two]\n"));
        crate::worker::proxies::refresh();
    });
    assert!(claude.exists() && git.join("git.sock").exists());
    assert_eq!(
        std::fs::read_to_string(git.join("gitconfig")).unwrap(),
        "[two]\n"
    );
}
