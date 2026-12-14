# Usage

The **Usage** screen lays out one card per login for every provider quota Vendetta reads from
running sessions and local caches, with no extra sign-in or credentials. Turn it on with
`[plugins.usage]` in `config.toml`; the worker supervises `vendetta-usage`, and every app
(**web**, **iPhone**, and the chooser's plugin tabs) shows the same page.

## What each card shows

Each card pairs the harness icon with the account name and plan in the header, then lists its
quota windows as meters showing percentage used and when each window resets:

- **Claude.** One card per account seen across your local metadata (`~/.claude.json`), the
  coordinator's shared login, and other people's or sandboxes' accounts: plan tier (`Max 20x`,
  `Max 5x`, `Pro`), 5-hour and weekly meters, and model sub-windows (`Weekly · Opus`,
  `Weekly · Sonnet`) when present.
- **Antigravity.** A card of model-tier meters from `harness-agy` (`Gemini Models`, `Claude and
  GPT models`, and other reported pools) with 5-hour and weekly usage and reset times.
- **Codex / ChatGPT.** A card for the active Codex account with plan label and 5-hour and
  weekly meters.
- **omp.** One card per provider recorded by `harness-omp` in
  `$XDG_STATE_HOME/vendetta/omp-limits.json`, automatically dropping expired windows.

Desktop lays the cards out in a responsive grid; on a phone they stack into a single column.
A meter turns its warning colour when a window approaches or hits its limit; cards stay
otherwise uniform, and the sidebar badge shows the highest percentage used across all windows.

## Refresh

The header shows an **As of** timestamp and updates automatically as agents, proxy holders,
people, sandboxes, coordinator links, or harnesses change (with a 60-second backstop while live
sessions run). Select **Refresh** in the header to trigger an immediate re-read.

## Privacy and credentials

`vendetta-usage` never asks for passwords or API keys, never stores credentials or prompts,
and never copies email addresses or session text onto the Usage page. Local `~/.claude.json`
reads extract only the plan label and cached window utilization, and `omp-limits.json`
contains only anonymous window percentages and reset timestamps.
