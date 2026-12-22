# Plugin UI: the dashboard

`plugins/dashboard/src/page.rs`: page `overview`, subpage `projects`, and
`nav` `overview` (`home`, advanced mode, `badge` agents needing you). Subscribes to `agents`,
`project_files`, `tasks`, `projects`, `pins`, `ui_calls`; reads `overview`, `teams`, `list_projects`,
`pins` (>=300ms, 1m poll).

- **Lanes**: split by `vendetta_protocol::overview::lanes` and sorted by
  `vendetta_protocol::overview::json_order_key` (newest reply first, tie-break activity).
- **Keys**: `agent:KEY` (`PREFIX#` + 16-hex FNV-1a hash when >200B); `team:HASH` hashes manager+member.
- **Show muted** (`muted`, option `show`, default off): muted agents set
  `only: {muted: [show]}`, hidden per device until it is toggled.
- **Put away** (`away`, option `show`, facet style `line`): messaging alone knows the chats the
  owner snoozed or settled, so it alone decides (`plugins/app/src/app_server/put_away.rs`): their
  cards get `only: {away: [show]}`, and it words `away:show`/`away:hide` and counts the rest. The
  dashboard marks what to count: a card's `lane`, `awake` on the header, `lanes`, both lines and a
  project's row, `badge_chats` on the nav entry. The chooser draws the page without it.
- **Teams**: idle working-tree manager shows `team_working` in Working; Show team filters
  `{filter: {team: [KEY]}}` (`team` facet lists ancestors).
- **Projects page** (`projects`, from header/strip/coming): lists `list_projects`, `pins`, lane
  counts, `vendetta.toml` notices; actions: `New agent here`, `Pin/Unpin` (`pin_project` -> `set_pin`), `Open`.
- **Strip**: one thing a part, then `+N`.
- `notice:worker`: shown when `replaced_binary` is set. Resources: `strip:resources`, `Hosts`,
  `notice:resources:HOST:KIND` (>=10s summary).
