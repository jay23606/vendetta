# Harness contract

Rules for `crates/harness` and the `plugins/harness-*` serving it; calls: `docs/protocol.md`.

- A harness plugin never reads or writes another plugin's files; a target's folder comes from
  `tools_register`.
- Registration lives in the harness's user config or an extension, never launch arguments.
- A title query names a conversation; its path is only a hint, what the agent holds open. The
  harness finds the conversation by id when the hint is not its transcript, and answers which
  files' changes ask again.
- Codex loads no folder in place: its skills are links in `~/.codex/skills`, and a link into
  a target's folder is the registration's marker.
- Where `tools_register` and `tools_import` write is one home per harness plugin: the user's, or
  `VENDETTA_TEST_HARNESS_HOME` (`tools_import::test_home`, set for every owned worker by
  `tests/fixtures/own_folders.py`, which first asks each plugin binary `tools-home` and refuses a
  stale one). `tests/run.py` hashes the real configs before and after a run
  (`tests/fixtures/real_harness.py`) and fails it naming a changed file; what the owner's own
  worker registers there (into `$HOME/.local/state/vendetta/tools/host/`) is left out.
- `tools_register` with nothing new writes nothing: entries keep their place and an unchanged
  file is not rewritten (the conformance check compares inodes and times).
- `Served` (`real_home.rs`) refuses `tools_register` and `tools_import` removal unless the worker's state
  folder is exactly `$HOME/.local/state/vendetta` (never a person's worker, `VENDETTA_PERSON`) or the test
  home is set; the refusal shows in `vendetta tools status`. New config writes stay behind it.
- `models` never waits: `listing::Keeper` renews a stale list behind the answer, and a failure
  keeps the last. It runs a harness only through `probe`, where `real_home::owners_own`.
- Every file a harness writes is the owner's or Vendetta's own (`config_edit::Whose`): the owner's
  keeps one backup, `NAME.vendetta.bak`, replaced each time; Vendetta's own keeps none, and
  `install_extension_file` removes the `NAME.<millis>.bak` piles older installs left.
