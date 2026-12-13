# Antigravity harness

Rules for `plugins/harness-agy`: the Antigravity CLI (`agy`).

## Files

- `src/lib.rs`: agy as a harness: its declaration (launched, transcripts, quota, titles, live
  model and effort, workflows through its hooks), how its processes are told apart (`agy`, its
  subcommands excluded), resume (`--conversation ID`), `--model`/`--effort` (an id naming its effort, `gemini-4-neon-medium`, takes
  no `--effort`: the effort picks the listed id at it), the unattended
  `--dangerously-skip-permissions`, and its transcript records
  (`~/.gemini/antigravity-cli/brain/ID/.system_generated/logs/transcript_full.jsonl`: `USER_INPUT`,
  `PLANNER_RESPONSE`, `SYSTEM_MESSAGE`). `src/main.rs` runs `hook` itself, else `run`.
- `src/hook.rs`: what each hook event records of the root conversation's status and what it
  prints back to agy. `src/install.rs`: the plugin `install` writes,
  `~/.gemini/config/plugins/vendetta/{plugin.json,hooks.json}` with links (`skills`,
  `mcp_config.json`) into the tools plugin's `tools/host/shared/plugin`, and the trust a launch gives its
  folder and git root in agy's `settings.json` (`trustedWorkspaces`).
- `src/index.rs`: agy's conversation index (`antigravity-cli/conversation_summaries.db`, SQLite in
  WAL mode, written as each turn ends), each conversation's workspace and title: its transcripts
  name neither. Opened read-only, waiting at most 200 ms on agy's lock; a missing, locked, or
  unreadable index reads as no entry. The database and its `-wal` are the title's watched files;
  it declares `index_titles`, since a title lands there after the turn's last transcript write.
  `open_transcript` takes a transcript itself too: history asks for an exited one's title by it.
- `src/blocker.rs`: a picker over agy's `↑/↓ Navigate` footer, read off its screen: numbered
  options (a question, a permission prompt) as a choice, any other as its text; a screen without
  its prompt box (blank, or its "Signing in" splash) as "Starting", so nothing is typed before agy
  draws its prompt (input then is lost). Its Auto-mode
  banner ("esc to dismiss") above the prompt holds nothing.
- `src/screen.rs`: agy's layout at its prompt (conversation, `▸` queued prompts, prompt box, task
  panel, footer), read for what its hooks never say: idle once no turn and no background task
  runs, else the tasks it runs (`screen_status`); the next key of an interrupt
  (`interrupt_step`); where a typed prompt went (`typed`). Its prompt box is the lowest pair of
  rules around a `>` line, whatever is drawn under it: a narrow pane wraps the footer and cuts
  views short. A view under it with a `Keyboard:` line (`/tasks`, the `?` help) takes keys, not
  text: a panel Esc closes. `screens/`: real captures the tests read.
- `src/usage.rs`, `src/cached.rs`, `src/commands.rs`: tokens from model responses, the quota
  from `agy usage --json` and models from `agy models` (each run in the background, at most
  every 5 and 10 minutes, 20 s each), and the built-ins a message may run. While agy's token
  file holds the worker's login bridge key, `cached.rs` runs them on the bridge like agy's
  agents (`people::login_bridge`, `plugins/claude-proxy/AGENTS.md`).

## Behavior to preserve

These rules are the owner's: change them only when asked, and add new ones here, not to the root `AGENTS.md`.

- A hook never fails agy: on any failure it prints nothing. PreToolUse prints nothing ever:
  agy reads any JSON there without a `decision` as a refusal of the call.
- A subagent's events (`conversationId` other than `rootConversationId`) record nothing and get
  nothing. A status names agy's tool at most, never a prompt, answer, or argument.
- A root conversation's start gets the owner's note (the `vendetta` skill line) and its
  workflows (`agent_instructions`) as a system message; each turn's first model call gets them
  again only when their digest changed, kept in the conversation's
  `scratch/.vendetta-workflows`.
- A turn's Stop with work still running (`fullyIdle` false) reads running; agy wakes the agent
  when that work ends and stops again.
- A final reply whose `vendetta://` links open nothing goes back once (`executionNum` 0;
  `continuationActive` stays false across agy's blocks); agy writes the block as a
  `SYSTEM_MESSAGE` that the reader skips the final for.
- agy runs `SessionStart` with its first prompt, not at its start, and writes its transcript
  then too: it declares `idle_until_recorded` (a process with no record reads idle, "Ready for
  a prompt", and takes a create's first prompt) and `defers_baseline`.
- Questions (`ask_question`) and permission prompts are answered from the apps off the screen
  (`blocker`), the owner alone, by the option's digit: `question_pending` stays false so the
  worker reads the dialog. agy has no event for its permission prompt, so it declares
  `screen_prompts`: a running agent quiet for a second has its tmux pane read, at most once a
  second (`agents::screen_prompts`), and reads as input, "Permission needed", while a
  numbered picker shows. An interrupt runs no hook either: one cut short mid-step
  leaves a `CANCELED` record (`src/status.rs`); otherwise the same pane reading makes it idle once
  its footer shows no turn and no task (`screen_status`), and names its background tasks while
  they run. agy may end a turn fully idle with a task still running: a quiet idle or waiting
  agent's pane is read every 10 s too, a task on it making it running, and an interrupt goes
  whenever its screen shows one, whatever its status.
- An interrupt never types Ctrl+C: agy then waits for a second one to exit, and keeps that until
  the next key. The worker types `interrupt_step`'s keys one at a time, reading the screen after
  each (`agents::screen_input`): Esc ends a turn, then `/tasks`, `k` on each running task, Esc.
  A typed prompt is confirmed on the screen (`typed`: its newest `>` prompt, a line of it where
  agy joined prompts queued behind a turn, or a `▸` queued one, cut short with `...` in a narrow pane);
  still in the prompt it gets Enter once more; else the send is an error, never `submitted`.
  Prompts queued behind a turn run as one, joined line by line (`joins_queued`): each sent
  one reads delivered by its run of lines, and the apps show no extra bubble for the joined text.
  A command (`/model`, `/effort`, from `set_agent_choice` too) shows its name alone, agy's answer
  under it: "Invalid …" makes it an error naming agy's words, never `changed`.
- A `vendetta.toml` a write tool wrote is checked (`check_project_file`, 3 s); its error
  replaces the tool's result (agy gives hooks no result to add to).

## Validation

Integration tests here run at Deploy, not in the gate; run one by hand when you change it.

`cargo nextest run -p vendetta-harness-agy`: conformance, the hook mapping and answers, the
plugin and trust writes, transcripts, the screen reader, usage. Live, with the real `agy`:
`python3 tests/agy_live.py` (hooks laid out in its own workspace's `.agents/`, an owned worker).
