# Plugin UI: the dashboard

`plugins/dashboard` builds the Overview (`page.rs`): page `overview`, subpage `projects`, and
`nav` `overview` (`home`, advanced mode, `badge` agents needing you). Subscribes to `agents`,
`project_files`, `tasks`, `projects`, `pins`, `ui_calls`; reads `overview`, `teams`, `list_projects`,
`pins` (>=300ms, 1m poll).

- **Lanes**: split by `vendetta_protocol::overview::lanes` and sorted by
  `vendetta_protocol::overview::json_order_key` (newest reply first, tie-break activity).
- **Keys**: `agent:KEY` (`PREFIX#` + 16-hex FNV-1a hash when >200B); `team:HASH` hashes manager+member.
- **Show muted** (`muted`, option `show`, default off): muted agents/members set
  `only: {muted: [show]}`, keeping them hidden per device until **Show muted** is toggled.
- **Teams**: idle working-tree manager shows `team_working` in Working; Show team filters
  `{filter: {team: [KEY]}}` (`team` facet lists ancestors).
- **Projects page** (`projects`, from header/strip/coming): lists `list_projects`, `pins`, lane
  counts, `vendetta.toml` notices; actions: `New agent here`, `Pin/Unpin` (`pin_project` -> `set_pin`), `Open`.
- **Strip**: a part names one thing and counts the rest (`+2`). A schedule to check is "Paused".
- `notice:worker`: shown when `replaced_binary` is set. Resources: `strip:resources`, `Hosts`,
  `notice:resources:HOST:KIND` (>=10s summary).
