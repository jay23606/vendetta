# Plugin UI: settings

What the `settings` slot ([Plugin UI](plugin-ui.md#slots)) opens. A contribution is
`{id, slot: "settings", label, icon, badge?, order?, modes?, on: {page}}`; `badge` counts
what waits for the owner there. iOS and the web list them after the app's own entries;
the chooser on its Settings page ([Chooser: secrets and Settings](chooser-secrets.md)).

## A settings page

A document: no `lanes`, `filter_bar`, or `agent`. A `header` (`subtitle` one line of
state) and `section`s of `toggle_row`s, `button`s, captions, `notice`s, `empty`, and
read-only `list`s of `row`s.

- Clicks are `{action}` with published args, or `{page}`; no context.
- A switch shows busy until its call answers and the next patch shows the change.
- The page is the same on every device and changes only when what it shows does: times
  are spans the app words, never text the worker rewrites each minute.

## Where a value comes from

A `toggle_row` bound to a config key carries `source` (`SettingSource`): `default` (shows
nothing), `coordinator` (`shared.toml`, "From coordinator"), or `here` (config.toml, "Set
here"). An app that doesn't know it shows nothing.

On a joined worker the row gains actions, `args: {key}` (dotted key):

- **Override here** (`override_here`, on a `coordinator` value): copies it into config.toml.
- **Reset to shared** (`reset_to_shared`, on a `here` value the shared layer also has):
  removes this worker's own.

Neither starts or stops a plugin: when moving a key makes or removes a plugin's table,
`enabled` is written with its current state (`keeping_plugins`). So Override here on a
plugin off only because the shared table lacks `enabled` writes `enabled = false`, which
then beats a later shared `enabled = true`.

Flipping a switch on a worker writes its config.toml; workers never change the shared
layer. On the coordinator's own Settings (its paired app, relayed as `coordinator-app`) a
plugin's or workflow's switch writes coordinator.toml's untargeted `[[shared]]` entry: the
relay reads the key from its app's own `ui_call` (`expected_flip`), the relay worker
answers `{shared_set: {key, value}}` without applying it, and the relay applies only a
boolean for that same key (`apply_flip`). Override here and Reset to shared are refused
there (`shared_only`).

## The worker's settings pages

Published as plugin `vendetta` and answered by the worker ([Secrets](plugin-ui-secrets.md),
Plugins `src/plugins/install/page.rs`, Workflows `workflows::page`, [MCP
gateway](plugin-ui-tools.md)):

- Reading one (`ui_page` and patches) takes its data methods' check; refused callers get
  `owner_only`.
- An action runs as the caller with the methods' own checks. A supervised plugin is never
  the owner, so a plugin an agent adds to config can't press a switch.
- Building one never calls a plugin: it reads what the worker holds, rebuilt in a watched
  loop, so `ui_page` and `ui_call` never wait on a provider.
- Plugins page fleet installs: only the coordinator's own app may confirm "Install for
  every worker"; elsewhere it is refused.
- The apps' mocks serve fixtures the Rust builders write; a stale fixture fails its test
  with the refresh command.
