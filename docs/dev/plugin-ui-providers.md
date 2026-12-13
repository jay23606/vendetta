# Plugin UI: providers

What a person connects, and what the admin shares, as [plugin UI](plugin-ui.md).

## Slots

| Slot | Where | Click context |
|---|---|---|
| `connections` | Settings → Connections (both modes): each page (`on: {page}`) inline by `order`, under "Yours" or "From the admin" by its `provider`'s `origin` | `{secret}` from a secret flow's `submit` |
| `new_project` | New project, a source each; `on: {action}` replies `{items: [{id, title, subtitle?, private?, updated_ms?, clone_url}], cursor?}` | `{query?, cursor?}` |
| `people` | The admin's People: per person (and `_sandboxes`), page `PREFIX-NAME` of `on: {page: PREFIX}`, built on request; `inline: true` draws it in the card (nothing when childless), else a row opening it | none |

## Elements

| Kind | Fields |
|---|---|
| `provider` | `name`, `description?`, `icon` (`{symbol}` or a PNG/SVG data URL `{image}`), `origin` (`own`, `admin`), `state {status, account?, detail?, flow?}`, `actions: [{id, on}]`, `items?` ([app protocol](../app-protocol.md#providers)) |
| `toggle_row` | `title`, `detail?`, `status?`, `tone?`, `value`, `locked?` (disabled, `status` says why), `busy?` (spinner, disabled), `on?` (no switch without it), `ask?`, `confirm_off?`, `source?` ([settings](plugin-ui-settings.md#where-a-value-comes-from)), `spans?` (after `status`), `actions?: [{label, icon?, pressed?, aria?, on, ask?}]` |

### Ask

`ask` (on a `button`, `toggle_row`, or row action): `{title?, text, note?, cancel?,
choices: [{label, style?, on?}], fields?}`. Each choice runs its own `on` (`ui_call` with
`choice`, and `item` for an action); one without `on` closes.

- `fields` (≤ 4, lowercase-word ids): `{id, label, placeholder?, value?}` one line ≤ 2,000
  chars; `kind: "multiline"` keeps newlines, ≤ 16,384; `kind: "toggle"` a switch sent as
  `"true"`/`"false"`. Sent as `context.fields {ID: text}`.
- The worker checks prefills (a node's 16 KiB excludes multiline ones) and answers by the
  kinds the ask declares, the rest of the context ≤ 4 KiB; messaging checks a device's
  send the same way.
- An app meeting an unknown field kind shows only the words and Cancel ("Update the app
  to answer this."), so no choice sends what it couldn't show. New kinds need no version.

## Who publishes what

- GitHub (`plugins/github`): `github` (`connections`) and, while connected, `github-source`
  (`new_project`).
- On a person's worker, plugin `vendetta` (`people::connections`) publishes a
  `connections` contribution and page per thing the admin gives them, rebuilt every 2 s,
  published only when changed.
- `set_providers` keeps only a plugin's `git_host` and `inherit`; `instances` carries no
  `providers`.
- On the admin's worker, plugin `vendetta` contributes `given` (`people`, `inline`) and
  builds `people-NAME` on request: a `toggle_row` per capability (`claude-login`,
  `git-proxy`, `services`, `master`; `confirm_off` for the Master; `busy` while an update
  job for that person runs). Flipping runs `share {capability, on}`, which starts
  `instance update NAME --…` as a job and answers at once.

## Security

- A `connections` call may come from an agent: connecting is the person's to drive, CLI
  included.
- What the admin shares with people is the owner's alone: the worker answers its own
  nodes for the owner only, and the Claude proxy refuses a caller without `owner`.
- Messaging passes a device's `secret`, `query`, and `cursor` as bounded text and keeps
  none of it.
