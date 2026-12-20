# The harness contract

Rules for `crates/harness`: the calls the worker makes on a harness and the SDK a harness plugin is
written with. A change to a call is a change to `CONTRACT`, `docs/protocol.md`, and the conformance run.

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- The tools plugin and the harness plugins meet only through `tools_register` and `tools_import`, with
  the worker between. No plugin reads or writes another's files; a harness plugin never learns where the
  tools plugin keeps things, only the target folder it is given (`.claude-plugin/plugin.json`,
  `skills/NAME`, `.mcp.json`).
- Registration lives in the harness's user config or Vendetta's extension for it, never in launch
  arguments, so sessions the owner starts by hand get it. Skills are never written into a folder another
  harness also scans, but for Codex's links in `~/.codex/skills` (the link is the marker).
- Config edits keep every other entry and the file's formatting (`config_edit` for JSON,
  `jsonc-parser`; `toml_edit`; `yaml-edit`). Removal touches only what Vendetta added, by marker, and
  never an owner's entry of the same name. Installing is idempotent.
- Only the owner imports: `tools_import` removes only what the owner confirmed, after the library holds
  a verified copy; a linked skill loses the link, never what it points at. A header with a literal secret
  or a variable is never returned.
- Every harness passes `conformance::tools` over a temporary config seeded with its own formats.
