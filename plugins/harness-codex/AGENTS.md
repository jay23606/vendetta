# Codex harness

Hooks: `$CODEX_HOME/hooks.json`; titles: `session_index.jsonl` beside `sessions/`.

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- A hook records no prompt, answer, tool name, or tool argument, and never reports another
  thread's event. Sub-agents are read from their rollouts, never written.
- A terminal of the shared `codex app-server` shows the conversation its title names among
  those the server lists; its port tells a nameless one, its footer another's.
  Unsure is none. Never start, stop or configure the server.
- Installing keeps every hook it did not write and replaces Vendetta's.
- install.sh points the hooks at this binary before it replaces `vendetta`: a hook must never
  fail, since a PreToolUse hook that exits 2 blocks the call.
- Only an empty composer with the keys is typed into, on both versions, by its cells and
  cursor (`composer.rs`); all else is refused and the owner sees it as a card.
  `view.rs` words the card, and never decides whether something is open.

## Validation

By hand, not in the gate: `tests/codex_unblock.py`, `tests/codex_server.py`.
