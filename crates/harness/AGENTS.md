# Harness contract

Rules for `crates/harness` and the `plugins/harness-*` serving it; calls: `docs/protocol.md`.

- A harness plugin never reads or writes another plugin's files; a target's folder comes from
  `tools_register`.
- Registration lives in the harness's user config or an extension, never launch arguments.
- Codex loads no folder in place: its skills are links in `~/.codex/skills`, and a link into
  a target's folder is the registration's marker.
- Where `tools_register` and `tools_import` write is one home per harness plugin: the user's, or
  `VENDETTA_TEST_HARNESS_HOME` (`tools_import::test_home`, set for every owned worker by
  `tests/fixtures/own_folders.py`, which first asks each plugin binary `tools-home` and refuses a
  stale one). `tests/run.py` hashes the real configs before and after a run
  (`tests/fixtures/real_harness.py`) and fails it naming a changed file.
- `Served` (`real_home.rs`) refuses `tools_register` and `tools_import` removal for a person's worker
  (`VENDETTA_PERSON`) and for a temp or nested state folder, unless the test home is set; new config
  writes stay behind it.
