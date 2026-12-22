//! Secret saving (`save`), held-value handoff (`saved_after`), and what becomes of
//! a value whose save failed (`kept`).

use crate::requests::{Held, Open};
use crate::save_target::{name_of, until};
use crate::sight::Asker;
use crate::{SaveAsk, Secrets, Who, actor_of, cut, error, new_id, requester_is};
use anyhow::{Result, bail, ensure};
use std::{sync::atomic::AtomicBool, time::Instant};
use vendetta_protocol::{
    now_ms,
    secrets::{
        Access, Actor, AuditAction, AuditItem, Changed, ErrorCode, GrantedBy, Item, KEPT,
        MAX_REASON, MAX_REFERENCES, MAX_SEARCH, MAX_VALUE, RequestState, SaveArgs, SaveTarget,
        SearchArgs, SecretRef, VaultName,
    },
};

/// Most login URLs a save lists.
const MAX_URLS: usize = 16;

/// A save let through: where it goes, and its values.
struct Placed {
    scheme: String,
    vault: VaultName,
    title: String,
    held: Held,
    granted: GrantedBy,
}

impl Secrets {
    /// `secret_save`: a new item, at once for the owner's terminal, in a
    /// `save_vaults` vault, or with YOLO; else once the owner allows it, into
    /// the vault the owner picks. The values wait in memory meanwhile, and
    /// after a save that failed ([`Self::kept`]).
    pub(crate) fn save(
        &self,
        who: &Who,
        mut ask: SaveAsk,
        stop: &AtomicBool,
    ) -> Result<(SecretRef, Item, GrantedBy)> {
        if matches!(who, Who::Plugin { .. }) {
            bail!("owner_only: secret_save is for agents and the owner");
        }
        let mut id = None;
        if let Some(request) = &ask.request
            && let Some(requester) = self.requests.kept_for(request, now_ms())
        {
            if !is_mine(who, &requester) {
                return Err(error(ErrorCode::NotFound, "no such request"));
            }
            // A failed save's values, saved as this call says.
            if let Some(kept) = self.requests.take_kept(request) {
                id = ask.request.take();
                ask.held = Held {
                    fields: kept.fields,
                    username: ask.held.username.or(kept.username),
                    urls: if ask.held.urls.is_empty() {
                        kept.urls
                    } else {
                        ask.held.urls
                    },
                    note: ask.held.note.or(kept.note),
                };
            }
        }
        let mut unsaved = (!ask.held.fields.is_empty()).then(|| ask.held.clone());
        let outcome = if ask.hold {
            Err(error(
                ErrorCode::Failed,
                "what became of the save is unknown: search before saving it again",
            ))
        } else {
            self.save_values(who, ask, &mut unsaved, stop)
        };
        outcome.map_err(|failed| match unsaved {
            Some(held) => self.kept(who, id, held, failed),
            None => failed,
        })
    }

    /// `failed` with the request its values wait under, so a save that failed
    /// loses none: in memory only, for the same caller, as long as a request
    /// lives. An undecided save's wait on its card; a denied one's are dropped.
    fn kept(
        &self,
        who: &Who,
        id: Option<String>,
        held: Held,
        failed: anyhow::Error,
    ) -> anyhow::Error {
        let text = format!("{failed:#}");
        let bounded = held.fields.len() <= MAX_REFERENCES
            && held
                .fields
                .values()
                .all(|value| (1..=MAX_VALUE).contains(&value.expose().len()));
        let code = ErrorCode::of(&text);
        let stopping = *self.stopping.lock().unwrap();
        if code != Some(ErrorCode::Denied) && stopping.is_some_and(|stopping| stopping()) {
            // No code: the caller hands its value to the next worker (`hold`).
            return anyhow::anyhow!("worker_stopping: the worker is restarting ({text})");
        }
        match code {
            Some(ErrorCode::Pending) => return failed,
            Some(ErrorCode::Denied) => return anyhow::anyhow!("{text}; the value is dropped"),
            _ if !bounded => return failed,
            _ => {}
        }
        let id = id.unwrap_or_else(|| new_id("r-"));
        if self.requests.keep(&id, actor_of(who), held, now_ms()) {
            anyhow::anyhow!("{text}; {KEPT}{id}")
        } else {
            anyhow::anyhow!("{text}; the value is lost: too many failed saves are kept already")
        }
    }

    /// Settles where the save goes and that it may. `unsaved` is the values a
    /// failure would lose.
    fn place(
        &self,
        who: &Who,
        ask: SaveAsk,
        unsaved: &mut Option<Held>,
        stop: &AtomicBool,
    ) -> Result<Placed> {
        let until = until(ask.wait_ms);
        if let Some(id) = &ask.request {
            // Asked again: the held values, or the ones made since, in the
            // owner's pick.
            let open = self.own_request(id, |requester| is_mine(who, requester))?;
            let save = saves(&open)?;
            if open
                .held
                .as_ref()
                .is_some_and(|held| held.fields.is_empty())
            {
                same_save(&save, &ask.title, ask.held.fields.keys())?;
            }
            let (vault, held, granted) =
                self.saved_after(open, ask.held.fields, until, unsaved, stop)?;
            return Ok(Placed {
                vault: vault.unwrap_or(save.vault),
                scheme: save.scheme,
                title: save.title,
                held,
                granted,
            });
        }
        check_save(
            &ask.title,
            ask.held.fields.keys().map(String::as_str),
            &ask.held,
        )?;
        let effective = self.effective()?;
        let target = self.save_target(who, &effective, ask.scheme.as_deref(), &ask.vault, stop)?;
        let chosen = name_of(&target.vault);
        if let Some(granted) = self.save_at_once(who, &effective, &target) {
            return Ok(Placed {
                scheme: target.scheme,
                vault: chosen,
                title: ask.title,
                held: ask.held,
                granted,
            });
        }
        let Who::Agent(agent) = who else {
            bail!("The owner's terminal saves at once");
        };
        let open = self.open_save(
            agent,
            &effective,
            &target,
            &ask.title,
            ask.held.fields.keys().cloned().collect(),
            ask.held,
            ask.reason.as_deref(),
        )?;
        let (vault, held, granted) =
            self.saved_after(open, Default::default(), until, unsaved, stop)?;
        Ok(Placed {
            scheme: target.scheme,
            vault: vault.unwrap_or(chosen),
            title: ask.title,
            held,
            granted,
        })
    }

    fn save_values(
        &self,
        who: &Who,
        ask: SaveAsk,
        unsaved: &mut Option<Held>,
        stop: &AtomicBool,
    ) -> Result<(SecretRef, Item, GrantedBy)> {
        let reason = ask
            .reason
            .as_deref()
            .map(|reason| cut(reason, MAX_REASON))
            .filter(|reason| !reason.is_empty());
        let asker = Asker::of(who);
        let Placed {
            scheme,
            vault,
            title,
            held,
            granted,
        } = self.place(who, ask, unsaved, stop)?;
        let outcome = self.providers.save(
            &scheme,
            &SaveArgs {
                vault: vault.id.clone(),
                title: title.clone(),
                username: held.username.clone(),
                urls: held.urls.clone(),
                fields: held.fields,
                note: held.note.clone(),
                reason: reason.clone().unwrap_or_else(|| "Vendetta".to_owned()),
            },
            &Asker::of(who).granted(Some(granted.clone()), None),
            stop,
        );
        if outcome.is_ok() {
            *unsaved = None;
        }
        let code = match &outcome {
            Ok(_) => "ok".to_owned(),
            Err(failed) => ErrorCode::of(&format!("{failed:#}"))
                .unwrap_or(ErrorCode::Failed)
                .as_str()
                .to_owned(),
        };
        self.with_store(|store| {
            // The once grant a decision gave is used up.
            if let GrantedBy::Grant { grant } = &granted {
                store.grants.retain(|found| found.id != *grant);
                store.save_grants()?;
            }
            let mut entry = Self::entry(AuditAction::Save, actor_of(who), &code);
            entry.items = vec![AuditItem {
                scheme: scheme.clone(),
                vault: vault.name.clone(),
                title: title.clone(),
                field: None,
            }];
            entry.granted = Some(granted.clone());
            entry.reason = reason;
            self.audit(store, entry);
            Ok(())
        })?;
        self.changed(&[Changed::Audit, Changed::Grants]);
        let item = outcome?;
        // Names when they are unique, else the provider's ids, so the
        // reference a save answers is never ambiguous.
        let vault_part = match self.providers.status(&scheme, &asker, stop) {
            Ok(status)
                if status
                    .vaults
                    .iter()
                    .filter(|found| found.name == vault.name)
                    .count()
                    == 1 =>
            {
                vault.name.clone()
            }
            _ => vault.id.clone(),
        };
        let alike = self.providers.search(
            &scheme,
            &SearchArgs {
                query: title.clone(),
                vaults: Some(vec![vault.id.clone()]),
                limit: MAX_SEARCH,
            },
            &asker,
            stop,
        );
        let title_part = match alike {
            Ok(found)
                if found
                    .items
                    .iter()
                    .filter(|found| found.title == title)
                    .count()
                    <= 1 =>
            {
                title.clone()
            }
            _ => item.id.clone(),
        };
        let reference = SecretRef::new(&scheme, &vault_part, &title_part, None)?;
        Ok((reference, item, granted))
    }

    /// Waits for the owner on a save request: the vault picked, and how it was
    /// granted.
    pub(crate) fn save_decided(
        &self,
        open: Open,
        until: Instant,
        stop: &AtomicBool,
    ) -> Result<(Option<VaultName>, GrantedBy)> {
        let id = open.request.id.clone();
        let asked = self.await_decision(open, until, stop);
        match asked.state {
            RequestState::Granted => {}
            RequestState::Pending => {
                return Err(error(ErrorCode::Pending, &format!("request {id}")));
            }
            RequestState::Denied => return Err(error(ErrorCode::Denied, "")),
            RequestState::Expired => return Err(error(ErrorCode::Expired, "")),
        }
        let settled = self
            .requests
            .get(&id)
            .ok_or_else(|| error(ErrorCode::Expired, ""))?;
        Ok((settled.vault, asked.granted.unwrap_or(GrantedBy::Owner)))
    }

    /// Refuses once the save grant a decision gave is revoked, expired, or
    /// used; `using` uses it up.
    pub(crate) fn save_stands(&self, granted: &GrantedBy, using: bool) -> Result<()> {
        let GrantedBy::Grant { grant } = granted else {
            return Ok(());
        };
        let now = now_ms();
        let stood = self.with_store(|store| {
            let stands = store.grants.iter().any(|found| {
                found.id == *grant
                    && found.access == Access::Save
                    && found.expires_ms.is_none_or(|end| end > now)
            });
            if stands && using {
                store.grants.retain(|found| found.id != *grant);
                store.save_grants()?;
            }
            Ok(stands)
        })?;
        if stood {
            Ok(())
        } else {
            Err(error(ErrorCode::Expired, ""))
        }
    }

    /// Waits for the owner on a save request: the vault picked, the values
    /// (the held ones, taken so they are saved once, else `made` since the
    /// owner was asked), and how it was granted.
    fn saved_after(
        &self,
        open: Open,
        made: std::collections::BTreeMap<String, vendetta_protocol::secrets::SecretValue>,
        until: Instant,
        unsaved: &mut Option<Held>,
        stop: &AtomicBool,
    ) -> Result<(Option<VaultName>, Held, GrantedBy)> {
        let id = open.request.id.clone();
        let (vault, granted) = self.save_decided(open, until, stop)?;
        // The grant is used up here, before the provider is called.
        let stands = self.save_stands(&granted, true);
        let Some(mut held) = self.requests.take_held(&id) else {
            stands?;
            return Err(error(ErrorCode::Expired, "its values were saved already"));
        };
        if held.fields.is_empty() {
            held.fields = made;
        }
        *unsaved = Some(held.clone());
        stands?;
        Ok((vault, held, granted))
    }
}

/// Whether `requester` is `who`.
fn is_mine(who: &Who, requester: &Actor) -> bool {
    match who {
        Who::Agent(agent) => requester_is(requester, agent),
        _ => *requester == actor_of(who),
    }
}

/// The save a request asks for.
pub(crate) fn saves(open: &Open) -> Result<SaveTarget> {
    let save = open.request.save.clone();
    save.ok_or_else(|| error(ErrorCode::NotFound, "no such save request"))
}

/// Refuses a value for another save than the one the owner was asked for.
pub(crate) fn same_save<'a>(
    save: &SaveTarget,
    title: &str,
    fields: impl Iterator<Item = &'a String>,
) -> Result<()> {
    let fields: std::collections::BTreeSet<&String> = fields.collect();
    ensure!(
        save.title == title && fields == save.fields.iter().collect(),
        "secrets_failed: the owner was asked to save “{}”, field {}; leave --request out to ask for another save",
        save.title,
        save.fields.join(", ")
    );
    Ok(())
}

/// A save's own bounds: a title, 1 to 8 fields of at most 16 KiB each, and what
/// is kept with them.
pub(crate) fn check_save<'a>(
    title: &str,
    fields: impl Iterator<Item = &'a str>,
    held: &Held,
) -> Result<()> {
    let plain = |text: &str| !text.is_empty() && !text.chars().any(char::is_control);
    ensure!(
        !title.trim().is_empty() && title.len() <= 256 && plain(title),
        "secrets_failed: a save's title is 1 to 256 bytes, no control characters"
    );
    let fields: Vec<&str> = fields.collect();
    ensure!(
        (1..=MAX_REFERENCES).contains(&fields.len()),
        "secrets_failed: a save names 1 to {MAX_REFERENCES} fields"
    );
    ensure!(
        fields.iter().all(|name| name.len() <= 64 && plain(name)),
        "secrets_failed: a field's name is 1 to 64 bytes, no control characters"
    );
    if held
        .fields
        .values()
        .any(|value| value.expose().len() > MAX_VALUE)
    {
        return Err(error(ErrorCode::TooLarge, ""));
    }
    ensure!(
        held.note.as_ref().is_none_or(|note| note.len() <= 1024),
        "secrets_failed: a note is at most 1,024 bytes"
    );
    let most = 1024;
    ensure!(
        held.username
            .iter()
            .chain(&held.urls)
            .all(|text| text.len() <= most && plain(text))
            && held.urls.len() <= MAX_URLS,
        "secrets_failed: a username or URL is 1 to {most} bytes, no control characters, and at most {MAX_URLS} URLs"
    );
    Ok(())
}
