# Claude

Rules for the Claude Mod (`integrations/`), its helper (`src/bridge.rs`) and installer
(`src/install.rs`), and the worker's side of native bridges (`agents::native`,
`crates/harness/src/native.rs`). Native helper status records
(`claude-native-*.json`) live in `$XDG_RUNTIME_DIR/vendetta/native/<state-key>`
(`vendetta_protocol::records_directory`, tmpfs), falling back to the state folder
only when `XDG_RUNTIME_DIR` is unavailable. A failing helper logs once to the
state folder's `native-failures.log`, cleans up its temporary file, and stays up;
between agent scans the worker re-reads only the record files named by its file
watcher (never listing the folder or rescanning on a beat alone).
`integrations/master` is the Master's launcher (no MCP servers);
`src/shared.rs` is the `claude-shared` service (`plugins/tools/AGENTS.md`).

The owner's rules: change them only when asked; add new ones here.

## Mod and helper

- Use Claude's official native Mod API, never a replacement headless client. The helper is a
  verified direct child of the exact native root process.
- Root rendering never overwrites active turns or tools; stale state never grants input or
  shutdown. Acknowledgments need native effects, not helper dispatch.
- A helper restart or stale Mod is never activity: an unknown record keeps the last state's
  time.
- Claude keeps a running Mod until its turn ends: the helper reads a Mod one release older or
  newer, ignoring unknown fields. A reloaded Mod's helper ends the one before it.
- A reloaded Mod takes up the idle loop its predecessor settled in the same process, unless
  activity came since; never at startup or resume. There, the band drawn before the start
  settled counts once it has, unless anything came since (Claude redraws it only on change).
- The Mod reports without events (an idle session may see none for days): a heartbeat binds a
  session unread at its event; its two timers re-arm each other; a heartbeat whose native call
  never settles is left behind.
- Commands expire without replay; reloads, session changes, and process replacement
  invalidate pending work.
- Persist only lifetime and ownership metadata, never question, task, or prompt contents. Task
  snapshots need complete native results; unknown is not empty.

## Status

- An open permission dialog (root's or any subagent's) reads as an approval from
  PermissionRequest until its call or turn ends; observed, never answered. A call auto mode
  runs reads running.
- A turn ending while background work it started runs reads running until that work ends; the
  owner hears it finished only then, managers at once (naming what runs) and not again. It
  still takes prompts. The helper adds background shells under Claude the Mod does not name (a
  reloaded Mod knows no earlier turns). `vendetta_harness::status` alone judges it.
- Servers do not count: a background shell whose command, or a process at most three levels
  below, holds a listening TCP socket (never Unix or UDP), after 5 s, and work again after 5 s
  without. The helper judges it from `/proc` (`vendetta_harness::serving`), never command text;
  elsewhere than Linux every shell counts. Never exempt another kind without asking the owner.
- Subagents' calls join its tool calls as a shown line only; Claude's own forks never count;
  `subagents` are display only, never the session's state.
- Cost and account limits come only from the Mod's reading of Claude's status line.
- StopFailure `rate_limit` reads limited, and `authentication_failed` or a /login request
  `auth_failed`, until the next turn; neither is continued. `login_renewed` compares the
  credentials file's time with the process start, never reads its contents.

## Prompts and commands

- After Escape in its terminal Claude drops the Mod's prompts until someone types there:
  refuse with that reason; never work around it.
- Mid-turn prompts are held in `$.state`, join the next root tool result exactly once, else
  fall to Claude's queue at turn end or reload. A known slash command is held with them, never
  joins a tool result, and runs through Claude's command API at turn end or reload, in order;
  it settles once run, or once idle-running 4.5 s with no dialog (`/compact`), what comes
  meanwhile held in order.
- An interrupted turn keeps held prompts out of refused tools' results; they run next. Send
  now only while one is held and none joined. Until that turn ends, later calls are refused
  before they start. A band above Claude's prompt shows held prompts.
- Each prompt is reported read once it joins or enters input, dropped when refused; never sent
  again. `withdraw` only while held, through the same versioned write a join races with.
- Reject remote `/new` and `/clear` before input or durable reset intent; never forward them
  as model text. Keep observing local `/clear`.
- A built-in that opens a panel never runs from Vendetta: an info-only one run bare is
  answered from what the Mod reads (`hooks/answers.js`); the rest are refused unrun.
- `/model` from an app: the Mod answers PreModelSwitch `allow` for that switch alone; other
  hooks' ask or block stands.
- Provider-tagged OMP/Claude profiles keep exact launch flags and binding identity across
  restore without moving credentials.

## Questions, approvals, dialogs

Only the owner answers. Agents, the Master, schedules, Telegram, and Discord never answer a
permission dialog or other dialog, or close a panel.

- AskUserQuestion: a note goes in `annotations[question].notes`, a multi-select's words after
  its picks; an answer it cannot take settles `invalid`, the question open. Cancelling needs a
  confirmed native abort and tool settlement.
- The main loop's permission dialog, from an app (`answer_agent_approval`, supervised plugins
  only): the Mod ends that call refused, or unrun with a one-time approval of the identical
  call made again within two minutes, only where Claude would ask. Subagents' dialogs, tools
  that need the person, and ones under a ceiling stay the terminal's.
- Never answer trust dialogs. Managed launches pre-accept trust for the git root (or
  directory) via `hasTrustDialogAccepted` under Claude's config lock (creating a missing
  `~/.claude.json`, 0600) and set `hasCompletedOnboarding` only where absent; on failure Claude
  asks. Installing never changes authentication, permission policy, trust, or other plugins.
- A command unsettled while a dialog holds Claude's keys, or sent during one, settles
  `terminal` (`terminal_prompt`), never queued.
- Dialogs the Mod did not raise (Claude's confirmations, MCP elicitations) are published as
  `dialog`, reading `input`. The owner alone answers from a chat (`answer_agent_dialog`,
  supervised plugins and the chooser) by keys: a digit, a one-field MCP form, else off the
  screen (`blocker.rs`). The worker types into the tmux pane through its pinned-pane guard, only
  once the dialog has shown 150 ms (Claude refuses keys sooner); one still open after is the
  terminal's, never typed again. Esc only on the owner's tap, or unasked on a show-only view
  (`/mcp`, settings) when the owner's message comes. Never Claude's settings.
- The Mod finds those dialogs with an empty `prompt.fill` at the caret; MCP forms open at the
  Elicitation hook and close at ElicitationResult.

## Hooks

- A final reply with dead `vendetta://` links (`check_links`, 3 s, failure passes) is sent
  back once per turn through the Stop hook; another Stop hook's block keeps its text, the
  links' after it. The reader holds each final until `turn_duration` (at most 5 s) and skips
  one sent back.
- A `vendetta.toml` written by Write or Edit is checked (`check_project_file`, 3 s, failure
  silent); its error joins the result through PostToolUse context.

## Validation

Each kind of change also runs the live Claude checks in `validation.md`: read it before you
report or merge here.
