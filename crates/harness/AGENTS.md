# Harness contract

Rules for `crates/harness` and the `plugins/harness-*` serving it; calls: `docs/protocol.md`.

- A harness plugin never reads or writes another plugin's files; a target's folder comes from
  `tools_register`.
- Registration lives in the harness's user config or an extension, never launch arguments.
- Codex loads no folder in place: its skills are links in `~/.codex/skills`, and a link into
  a target's folder is the registration's marker.
