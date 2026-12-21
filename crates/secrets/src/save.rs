//! Secret saving (`save`) and held-value handoff (`saved_after`).

use crate::requests::{Held, Open};
use crate::sight::Asker;
use crate::{
    Ask, SaveAsk, Secrets, Sight, Who, actor_of, creates_vault, cut, error, policy, requester_is,
};
use anyhow::{Result, bail, ensure};
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use vendetta_protocol::{
    now_ms,
    secrets::{
        Access, Actor, AuditAction, AuditItem, Changed, DEFAULT_WAIT_MS, ErrorCode, GrantedBy,
        Item, MAX_REASON, MAX_REFERENCES, MAX_SEARCH, MAX_WAIT_MS, ProviderState, RequestState,
        SaveArgs, SaveTarget, Scope, SearchArgs, SecretRef, VaultName,
    },
};

impl Secrets {
    /// `secret_save`: a new item, at once for the owner's terminal, in a
    /// `save_vaults` vault, or with YOLO; else once the owner allows it, into
    /// the vault the owner picks. The values wait in memory meanwhile.
    pub(crate) fn save(
        &self,
        who: &Who,
        ask: SaveAsk,
        stop: &AtomicBool,
    ) -> Result<(SecretRef, Item, GrantedBy)> {
        let reason = ask
            .reason
            .as_deref()
            .map(|reason| cut(reason, MAX_REASON))
            .filter(|reason| !reason.is_empty());
        let wait = Duration::from_millis(ask.wait_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS));
        let until = Instant::now() + wait;
        let agent = match who {
            Who::Agent(agent) => Some(agent),
            Who::Owner => None,
            Who::Plugin { .. } => bail!("owner_only: secret_save is for agents and the owner"),
        };
        let asker = Asker::of(who);
        let (scheme, vault, title, held, granted) = match &ask.request {
            Some(id) => {
                // Asked again: the held values and the owner's pick.
                let open = self.own_request(id, |requester| match agent {
                    Some(agent) => requester_is(requester, agent),
                    None => *requester == Actor::Owner,
                })?;
                let save = open
                    .request
                    .save
                    .clone()
                    .ok_or_else(|| error(ErrorCode::NotFound, "no such save request"))?;
                let (vault, held, granted) = self.saved_after(open, until, stop)?;
                (
                    save.scheme,
                    vault.unwrap_or(save.vault),
                    save.title,
                    held,
                    granted,
                )
            }
            None => {
                check_save(&ask)?;
                self.trusted(&ask.scheme, &asker)?;
                let status = self.providers.status(&ask.scheme, &asker, stop)?;
                match status.state {
                    ProviderState::Ready => {}
                    ProviderState::Locked => return Err(error(ErrorCode::Locked, "")),
                    ProviderState::SignedOut => return Err(error(ErrorCode::SignedOut, "")),
                    ProviderState::Error => return Err(error(ErrorCode::Failed, "")),
                }
                let effective = self.effective()?;
                let sight = Sight::of(&effective, who, &*self.providers);
                let name = |vault: &vendetta_protocol::secrets::Vault| VaultName {
                    id: vault.id.clone(),
                    name: vault.name.clone(),
                };
                let sees = |vault: &vendetta_protocol::secrets::Vault| {
                    agent.is_none() || sight.whole(&ask.scheme, &name(vault))
                };
                let matching: Vec<&vendetta_protocol::secrets::Vault> = status
                    .vaults
                    .iter()
                    .filter(|vault| vault.id == ask.vault || vault.name == ask.vault)
                    .filter(|vault| sees(vault))
                    .collect();
                // A save into a new `local://` vault creates it: the provider
                // lists only vaults that exist, and names the bad ones itself. An agent
                // creates none where `local://` is the coordinator's or the admin's: there
                // is nothing for the owner to approve.
                let creates = creates_vault(
                    &ask.scheme,
                    agent.is_some(),
                    self.providers.forwarded(&ask.scheme),
                    self.providers
                        .admin_serves(&ask.scheme, asker.project.as_deref()),
                );
                let created = vendetta_protocol::secrets::Vault {
                    id: ask.vault.clone(),
                    name: ask.vault.clone(),
                    writable: true,
                };
                let chosen = match matching.as_slice() {
                    [] if creates && sees(&created) => &created,
                    [] => return Err(error(ErrorCode::NotFound, "")),
                    [vault] => *vault,
                    _ => return Err(error(ErrorCode::Ambiguous, "")),
                };
                if !chosen.writable {
                    return Err(error(ErrorCode::ReadOnly, ""));
                }
                let at_once = match agent {
                    None => Some(GrantedBy::Owner),
                    // A vault the admin gives this person saves only after a card.
                    Some(_)
                        if !self
                            .providers
                            .admin_serves(&ask.scheme, asker.project.as_deref())
                            && policy::selects(
                                &effective.save_vaults,
                                &ask.scheme,
                                &name(chosen),
                            ) =>
                    {
                        Some(GrantedBy::Allow)
                    }
                    Some(_)
                        if effective.yolo
                            && !self
                                .providers
                                .admin_serves(&ask.scheme, asker.project.as_deref()) =>
                    {
                        Some(GrantedBy::Yolo)
                    }
                    Some(_) => None,
                };
                match (at_once, agent) {
                    (Some(granted), _) => (
                        ask.scheme.clone(),
                        name(chosen),
                        ask.title.clone(),
                        ask.held.clone(),
                        granted,
                    ),
                    (None, None) => bail!("The owner's terminal saves at once"),
                    (None, Some(agent)) => {
                        // The owner may pick another vault agents see and the
                        // provider's session writes; the agent's first.
                        let mut vaults = vec![name(chosen)];
                        vaults.extend(
                            status
                                .vaults
                                .iter()
                                .filter(|vault| {
                                    vault.writable && vault.id != chosen.id && sees(vault)
                                })
                                .map(name),
                        );
                        let target = SaveTarget {
                            provider: status.name.clone(),
                            scheme: ask.scheme.clone(),
                            vault: name(chosen),
                            title: ask.title.clone(),
                            fields: ask.held.fields.keys().cloned().collect(),
                            vaults,
                        };
                        let open = self.open_request_for(
                            Actor::Agent(agent.clone()),
                            Vec::new(),
                            Some((target, ask.held.clone())),
                            &Ask {
                                reason: ask.reason.clone(),
                                ..Ask::default()
                            },
                            vec![Scope::Once],
                            agent.title.as_deref().unwrap_or("An agent"),
                        )?;
                        let (vault, held, granted) = self.saved_after(open, until, stop)?;
                        (
                            ask.scheme.clone(),
                            vault.unwrap_or_else(|| name(chosen)),
                            ask.title.clone(),
                            held,
                            granted,
                        )
                    }
                }
            }
        };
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

    /// Waits for the owner on a save request: the vault picked, the held
    /// values (taken, so they are saved once), and how it was granted.
    pub(crate) fn saved_after(
        &self,
        open: Open,
        until: Instant,
        stop: &AtomicBool,
    ) -> Result<(Option<VaultName>, Held, GrantedBy)> {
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
        let granted = asked.granted.unwrap_or(GrantedBy::Owner);
        // The save grant the decision gave must stand (not revoked or
        // expired), and is used up here, before the provider is called.
        if let GrantedBy::Grant { grant } = &granted {
            let now = now_ms();
            let stood = self.with_store(|store| {
                let stands = store.grants.iter().any(|found| {
                    found.id == *grant
                        && found.access == Access::Save
                        && found.expires_ms.is_none_or(|end| end > now)
                });
                if stands {
                    store.grants.retain(|found| found.id != *grant);
                    store.save_grants()?;
                }
                Ok(stands)
            })?;
            if !stood {
                self.requests.take_held(&id);
                return Err(error(ErrorCode::Expired, ""));
            }
        }
        let held = self
            .requests
            .take_held(&id)
            .ok_or_else(|| error(ErrorCode::Expired, "its values were saved already"))?;
        Ok((settled.vault, held, granted))
    }
}

/// A save's own bounds: a title, 1 to 8 fields of at most 16 KiB each.
pub(crate) fn check_save(ask: &SaveAsk) -> Result<()> {
    ensure!(
        !ask.title.trim().is_empty()
            && ask.title.len() <= 256
            && !ask.title.chars().any(char::is_control),
        "A save's title is 1 to 256 bytes, no control characters"
    );
    ensure!(
        (1..=MAX_REFERENCES).contains(&ask.held.fields.len()),
        "A save names 1 to {MAX_REFERENCES} fields"
    );
    for (name, value) in &ask.held.fields {
        ensure!(
            !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control),
            "A field's name is 1 to 64 bytes"
        );
        if value.expose().len() > vendetta_protocol::secrets::MAX_VALUE {
            return Err(error(ErrorCode::TooLarge, ""));
        }
    }
    ensure!(
        ask.held.note.as_ref().is_none_or(|note| note.len() <= 1024),
        "A note is at most 1,024 bytes"
    );
    Ok(())
}
