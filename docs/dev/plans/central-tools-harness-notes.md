# Per-harness notes for skills-and-tools.md

For each harness: how a target's folder (`.claude-plugin/plugin.json`, `skills/NAME`, `.mcp.json`) is
registered, where `import` reads, and when a running session sees a change. Versions are the ones
checked on 2026-12-20. Every edit keeps other entries and formatting; removal touches only what Vendetta
added. Sessions the owner starts by hand are covered by each.

| Harness | Registered through | Import reads | Changes reach |
|---|---|---|---|
| Claude 2.1.353 | `env.CLAUDE_CODE_PLUGIN_DIRS` in `settings.json` (`:`-joined; the folder loads in place as plugin `shared`, skills `shared:NAME`, its `.mcp.json` the gateway) | `skills/` in the config folder; `mcpServers` in `.claude.json` | Tools by `list_changed`; skills by the idle-session plugin reload, else the next session |
| omp 18.12.6 | `skills.customDirectories` in `~/.omp/agent/config.yml`; `mcpServers.vendetta` in `~/.omp/agent/mcp.json` | `~/.omp/agent/skills`; `mcp.json` | The next session |
| Codex 0.153.4 | Links `~/.codex/skills/NAME -> TARGET/shared/skills/NAME` (the link is the marker); `[mcp_servers.vendetta]` in `config.toml` | `~/.codex/skills` (not `.system`); `[mcp_servers]` | The next session |
| OpenCode 1.17.7 | Vendetta's plugin adds the folder to `skills.paths` and the gateway to `mcp` in its `config` hook, from `plugins/.vendetta/tools.json` | `skills/` in its config folder; `mcp` in `opencode.json[c]` | The next start (OpenCode loads config once) |
| Antigravity 1.6.0 | Links in `~/.gemini/config/plugins/vendetta/` (`skills`, `mcp_config.json`) | none (no source for the library) | The next session |

## Notes

- Claude: a hand-started session reads `settings.json` `env` before it loads plugins (checked with a real
  `claude -p` run). Another account's config folder (`CLAUDE_CONFIG_DIR`) is registered only when the
  plugin runs with that variable.
- omp: its extension (`resources_discover`) can add a skills folder at load but has no call that adds an
  MCP server, so the config entries are used. `plugin link` needs a `package.json`, which the folder does
  not have. The YAML edit keeps comments and order (`yaml-edit`).
- Codex: `skills.config` only switches a skill on or off, and `plugin add` copies a plugin into a cache, so
  neither loads a folder in place. omp reads `~/.codex/skills` only with `skills.enableCodexUser`
  (default off); with it on, a skill that reaches omp through its own registration and a Codex link can
  show twice (omp 18.12.6 listed it once, matching by real path). A name the owner already has in
  `~/.codex/skills` is never replaced: it shows as a clash in `vendetta tools status`.
- Clashes, every harness: `tools_register` names the owner's own skills (by folder name in the harness's
  skills folder) and, in omp, a `vendetta` server that is not the gateway, which match the target
  folder's. Nothing is replaced or hidden. Antigravity has no folder of the owner's to check.
- OpenCode: the first start after the plugin changes waits about a minute for its npm install.
- Antigravity: the links are the only registration; the owner's own `skills` folder or `mcp_config.json`
  there is never replaced.
- Import skips Vendetta's own entries: Claude's `vendetta` Mod folder, Codex's `.system`, links into a
  registered folder, and a server named `vendetta` that is the gateway.
