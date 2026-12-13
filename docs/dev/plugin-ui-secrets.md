# Plugin UI: secrets

The Secrets settings ([Secrets](plans/secrets.md#surfaces)): a [settings
page](plugin-ui-settings.md) the worker publishes as plugin `vendetta`
(`crates/secrets/src/page.rs`), contribution `secrets` (`badge` 1 while a config change
waits for the owner).

- Built from the store and the providers' status as last read (each minute and on each
  `secrets` event); published only when changed.
- Reading it takes `secret_audit`'s check: the owner's terminal or an `approves_secrets`
  plugin; others get `owner_only`.
- Never a secret value. A `{ command = [...] }` credential shows "Read by a command in
  config", never the command. Vault items are read through the owner's search, ≤ 50 per
  provider.
- **Waiting for you** must name everything Confirm applies: YOLO on; each vault or save
  vault added (`SCHEME://*` as "every vault"); each allow entry the confirmed config lacks,
  with field and projects (so one that lost its field or projects shows); each filler
  added; each `new` reference with its command (also new when only the command changed);
  each unconfirmed provider and its command.
- Activity titles use the page's own words; spans name who, how, the program, the agent's
  reason (quoted, `faint`), and the outcome; `alarm` for refusals and failures; ≤ 100.
- Synced credentials (joined workers only) come from the coordinator each minute and on
  change; copies are kept while it is unreachable.

## Actions

Each runs as the caller (found from the connection's peer, as the `secret_*` methods do)
with the named method's check. Agents and plugins without `approves_secrets` are refused;
only the owner's terminal and the app plugin change policy. No action calls a provider.

- A policy switch is one edit of the apps' policy under the store's lock, never read then
  replace, so two devices' presses both apply.
- Config and the apps' policy add up; a switch config holds is `locked` ("in config"), so
  the apps can't undo what config sets.

| Action | Args | Does (check) |
|---|---|---|
| `confirm` | `{hash}` | `secret_policy_confirm`; `changed` if config moved since |
| `revoke` | `{grant}` | `secret_revoke` |
| `agents_see` | `{scheme, vault, name, on}` | `secret_policy_set`: on adds `SCHEME://ID` to `agent_vaults`; off removes every selector naming the vault (id or name) from `agent_vaults` and `save_vaults`, and expands `SCHEME://*` to the provider's other vaults |
| `save_vault` | same | the same for `save_vaults` |
| `yolo` | `{on}` | `secret_policy_set` |
| `allow_remove` | `{item, projects}` | `secret_policy_set` |
| `approvals` | `{platform, on}` | `secret_policy_set`: off writes `PLATFORM = false`, on removes the entry |
| `synced_approve` | `{name, worker}` | `secret_policy_set`'s check; `credential_approve` re-wraps the key for that worker |
| `proton_pass_on` | `{}` | `secret_policy_set`'s check; appends `[plugins.proton-pass]` to config.toml if absent, keeping the rest as written |
