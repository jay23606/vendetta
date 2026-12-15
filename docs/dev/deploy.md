# Deploying a checkout

`scripts/deploy/round.sh COMMIT TAG` from a clean worktree (`[deploy]`, `docs/deploy.md`; logs/rollbacks: `$XDG_STATE_HOME/vendetta/deploy`).

- **Steps:** checkout → builds + `--tier deploy --changed LAST` → stage rollback/bins → gated switch (`remote_active.sh`, 15m; `remote_swap.sh`) → `install.sh` + `deploy-web.sh` → `exe_check.py` (re-gate if stale) → verify hashes → probes + `watch_claude.py` (0 bad/fail) → push `origin`.
- **Gates/rollback:** rerun-pass = flake; unshipped/external fail = file & ship. Missing web, stale worker, or switch/probe fail blocks push; `--rollback TAG` restores gated.
- **Post-push:** `people_after.sh`, `ios_after.sh`, `agent_after.sh`, `tf_after.sh` (`ios/` changed: build → `vendetta secret exec` sign/upload → `VALID`).
- **Report:** commit, duration, tier/web/probe/sampler, flakes, async logs.
