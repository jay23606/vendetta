# Antigravity harness

Rules for `plugins/harness-agy`: the Antigravity CLI (`agy`).

## Files

- Transcripts: `~/.gemini/antigravity-cli/brain/ID/.system_generated/logs/transcript_full.jsonl`.
  They name no workspace or title: those come from `src/index.rs`, agy's SQLite index
  (`conversation_summaries.db`), opened read-only, waiting at most 200 ms on agy's lock; a
  missing, locked, or unreadable index reads as no entry. A title lands there after the last
  transcript write, hence `index_titles`.
- `src/install.rs`: `~/.gemini/config/plugins/vendetta/` (hooks, links into the tools plugin's
  shared plugin) and the trust in agy's `settings.json` (`trustedWorkspaces`).
- `src/screen.rs` reads agy's screen for what hooks never say; `src/blocker.rs` reads pickers;
  `screens/` holds real captures the tests read.
- `src/cached.rs`: `agy usage` and `agy models`, run in the background; while agy's token file
  holds the login bridge key they go to the bridge (`plugins/claude-proxy/AGENTS.md`).

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- A hook never fails agy: on any failure it prints nothing. PreToolUse never prints: agy
  reads any JSON there without a `decision` as a refusal.
- A subagent's events (`conversationId` ≠ `rootConversationId`) record and get nothing. A
  status names agy's tool at most, never a prompt, answer, or argument.
- A root conversation's start gets the `vendetta` skill line and workflows as a system
  message; a turn's first model call gets them again only when their digest changed (kept in
  `scratch/.vendetta-workflows`).
- A Stop with work running (`fullyIdle` false) reads running; agy wakes the agent when it ends.
- Dead `vendetta://` links go back once (`executionNum` 0; `continuationActive` stays false
  across agy's blocks); the reader skips the final for the `SYSTEM_MESSAGE` agy writes.
- A written `vendetta.toml` is checked (`check_project_file`, 3 s); its error replaces the
  tool's result (agy gives hooks none to add to).
- agy runs `SessionStart` and writes its transcript only with its first prompt, so it
  declares `idle_until_recorded` and `defers_baseline`.
- A screen without agy's prompt box (blank, "Signing in") reads "Starting": nothing is typed
  before the prompt draws (input then is lost). The Auto-mode banner holds nothing. A view with
  a `Keyboard:` line (`/tasks`, `?`) takes keys, not text; Esc closes it.
- Questions and permission prompts are answered from the screen (`blocker`) by the owner
  alone, by the option's digit; `question_pending` stays false. agy has no permission event, so
  it declares `screen_prompts`: a running agent quiet a second has its pane read at most once a
  second and reads "Permission needed" while a numbered picker shows.
- An interrupt runs no hook: one mid-step leaves a `CANCELED` record; otherwise the pane read
  makes it idle once the footer shows no turn or task. agy may end a turn idle with a task
  running, so a quiet idle or waiting agent's pane is read every 10 s too.
- Never type Ctrl+C: agy then waits for a second one to exit. Interrupt keys go one at a time,
  the screen read after each (`interrupt_step`): Esc, then `/tasks`, `k` per running task, Esc.
  The call answers after the first key; the rest run on their own thread. One that types
  nothing is refused, never an error the router keeps uncertain.
- A typed prompt is confirmed on the screen (`typed`: the newest `>` prompt, a line of a
  joined one, or a `▸` queued one, cut with `...` in a narrow pane: confirmed only when more
  `▸` rows could be it than before it was typed); still in the prompt it gets
  Enter once more; else the send is an error, never `submitted`. Queued prompts run joined line
  by line (`joins_queued`): each reads delivered; the apps show no extra bubble for the join.
- A command (`/model`, `/effort`) shows its name, agy's answer under it: "Invalid …" makes it
  an error with agy's words, never `changed`. A model id naming its effort
  (`gemini-4-neon-medium`) takes no `--effort`.

## Validation

`cargo nextest run -p vendetta-harness-agy`. Integration tests (`tests/agy_live.py`, real
`agy`) run at Deploy, not in the gate: run them by hand when you change this.
