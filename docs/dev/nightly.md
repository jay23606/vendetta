# Deploy checks and nightly

## Deploy

Each Deploy round runs `tests/run.py --tier deploy --changed LAST --round --run` on the owner's host, where LAST is
the commit the round before installed (`~/.local/bin/.vendetta-commit`). It runs the gate's checks for the
round's diff, less those with `deploy = false` (`tests/rust-tests`: each branch ran it in its gate), and
every round, the deploy smoke:

| Check | Why it gates a ship |
| --- | --- |
| `tmux_smoke.py` | the worker and the chooser on tmux, the main surface |
| `no_tmux.py` | agents outside tmux, listed and controlled |
| `chats.py` | the Master starts in Chats; agents created from the CLI |
| `owner_check.py` | who counts as the owner: the approvals invariant |
| `plugin_shipped_start.py` | a shipped plugin starts once its binary arrives |
| `install_plugins.py`, `install_binary.py` | what `install.sh` resolves and how it replaces binaries |
| `claude_master.py`, `claude_master_start.py` | the Claude Master launches |
| `claude_safety_prompts.py` | `[harnesses.claude] env` reaches a restarted Claude and ends its removal prompts, main loop and subagent |
| `claude_approval.py` | the owner answers a real Claude Code permission dialog |
| `coordinator_setup.py` | the coordinator's setup |
| `cd web && bun run check` | the web client typechecks |

With the `itest` build the tier takes about two minutes; a deploy check slower than ten seconds goes
to nightly.

Checks with `hosted = false` need the owner's host and stay in Deploy, run when their files change:
`hyprland_panels.py` (Hyprland, GTK 4.20), the timed `diff_bench.py` and `projects_bench.py`, and
after the push (`deploy = "after"`, `--after`), the iOS app's (`linux-check.sh`, isim).

## Nightly

`.github/workflows/nightly.yml` runs every other check at 01:00 UTC on main, on GitHub's hosted runners,
and by hand. Its jobs run `run.py --tier nightly --hosted --group GROUP --shard K/N`:
`rust` (the whole workspace's fmt, clippy, tests and doc tests, in Fedora 43 for the HUD's GTK), `web`,
`containers`, `vm` (KVM, two shards), `desktop` (Kitty under Xvfb, PipeWire), `other` (four shards),
and `ios` (`ios/scripts/ci.sh` on a simulator). A failure fails the run.

## No logins

No automated check needs a login: harnesses run on loopback models and synthetic logins. One that
needs a real login has `paths = []`, by hand only: `tests/agy_live.py` (agy's Google sign-in),
`tests/voice_live.py` (real Claude).
