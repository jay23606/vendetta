# Codex harness

Rules for `plugins/harness-codex`. Hooks go in `$CODEX_HOME/hooks.json`; titles come from
`session_index.jsonl` beside `sessions/`.

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- A hook records no prompt, answer, tool name, or tool argument, and never reports another
  thread's event. Sub-agents are read from their rollouts in memory, never written anywhere.
- Installing hooks keeps every hook it did not write and replaces Vendetta's earlier ones.
- install.sh points the hooks at this binary before it replaces `vendetta`: a hook must never
  fail, since a PreToolUse hook that exits 2 blocks the call.
- While the composer does not show, nothing is typed into Codex's pane: typed input is
  refused `terminal_prompt` and the screen is mirrored to the owner as a card. `blocker` names
  only views Codex is known to draw (a numbered picker over "Press enter to", the `/resume`
  list); any other screen holds nothing.

## Validation

`cargo test -p vendetta-harness-codex`. Integration tests run at Deploy or nightly
(`tests/codex_unblock.py`), not in the gate: run them by hand when you change this.
