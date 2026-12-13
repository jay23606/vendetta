# Plugin UI: the MCP gateway

The MCP gateway's [settings page](plugin-ui-settings.md) and tool pickers, published as
plugin `vendetta` (`src/tools/page.rs`); see the [tools plugin](../../plugins/tools/AGENTS.md).

- Owner only: a caller the owner check refuses (an agent) gets `owner_only` for the page
  and its actions before anything is looked up.
- Built from what the tools plugin reports (names, states, tool names, other workers'
  catalogs), never a server definition or token; rebuilt every second while the plugin
  runs (`src/worker/own_ui.rs` `republish`).
- `mcp-gateway`: this worker's servers (Remove only on ones added here), Add a server,
  other workers' gateways while joined, and a row per target opening its picker.
- `tools-TARGET` pickers are built on request (`on_demand` prefix `tools-`, kept while
  opened in the last 10 min): `_everyone`, `_host`, `PERSON`, `_project-NAME`. A server's
  `all:SERVER` switch (an `mcp:` entry, new tools included) locks its tool switches on.
  Skills from other workers are `NAME@WORKER`; one that can't be shared is locked.
- The apps reach a person's or project's picker from its Sharing list while `mcp-gateway`
  is published; a person's project has none.
- Opening any of these pages makes the tools plugin browse: each local server once
  (sessions closed after) and every other gateway asked for all it offers, skills too.

| Action | Args | Does |
|---|---|---|
| `toggle` | `{to, what}` | `sharing_set` with `on` opposite to the store's now |
| `add_server` | fields `{name, url, token}` | appends `[plugins.tools.upstreams.NAME]` with `token = { secret = … }` to the running config, the rest as written; refuses a taken name, a non-https URL (http only to this computer), a token not `SCHEME://VAULT/ITEM` |
| `remove_server` | `{name}` | removes a table added here |

Mocks draw the builder's samples (`web/mock/fixtures/tools/`); a stale fixture fails its
test with the refresh command.
