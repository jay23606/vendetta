# Deploying a checkout

`scripts/deploy/round.sh COMMIT TAG` from a clean worktree (`[deploy]` in `config.toml`, `docs/deploy.md`; logs/rollbacks: `$XDG_STATE_HOME/vendetta/deploy`).

- **Steps:** checkout → builds + `--tier deploy --changed LAST` → stage rollback/binaries → gated switch (`active_check` 0, 15m) → `install.sh` + `deploy-web.sh` → `exe_check.py` (re-gate if stale) → verify hashes → probes + `watch_claude.py` (0 bad/fail) → push `origin`.
- **Gates/rollback:** rerun-pass = flake; unshipped/external-tool fail = file & ship. Missing web, stale worker, or switch/probe fail blocks push; `--rollback TAG` restores binaries gated.
- **Post-push:** `people_after.sh` (CI + `people update`), `ios_after.sh`, `agent_after.sh`, `tf_after.sh` (`ios/` changed: build → `vendetta secret exec` sign/upload → `VALID`).
- **Report:** commit, duration, tier/web/probe/sampler, flakes, async logs.
