//! `process::hide_older`, in a process of its own: it holds for the whole process.
#![cfg(target_os = "linux")]

use vendetta_protocol_rt::process::{Table, hide_older, info, process_start, table};

#[test]
fn scans_leave_out_what_ran_before_but_its_ancestors_and_what_it_starts() {
    let me = std::process::id();
    let mut ancestors = vec![me];
    while let Some((parent, _)) = info(*ancestors.last().unwrap()).filter(|(pid, _)| *pid > 0) {
        ancestors.push(parent);
    }
    hide_older();
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let (whole, kept) = (table(), Table::default().read(&[]));
    child.kill().unwrap();
    child.wait().unwrap();
    for scan in [whole, kept] {
        assert!(scan.contains_key(&child.id()), "its child is seen");
        assert!(
            ancestors.iter().all(|pid| scan.contains_key(pid)),
            "its ancestors are seen"
        );
        let started = |pid| process_start(pid).parse::<u64>().unwrap_or(u64::MAX);
        assert!(
            scan.keys()
                .all(|pid| started(*pid) >= started(me) || ancestors.contains(pid)),
            "nothing older is"
        );
    }
}
