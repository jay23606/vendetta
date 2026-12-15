# Deploying a checkout

`scripts/deploy/round.sh COMMIT TAG` (`docs/deploy.md`).

- **Steps:** snapshot scripts → tier → builds → stage rollback → gated switch → install + web → stale/request/hash checks → probes + sampler → push.
- **Load:** one cargo build at a time; `[deploy] build_jobs` (half the cores); nice 19, idle IO, `vendetta_tests.slice`.
- **Gate:** match processes by binary path; remote scripts mawk-safe.
- **Fail:** stale worker, missing web, switch, unreplied probe, or 15 stale samples block push; `--rollback TAG`.
