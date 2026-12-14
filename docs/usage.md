# Usage

The **Usage** screen brings together every provider quota, shared-login split, and
session token figure Vendetta already knows or reads locally without any extra sign-in or
credentials. Turn it on with `[plugins.usage]` in `config.toml`; the worker supervises
`vendetta-usage`, and every app (**web**, **iPhone**, and the chooser's plugin tabs) shows
the same page.

## What it shows

- **Claude.** Every account seen across active agents, recent history, proxy sources,
  and local non-secret metadata in `~/.claude.json`: plan tier (`Max 20x`, `Max 5x`, `Pro`),
  5-hour and weekly percentage used, 7-day Sonnet/Opus sub-windows when present, reset
  countdowns, and proxy holder/follower status and expiry. Accounts sharing a source or
  reset window are merged so two agents on the same login do not double-count.
- **Antigravity.** Per-model-tier quotas from `harness-agy` (`Gemini Models`, `Claude and GPT
  models`, etc.) with 5-hour and weekly used fractions and reset timers.
- **Codex / ChatGPT.** Plan and credit status alongside 5-hour and weekly limit windows
  reported by active or recent Codex sessions.
- **omp.** Provider rate-limit windows recorded by `harness-omp` in
  `$XDG_STATE_HOME/vendetta/omp-limits.json`, automatically dropping expired windows.
- **Shared logins.** How the owner's Claude proxy logins (`own` and `coordinator` sources)
  are shared across invited people and sandboxes: active requests, total tokens, percentage
  share bar, state (`Active`, `Ready`, `Granted`, `Idle`), and last-used time.
- **Top consumers.** A **Top now & today** leaderboard followed by per-project sections
  naming each agent's provider, team/manager, model, context occupancy (`ctx 62%` or `92k`),
  token breakdown (input, output, cache read, cache write, reasoning, cost when recorded),
  and last-active time. Click or tap an agent row to open its chat.

## Filtering and refresh

- Filter chips narrow providers (`Claude`, `Antigravity`, `Codex`, `omp`), projects, or
  `Live only` agents; the header search box matches across providers, accounts, people,
  teams, models, and session titles.
- Every section and header shows an **as of** / **Updated** timestamp and updates only when
  figures change (token counts are rounded to avoid unnecessary churn). The plugin subscribes
  to agent, history, team, project, proxy, people, sharing, sandbox, coordinator, and harness
  events (with a 60-second backstop for live sessions), and **Refresh** triggers an on-demand
  re-read.

## Privacy and credentials

`vendetta-usage` never asks for passwords or API keys, never stores credentials or prompts,
and never copies email addresses or session text onto the Usage page. Local `~/.claude.json`
reads extract only the plan label and cached window utilization, and `omp-limits.json`
contains only anonymous window percentages and reset timestamps.
