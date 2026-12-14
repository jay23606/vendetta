# Plugin UI: the dashboard

`plugins/dashboard` builds the Overview (`page.rs`): page `overview`, its companion
Projects subpage `projects`, and the `nav` contribution `overview` (`home`, advanced mode
only, `badge` the agents needing you). It subscribes to `agents`, `project_files`,
`tasks`, `projects`, `pins`, and `ui_calls`, and reads `overview`, `teams`,
`list_projects`, and `pins` at most every 300 ms, and each minute.

- **Lanes** (Needs you, Working, Ready, Ended today) are split by
  `vendetta_protocol::overview::lanes` (each conversation once, in its first lane), which
  messaging's status Live Activity also counts with, and sorted by
  `vendetta_protocol::overview::json_order_key` (newest last reply / finished turn first,
  ties broken by last activity so non-reply updates never jump a card mid-read).
- **Keys**: one `agent:KEY` per conversation (its key, else id). The worker refuses keys
  over 200 bytes, and the plugin would then exit on every rebuild, so a longer key is
  `PREFIX#` plus a 16-hex-digit FNV-1a hash (sandbox conversation keys are long; a
  `team:HASH` key hashes manager and member keys together).
- **Show muted** (`muted` toggle, option value `show`, off by default): muted agents and
  muted team members carry `only: {muted: [show]}` (and every card carries
  `facets.muted = [show]`), so muted cards and muted tree members stay hidden by default
  until **Show muted** is toggled on per device. Unmuted team members show both in their
  lane and inside their manager's `team:HASH` disclosure tree.
- A manager idle while its tree works has state `team_working` and sits in Working.
- A manager's card has a Show team action, `{filter: {team: [KEY]}}`; facet `team` lists
  every manager above a card, at any depth.
- **Projects page** (`projects`, linked from header button `Projects`, narrow
  `coming:projects`, and wide `strip:projects`): lists every project from `list_projects`
  with its pin state (`pins`), live agent counts per lane, `vendetta.toml` notices, and
  row actions (`New agent here`, `Pin project` / `Unpin project` via `pin_project` UI call
  to `set_pin`, and `Open project`).
- `notice:worker` (Restart the worker) shows while `overview` has `replaced_binary`.
- Resources, while that plugin runs (`resources.rs`): `strip:resources`, a "Hosts" row of
  each host's figures opening the Resources page, and `notice:resources:HOST:KIND`
  notices first among `notices`; read from the `resources` service's `summary` at most
  every 10 s.
