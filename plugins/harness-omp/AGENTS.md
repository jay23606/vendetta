# omp harness

Rules for `plugins/harness-omp`.

## Files

- `integrations/omp.ts`: the extension. It imports `./.vendetta/interactive.ts`, which
  `install` writes beside it from the harness SDK (`install::interactive_helper`, shared with
  OpenCode). Bun tests resolve it to `tests/interactive-helper.ts`; live tests lay the
  extension out as installed (`tests/fixtures/omp_extension.py`).
- `src/talk.rs`: a voice call's model, one omp in RPC mode per call.
- What records say of turns and tool calls is `crates/omp-records`, shared with the worker's
  fixture harness. The worker's own tests use that fixture (`crates/layers-testing`), not omp.
- `integrations/master`: the Master's launcher, an isolated YOLO omp profile that starts the
  auth broker (systemd, or launchd via `integrations/dev.vendetta.auth-broker.plist`).

## Behavior to preserve

The owner's rules: change them only when asked; add new ones here.

- A root session's system prompt gets the `vendetta` skill line and the owner's workflows
  (`vendetta workflow mine`, at most every 30 s, last text kept on a failed read) in
  `before_agent_start`; a task agent's gets neither.
- A final reply with dead `vendetta://` links is sent back once per turn from `session_stop`
  (`vendetta agent check-links`, 3 s, failure passes) with `willContinue`; the reader skips
  that final. A written `vendetta.toml` is checked (`vendetta project check`, 3 s, failure
  silent); its error is added to the tool's result.
- Every async job (tasks, bash, eval) keeps a finished turn running until it ends, published
  as `background`. Jobs name no process, so servers cannot be told apart and count.
- A selector or view in omp's terminal never holds a message (it goes natively); a slash
  command (typed) is refused while one covers the editor (`/tree`'s Enter switches the
  session). `blocker` names only omp's titled selector frame closed on the last line.
- Send now aborts only while `hasPendingMessages()` still counts a queued message, checked
  and aborted with no await between; a turn that took it is refused as `taken`.
- Only the owner makes approval decisions. For the root's permission dialog
  (`answer_agent_approval`), the extension wraps its UI's `approve` and offers a prompt only
  while it is the root's one open approval and its `Allow tool:` line and reason match, with
  the input from `tool_call`; it closes omp's dialog as `once` or `deny`. Others stay the
  terminal's.
- Plan review is a native question, `plan`: title and plan (first 48 KiB), an option per
  choice but Refine, whose feedback is the owner's words; answered via `resolvePlanReview`.
  Prompts wait while it is open.
- Limits: omp's `authStorage.usage.reports()` for the session's account, read at start and
  turn end, written by provider to `omp-limits.json`, never an email or account id. A turn
  ended on a usage limit asks again (`invalidate`) and records `limit_resets_ms`.
- A refused login (never a usage limit) at turn end reads `auth_failed` until the next turn.
- A deploy that rewrites the extension: `inspect` reports `replaced` (digest differs, editor
  empty) and the worker (`agents::restarts`) restarts the agent once idle a minute with no
  question open, once per process. omp cannot restart itself.
- Model and effort change natively (`ctx.models.resolve`, `setModel`, `setThinkingLevel`),
  even mid-turn and outside tmux; refused while a question or approval is open.
- Titles: in tmux the pane title stands. Outside, the worker asks the harness for the title
  of the transcript omp holds open (`<time>_<id>.jsonl`), again when it changes, at most every
  5 s: omp rewrites an empty title slot in place once it names the conversation.
- `--vendetta-name=NAME` (one token) is given to a new root session once with
  `setSessionName`, unless it has a name.
- The model picker: `ctx.models.list()` at each start, kept per login and source in
  `omp-models.json` (512 each); `anthropic` is Claude, `openai-codex` ChatGPT, `google-*`
  Google, the rest `native`. A routed provider's list is the coordinator account's. A session
  replaces only its own logins' lists, an empty one too. Each list names omp's default
  (`DEFAULT_MODEL_PER_PROVIDER`), which a start with no model runs
  (`agents::harnesses::login_model`).
- Central tools (`src/tools.rs`): a target's skills folder is a `skills.customDirectories` entry in
  `config.yml`, edited with `yaml-edit` so comments, order and formatting stay (tested on a config like
  the owner's), and its gateway the `vendetta` entry of `mcp.json`, never replacing an owner's server of
  that name. omp's extension can add a skills folder at load but no MCP server, hence the config.

## Shared logins

The worker gives omp sockets, never a token. Without a shared login nothing changes.

- Coordinator's Claude login: `VENDETTA_ANTHROPIC_UNIX_SOCKET` and `ANTHROPIC_BASE_URL`
  `http://claude.vendetta.invalid` (`claude_login_environment`); without the extension that
  URL resolves nowhere. `sharedClaudeLogin` routes it to the socket with Bun's `unix` fetch
  (omp's https transport bypasses `fetch`; plain http uses it) and registers an OAuth-shaped
  placeholder key, which wins over omp's stored login.
  - Usage: a `usage` provider for `anthropic` lets only `GET /api/oauth/usage` out on the
    socket; its `supports` puts the placeholder in so omp never refreshes a stored login first.
  - Models: `fetchDynamicModels` for `anthropic` replaces omp's discovery (which uses a fetch
    taken before extensions load) and lets only `GET /v1/models` out; bundled models stay; a
    failed read throws so omp keeps what it has.
- Coordinator's Google login: `VENDETTA_GOOGLE_UNIX_SOCKET` (`agy.sock`). `sharedGoogleLogin`
  registers `google-antigravity` at `http://google.vendetta.invalid` with a placeholder token
  and the project `loadCodeAssist` names (3 s, else empty); omp waits for it before its session
  starts. omp's Gemini CLI and API-key providers keep their own logins.
- Sandboxes: the image pins omp by version and checksum, keeps omp's folder in the state volume
  (`PI_CODING_AGENT_DIR`, installed each start), and launches it with the same variables on
  `/run/vendetta-link/claude`; `VENDETTA_CLAUDE_PROXY=own` gives none. The image build checks
  it (`proxy_check.rs` `check_omp`).

## Validation

`bun install --frozen-lockfile --ignore-scripts`, then `bun test tests/omp.test.ts`;
`cargo test -p vendetta-harness-omp`. Integration tests run at Deploy, not in the gate:
`python3 tests/run.py --tier deploy FILE...` lists those a change needs; run them by hand
through `tests/slot --integration`.
