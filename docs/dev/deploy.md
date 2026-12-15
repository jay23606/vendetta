# Deploying a checkout

`scripts/deploy/round.sh COMMIT TAG` from a clean worktree (`[deploy]`, `docs/deploy.md`; logs/rollbacks: `$XDG_STATE_HOME/vendetta/deploy`).

- **Steps:** snapshot `scripts/deploy` → checkout → `--tier deploy --changed LAST`, then builds one by one → stage rollback (this host and SSH hosts) and bins → gated switch (`remote_active.sh` on every SSH host, 15m; `remote_swap.sh`; this worker restarts only if staged) → `install.sh` + `deploy-web.sh` → `exe_check.py --unit` (re-gate if the worker is stale) → request probes report → verify hashes and no stale remote process → probes + `watch_claude.py` → push `origin`.
- **Load:** a round must not load the PC. One cargo build at a time: the tier, then each host's build. `CARGO_BUILD_JOBS` is half the cores (`[deploy] build_jobs`), and the tier, builds, install and web deploy run at nice 19 with idle IO in `vendetta_tests.slice`. A slower round is fine.
- **Config:** add `[deploy]` to `config.toml` only once the installed worker knows the section (7a944806d or later): an older worker rejects the whole file and alerts the owner. Until then pass `--config PATH` with a copy.
- **Quiet window:** a host is active while a Claude proxy connection moves bytes or opens within 2 s. Match processes by binary path (names are cut to 15 characters) and keep remote scripts mawk-safe.
- **Sampler:** a restart pauses heartbeats for seconds; only an agent stale for 15 samples in a row, or still stale at the end, fails the round.
- **Gates/rollback:** rerun-pass = flake; unshipped/external fail = file & ship. Missing web, stale worker, or switch/probe fail blocks push; `--rollback TAG` restores gated. Every configured probe target must reply; a target that never lists fails the round.
- **Post-push:** `people_after.sh`, `ios_after.sh`, `agent_after.sh`, `tf_after.sh` (`ios/` changed: build → `vendetta secret exec` sign/upload → `VALID`).
- **Report:** commit, duration, tier/web/probe/sampler, flakes, async logs.
