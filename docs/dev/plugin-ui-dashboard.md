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
  cards get `only: {away: [show]}`, the row `away:line` their keys (`put_away`), and the header,
  `lanes`, strip, badge, Project menu and Projects page the counts and order without them. The dashboard marks what to
  count (a card's `lane`, `awake` on each such node, `badge_chats` on the nav entry); the marks
  never reach an app. Counts stay without them while they show. A muted chat is Show muted's alone,
  never on the line. A manager put away leaves even while its team works, as in By state. With none
  put away the facet goes, so a device forgets it had them shown. The chooser draws the page as the
  dashboard has it, with every chat.
- **Teams**: idle working-tree manager shows `team_working` in Working; Show team filters
  `{filter: {team: [KEY]}}` (`team` facet lists ancestors).
- **Projects page** (`projects`, from header/strip/coming): lists `list_projects`, `pins`, lane
  counts, `vendetta.toml` notices; actions: `New agent here`, `Pin/Unpin` (`pin_project` -> `set_pin`), `Open`.
- **Strip**: one thing a part, then `+N`.
- `notice:worker`: shown when `replaced_binary` is set. Resources: `strip:resources`, `Hosts`,
  `notice:resources:HOST:KIND` (>=10s summary).
