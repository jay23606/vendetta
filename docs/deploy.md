# Deploy

`scripts/deploy/` runs a release round from a clean worktree using the `[deploy]` table in `~/.config/vendetta/config.toml` (or `--config PATH`). The worker does not read `[deploy]`.

## Configuration

```toml
# config.toml
[deploy]
repo = "~/projects/vendetta"
worktree = "~/projects/vendetta-wt/deploy"
bin_dir = "~/.local/bin"
worker_unit = "vendetta-notify.service"
web_url = "http://127.0.0.1:8743/"
remote_branch = "refs/heads/main"
slice = "vendetta_tests.slice"
load_jobs = 8
quiet_wait_secs = 900
quiet_window_secs = 2

[deploy.hosts.primary]
role = "local"
build = true
install = true
web = true

# Optional: remote SSH host (e.g. a coordinator host)
# [deploy.hosts.coordinator]
# role = "ssh"
# ssh = "me@coordinator.example"
# target = "aarch64-unknown-linux-gnu"      # optional cross-compile with cargo-zigbuild
# glibc = "2.41"
# packages = ["vendetta", "vendetta-app", "vendetta-claude-proxy", "vendetta-git-proxy", "vendetta-tools"]
# remote_stage_dir = "~/src/vendetta-remote"
# bin_dir = "~/.local/bin"
# unit = "vendetta-coordinator.service"
# unit_file = "integrations/vendetta-coordinator.service"
# active_check = "bash ~/.cache/vd-active.sh"
# swap_cmd = "bash ~/.cache/vd-swap.sh"
# web = true
# commit_file = "~/.local/bin/.vendetta-commit"

# Optional: host without SSH, updated by an ephemeral Vendetta agent
# [deploy.hosts.mac_host]
# role = "agent"
# place = "mac"
# provider = "omp"
# login = "claude"
# cwd = "~/projects/vendetta"
# worktree = "~/projects/vendetta-wt/deploy-agent"
# worker_id = "0123456789abcdef"
# coordinator_ssh = "me@coordinator.example"  # omit to query local coordinator
# launchd_labels = ["dev.vendetta.notify", "dev.vendetta.schedule"]

[deploy.probes]
provider = "claude"
timeout_secs = 120
# targets = [
#   { name = "host", project = "vendetta", cwd = "~/projects/vendetta" },
#   { name = "sandbox", cwd = "~/projects/sandbox-project" },
# ]

[deploy.people]
enabled = false
# ci_workflow_url = "https://api.github.com/repos/OWNER/REPO/actions/workflows/sandbox-image.yml/runs?head_sha={commit}"
# ci_wait_secs = 1800
# build_jobs = 4

[deploy.testflight]
enabled = false
# build_place = "mac"
# build_cwd = "~/projects/vendetta"
# build_worktree = "~/projects/vendetta-wt/testflight"
# upload_dest = "me@primary.example:/data/tmp/testflight"
# stage_dir = "/data/tmp/testflight"
# app_id = "APP_ID"
# signing_dir_secret = "pass://Deploy/AppStoreSigningDir"
# asc_key_id_secret = "pass://Deploy/ASC/key_id"
# asc_issuer_id_secret = "pass://Deploy/ASC/issuer_id"
# asc_key_secret = "pass://Deploy/ASC/key"
# ios_after_checks = true
# ios_worktree = "~/projects/vendetta-wt/deploy-ios"
```

## Running a round

```sh
scripts/deploy/round.sh COMMIT_OR_REF TAG [--dry-run] [--skip-tier] [--tier-only] [--rollback TAG]
```

Logs and rollback snapshots are written under `${XDG_STATE_HOME:-~/.local/state}/vendetta/deploy` (or `[deploy] state_dir`). Secrets are always referenced through `vendetta secret` (`pass://...`), never paths to key files in the repo.
