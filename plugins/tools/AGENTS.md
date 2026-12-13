# Tools: skills and the MCP gateway

Rules for `plugins/tools` (the admin's skills and MCP tools for sandboxes and people),
`src/tools/`, and the reloads in `plugins/harness-claude/src/shared.rs`. The Claude login is
the Claude proxy's (`plugins/claude-proxy/AGENTS.md`).

## Where things live

- Who gets what: the sharing store (`people::sharing`, `docs/dev/people.md`); picks are
  `mcp:NAME` (whole server, later tools too), `tool:SERVER/TOOL`, `skill:NAME`.
- `plugins/tools/src/share/`: reading the admin's inventory, secret scanning, delivery to each
  target's sideloaded plugin, `oauth.rs`, `bridge.rs` (a server run as the admin), and
  `reload.rs`. `src/gateway/`: the MCP gateway; `fleet.rs` chains gateways.
- `claude-shared` service (`plugins/harness-claude/src/shared.rs`): sessions' reloads and own
  names in a sandbox; the hand-off to every sandbox on a host.
- Fleet chaining on the worker: `src/tools/fleet.rs`; on the coordinator: `coordinator::tools`.
- Pages: `src/tools/page.rs` (`docs/dev/plugin-ui-tools.md`).

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

### What a target sees

- One MCP server, `vendetta`, listing only the tools allowed for it. A tool keeps its own
  name; only a clash prefixes it (`SERVER__TOOL`, another gateway's `WORKER__SERVER__TOOL`).
  A name once given sticks while the tool stays allowed: a later clash prefixes the newcomer,
  so nothing is renamed under a running session.
- Changes reach sessions as `notifications/tools/list_changed`, never a reload. An unreachable
  upstream keeps its last tools listed; a call says "SERVER couldn't start on ADMIN's side".
  Tools only: no resources or prompts.
- Each Claude session's connection starts its own upstream session at its first call and ends
  it with itself, so stateful servers keep state per session.

### Sharing and secrets

- Nothing is shared until the sharing store gives it to Everyone, a person, or a sandbox
  project. A shared server runs as the admin, on the admin's side, reached only through the
  target's gateway socket; its command, arguments, environment, URL, and headers never leave
  `vendetta-tools`.
- A skill with a credential-named file or secret-shaped content is never shared.
- An HTTP server the admin signed in to with Claude is reached with the admin's stored
  `mcpOAuth` token: the one exception to never writing Claude's credentials file. `oauth.rs`
  renews it when due under Claude's own locks (`mcp-refresh-KEY.lock.lock`, then
  `.storage-write.lock`), re-reading first so a token Claude renewed wins, and writes back only
  that entry. The token never reaches a target, a log, or an error. Not signed in or refused:
  "Needs sign-in on your side" in the picker, "couldn't start" for the target.
- `headersHelper` runs one at a time, its process group ended at 30 s, and after a failure
  pauses (15 s doubling to 5 min), so a slow password manager is not asked per connection.
- Whom a call is for is the gateway's word alone: the bridge names its agent with its
  `secret_caller` token (a sandbox's signed by its host), the worker confirms it is a live
  agent of that target (`tools_caller`), and only then do calls to an HTTP server on loopback
  carry `X-Vendetta-Caller`. Never the admin's headers, another gateway, or off-host. A refused
  token leaves calls with none.
- A person's own skill or server of the same name wins in their sandboxes; the host's Claude
  folders are the admin's, never a person's.

### Fleet

- Another worker's or the coordinator's gateway is an upstream (`mcp:SERVER@WORKER`,
  `tool:SERVER@WORKER/TOOL`, `skill:NAME@WORKER`, `@coordinator`), picked on the consumer's
  side alone. A gateway offers its own servers and skills (unless `offer = false`), never what
  it chains. A server runs where its definition and sign-in are; other gateways see only tool
  lists, arguments, results, and skill files. The coordinator joins a worker's pipe only to
  another enrolled worker's gateway or its own, writing the consumer's name first.
- An offline provider keeps its last tools and skills listed; a call says "TOOL: WORKER is
  offline". A worker's own agents (`host`) take only their own entries, never Everyone's.

### Changes without restart

- Skills reach people by an idle session's plugin reload; a server's tools by `list_changed`.
  Claude lists new skills to the model only with a typed prompt, so the Mod appends one row
  (`$.session.append`, never the owner's input) naming skills that came or went, before the
  next Vendetta prompt, unless Claude listed them first.
- A deleted item serves nothing and shows gone; the store keeps it until turned off. A config
  caught half-written reads as last parsed, never empty.
- When the gateway is delivered to or taken from a target, the plugin asks
  `/reload-plugins --force` in that person's sessions that predate it, each once idle (never
  working, asking, or awaiting approval), confirmed by the Mod registering again, then one note
  in its chat; never resent, never another person's session. A session it cannot reach is
  told once to restart, never again.

## Validation

`cargo nextest run -p vendetta-tools`. Integration tests run at Deploy, not in the gate:
`python3 tests/run.py --tier deploy FILE...` lists those a change needs; run them by hand
through `tests/slot --integration`.
