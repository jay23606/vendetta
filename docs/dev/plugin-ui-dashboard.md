# Plugin UI: the dashboard

`plugins/dashboard` builds the Overview (`page.rs`): page `overview` and the `nav`
contribution `overview` (`home`, advanced mode only, `badge` the agents needing you). It
subscribes to `agents`, `project_files`, and `tasks` and reads `overview` and `teams` at
most every 300 ms, and each minute.

- **Lanes** (Needs you, Working, Ready, Ended today) are split by
  `vendetta_protocol::overview::lanes` (each conversation once, in its first lane), which
  messaging's status Live Activity also counts with.
- **Keys**: one `agent:KEY` per conversation (its key, else id). The worker refuses keys
  over 200 bytes, and the plugin would then exit on every rebuild, so a longer key is
  `PREFIX#` plus a 16-hex-digit FNV-1a hash (sandbox conversation keys are long; a
  `team:HASH` key hashes manager and member keys together).
- **Top level** (`level` toggle, value `top`): each lane shows agents with no manager with
  a card, and those needing you. A manager's card holds its direct members' `team:HASH`
  nodes, which carry `only: {level: [top]}` so trees show in Top level alone, with the
  same facets, search, and answers as the member's card. A member with no live or ended
  card is left out.
- A manager idle while its tree works has state `team_working` and sits in Working.
- A manager's card has a Show team action, `{filter: {team: [KEY]}}`; facet `team` lists
  every manager above a card, at any depth.
- `notice:worker` (Restart the worker) shows while `overview` has `replaced_binary`.
- Resources, while that plugin runs (`resources.rs`): `strip:resources`, a "Hosts" row of
  each host's figures opening the Resources page, and `notice:resources:HOST:KIND`
  notices first among `notices`; read from the `resources` service's `summary` at most
  every 10 s.
