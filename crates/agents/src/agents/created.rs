//! When each conversation was created, as `list_agents` and `list_history`
//! give it (`created_ms`): the first time this worker saw the conversation,
//! kept by conversation key (process key until named) across restarts and
//! resumes. What it saw then: its transcript's creation where it has one, else
//! its process's start.
use crate::agents::kept::Store;
use anyhow::Result;
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// The most conversations kept; past it, the earliest created go.
const LIMIT: usize = 4096;

/// Creation times in Unix milliseconds, by conversation key.
pub type Created = BTreeMap<String, i64>;

/// Adds each `(key, first)` the times lack, a key without a time left out,
/// then trims the earliest past [`LIMIT`], never one just added. Returns
/// whether anything changed.
pub fn record(created: &mut Created, seen: &[(String, Option<i64>)]) -> bool {
    let mut added = Vec::new();
    for (key, first) in seen {
        if let Some(first) = first
            && !key.is_empty()
            && !created.contains_key(key)
        {
            created.insert(key.clone(), *first);
            added.push(key.as_str());
        }
    }
    if added.is_empty() {
        return false;
    }
    let over = created.len().saturating_sub(LIMIT);
    if over > 0 {
        let mut oldest: Vec<(i64, String)> = created
            .iter()
            .filter(|(key, _)| !added.contains(&key.as_str()))
            .map(|(key, at)| (*at, key.clone()))
            .collect();
        oldest.sort();
        for (_, key) in oldest.into_iter().take(over) {
            created.remove(&key);
        }
    }
    true
}

/// Moves a process key's time to the conversation its provider named, the
/// earlier of the two when both have one. Returns whether anything changed.
pub fn rename(created: &mut Created, pairs: &[(String, String)]) -> bool {
    let mut changed = false;
    for (process, conversation) in pairs {
        if let Some(at) = created.remove(process) {
            let kept = created.entry(conversation.clone()).or_insert(at);
            *kept = (*kept).min(at);
            changed = true;
        }
    }
    changed
}

/// Drops keys matching `drop`. Returns whether anything changed.
pub fn forget(created: &mut Created, drop: impl Fn(&str) -> bool) -> bool {
    let before = created.len();
    created.retain(|key, _| !drop(key));
    created.len() != before
}

/// When the transcript at `path` was created, where the filesystem says.
pub fn transcript_created(path: &str) -> Option<i64> {
    if path.is_empty() {
        return None;
    }
    let born = std::fs::metadata(Path::new(path)).ok()?.created().ok()?;
    let since = born.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_millis()).ok()
}

vendetta_instance::instance_local! {
    static CREATED: Store<Created> = Store::new("created.json", "created.lock", "creation times");
}

/// The saved times, reread only when the file changes. Unreadable is none.
pub fn current() -> Arc<Created> {
    CREATED.current()
}

/// Changes the saved times under their lock; saves only what changed.
pub fn update<T>(change: impl FnOnce(&mut Created) -> Result<T>) -> Result<T> {
    CREATED.update(change)
}

/// The times of `seen`, each `(key, first)` with what this sight would make
/// its time: those already kept keep theirs, new ones are saved first. A save
/// that fails is told and the rows read their first sight's time.
pub fn of(seen: &[(String, Option<i64>)]) -> Arc<Created> {
    let saved = current();
    let new = seen
        .iter()
        .any(|(key, first)| first.is_some() && !key.is_empty() && !saved.contains_key(key));
    if !new {
        return saved;
    }
    match update(|created| Ok(record(created, seen))) {
        Ok(_) => current(),
        Err(error) => {
            eprintln!("Creation times: {error:#}");
            let mut shown = (*saved).clone();
            record(&mut shown, seen);
            Arc::new(shown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(values: &[(&str, Option<i64>)]) -> Vec<(String, Option<i64>)> {
        values
            .iter()
            .map(|(key, at)| ((*key).to_owned(), *at))
            .collect()
    }

    #[test]
    fn the_first_sight_stays_and_unknown_times_are_left_out() {
        let mut created = Created::new();
        assert!(record(&mut created, &seen(&[("a", Some(10)), ("b", None)])));
        assert!(!record(
            &mut created,
            &seen(&[("a", Some(99)), ("", Some(1))])
        ));
        assert_eq!(created, Created::from([("a".into(), 10)]));
    }

    #[test]
    fn a_process_keys_time_follows_its_conversation_and_forget_drops() {
        let mut created = Created::from([("proc".into(), 20), ("other".into(), 5)]);
        assert!(rename(&mut created, &[("proc".into(), "conv".into())]));
        assert_eq!(created.get("conv"), Some(&20));
        assert!(!created.contains_key("proc"));
        // Both kept: the earlier stays.
        created.insert("proc-2".into(), 7);
        created.insert("conv-2".into(), 9);
        assert!(rename(&mut created, &[("proc-2".into(), "conv-2".into())]));
        assert_eq!(created.get("conv-2"), Some(&7));
        assert!(!rename(&mut created, &[("absent".into(), "x".into())]));
        assert!(forget(&mut created, |key| key == "conv"));
        assert!(!forget(&mut created, |key| key == "conv"));
        assert_eq!(created.len(), 2);
    }

    #[test]
    fn the_limit_trims_the_earliest_never_one_just_added() {
        let mut created: Created = (0..LIMIT)
            .map(|index| (format!("k{index}"), 1000 + index as i64))
            .collect();
        assert!(record(&mut created, &seen(&[("old-one", Some(1))])));
        assert_eq!(created.len(), LIMIT);
        assert_eq!(created.get("old-one"), Some(&1));
        assert!(!created.contains_key("k0"));
        assert!(created.contains_key("k1"));
    }

    #[test]
    fn a_transcript_reads_its_creation_and_none_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        std::fs::write(&path, "{}\n").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        // Where the filesystem keeps no creation time, none is read.
        if let Some(born) = transcript_created(path.to_str().unwrap()) {
            assert!((now - born).abs() < 60_000, "{born} vs {now}");
        }
        assert_eq!(transcript_created(""), None);
        assert_eq!(transcript_created("/nowhere/at/all.jsonl"), None);
    }
}
