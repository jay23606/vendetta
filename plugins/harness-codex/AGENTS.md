# Codex harness

Hooks: `$CODEX_HOME/hooks.json`; titles: `session_index.jsonl` beside `sessions/`.

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- A hook records no prompt, answer, tool name, or tool argument, and never reports another
  thread's event. Sub-agents are read from their rollouts, never written.
- A terminal of the shared `codex app-server` shows the conversation its title names among
  those the server lists; its port tells only a nameless one. Unsure is none: nothing is
  typed. Never start, stop, or configure the server.
- Installing keeps every hook it did not write and replaces Vendetta's.
- install.sh points the hooks at this binary before it replaces `vendetta`: a hook must never
  fail, since a PreToolUse hook that exits 2 blocks the call.
- While the composer does not show, nothing is typed into Codex's pane: typed input is
  refused `terminal_prompt` and the owner sees the screen as a card. `blocker` names
  only views Codex is known to draw (a numbered picker over "Press enter to", the `/resume`
  list); any other screen holds nothing.

## Validation

Not in the gate, run by hand: `tests/codex_unblock.py`, `tests/codex_server.py`.
