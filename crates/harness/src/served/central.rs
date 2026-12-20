//! The central tools calls a harness answers from its plugin: registering a
//! target's folder and importing what the harness holds of the owner's. The
//! worker's arguments are checked here once, so a plugin sees only valid ones.

use super::Kit;
use crate::wire::{ImportRequest, Imported, RegisterRequest, Registered, ReloadRequest, Reloaded};
use anyhow::{Result, ensure};

/// The most names one removal carries.
const MOST_NAMES: usize = 4096;

/// A target's id as the tools plugin names it (`agents`, `sandbox:NAME`,
/// `person:NAME`): one path-free word.
fn valid_target(target: &str) -> bool {
    target.len() <= 128 && valid_name(target)
}

/// A skill's or server's name: one path-free, shell-free word.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@'))
}

pub(super) fn register(kit: &Kit, request: &RegisterRequest) -> Result<Registered> {
    ensure!(
        valid_target(&request.target),
        "invalid: a target is the tools plugin's id of one"
    );
    ensure!(
        request.dir.is_absolute() && !request.dir.to_string_lossy().contains('\0'),
        "invalid: a target's folder must be absolute"
    );
    kit.ensure_writable()?;
    let done = kit.tools_register(request)?;
    ensure!(
        done.registered != done.removed && !done.how.is_empty(),
        "{kit} answered a registration with neither registered nor removed, or no how"
    );
    ensure!(
        done.removed == request.gone,
        "{kit} {} a registration it was asked to {}",
        if done.removed { "removed" } else { "kept" },
        if request.gone { "remove" } else { "keep" },
    );
    Ok(done)
}

pub(super) fn reload(kit: &Kit, request: &ReloadRequest) -> Result<Reloaded> {
    ensure!(
        valid_target(&request.target),
        "invalid: a target is the tools plugin's id of one"
    );
    ensure!(
        request.dir.is_absolute() && !request.dir.to_string_lossy().contains('\0'),
        "invalid: a target's folder must be absolute"
    );
    let done = kit.tools_reload(request)?;
    ensure!(
        done.sessions.len() <= 4096
            && done.sessions.iter().all(|session| {
                !session.conversation_key.is_empty()
                    && matches!(session.state.as_str(), "reloading" | "pending" | "restart")
            }),
        "{kit} answered a reload with a session that is not reloading, pending or restart"
    );
    ensure!(
        done.needed || done.sessions.is_empty(),
        "{kit} named sessions to reload but said none was needed"
    );
    Ok(done)
}

pub(super) fn import(kit: &Kit, request: &ImportRequest) -> Result<Imported> {
    if let ImportRequest::Remove {
        skills,
        servers,
        paths,
    } = request
    {
        ensure!(
            skills.len() <= MOST_NAMES && servers.len() <= MOST_NAMES && paths.len() <= MOST_NAMES,
            "invalid: more than {MOST_NAMES} names"
        );
        ensure!(
            skills.iter().chain(servers).all(|name| valid_name(name)),
            "invalid: a name to remove is not a skill or server name"
        );
        ensure!(
            paths
                .iter()
                .all(|path| path.is_absolute() && !path.to_string_lossy().contains('\0')),
            "invalid: a path to remove is not absolute"
        );
        kit.ensure_writable()?;
    }
    let answer = kit.tools_import(request)?;
    match (request, &answer) {
        (ImportRequest::List, Imported::List(list)) => {
            ensure!(
                list.harness == kit.id,
                "{kit} listed its tools as {}",
                list.harness
            );
            for server in &list.servers {
                ensure!(
                    server.state == crate::wire::ImportState::Importable
                        || server.headers.is_empty(),
                    "{kit} gave the headers of {}, which is not importable",
                    server.name
                );
            }
        }
        (ImportRequest::Remove { .. }, Imported::Done(_)) => {}
        _ => anyhow::bail!("{kit} answered a tools_import {request:?} with the other kind"),
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use crate::{Plugin, harness::Harness, served::Served, wire::ImportRequest};
    use serde_json::json;

    struct Stub;

    impl Plugin for Stub {
        fn id(&self) -> &'static str {
            "stub"
        }
        fn declaration(&self) -> vendetta_protocol::Declaration {
            serde_json::from_value(json!({
                "id": "stub", "name": "Stub",
                "icon": {"glyph": "S", "fallback": "Stub", "color": "#000000"},
                "capabilities": ["tools"],
                "detect": {"names": ["stub"]},
            }))
            .unwrap()
        }
    }

    #[test]
    fn a_removal_names_at_most_so_many_absolute_paths() {
        let served = Served::unguarded(&Stub);
        let remove = |paths: Vec<std::path::PathBuf>| {
            served.tools_import(&ImportRequest::Remove {
                skills: Vec::new(),
                servers: Vec::new(),
                paths,
            })
        };
        let relative = remove(vec!["skills/x".into()]).unwrap_err().to_string();
        assert!(relative.contains("not absolute"), "{relative}");
        let many = remove(vec!["/x".into(); super::MOST_NAMES + 1])
            .unwrap_err()
            .to_string();
        assert!(many.contains("more than"), "{many}");
    }
}
