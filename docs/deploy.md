# Deploy

`scripts/deploy/round.sh` runs a release round from a clean worktree using `[deploy]` in `~/.config/vendetta/config.toml` (or `--config PATH`). The worker does not read `[deploy]`.

Worktrees (`deploy`, `deploy-ios`, `deploy-agent`, `testflight`) are derived as siblings of `repo` (`<repo>-wt/...` or `VENDETTA_WORKTREES`). The local install directory (`~/.local/bin`), worker unit (`vendetta-notify.service`), target branch (`refs/heads/main`), and app URL (`[plugins.app]`) are derived automatically. Logs, rollback snapshots, and TestFlight staging live under `${XDG_STATE_HOME:-~/.local/state}/vendetta/deploy`.

## Configuration

```toml
# config.toml
[deploy]
# repo = "~/src/vendetta"                  # optional: defaults to the repository holding scripts/deploy

[deploy.hosts.primary]
role = "local"                             # primary host running the round
build = true
install = true
web = true

# Optional: remote SSH host (e.g. a coordinator host).
# Active-request gating and binary swaps stream scripts/deploy/remote_active.sh and remote_swap.sh over SSH.
# [deploy.hosts.coordinator]
# role = "ssh"
# ssh = "me@coordinator.example"
# target = "aarch64-unknown-linux-gnu"     # optional cross-compile target (uses cargo-zigbuild)
# glibc = "2.41"                           # optional glibc version suffix for cargo-zigbuild
# packages = ["vendetta", "vendetta-app", "vendetta-claude-proxy", "vendetta-git-proxy", "vendetta-tools"]
# remote_stage_dir = "~/src/vendetta-remote"
# unit = "vendetta-coordinator.service"
# unit_file = "integrations/vendetta-coordinator.service"
# web = true                               # sync built web/dist to this host

# Optional: host without SSH, updated by an ephemeral Vendetta agent on `place`.
# [deploy.hosts.remote_builder]
# role = "agent"
# place = "build-mac"                      # Vendetta place name for the remote host
# worker_id = "<worker-id>"                # worker ID in `vendetta coordinator workers --json`
# provider = "<provider>"                  # harness provider to launch the update agent with
# login = "<login>"                        # provider login name
# cwd = "~/src/vendetta"                   # repository path on the remote host
# coordinator_ssh = "me@coordinator.example"  # optional SSH host to query coordinator workers; omit for local
# launchd_labels = ["dev.vendetta.notify", "dev.vendetta.schedule"]

[deploy.probes]
provider = "claude"
# targets = [
#   { name = "host", project = "vendetta", cwd = "~/src/vendetta" },
#   { name = "sandbox", cwd = "~/src/sandbox-project" },
# ]

[deploy.people]
enabled = false
# ci_workflow_url = "https://api.github.com/repos/OWNER/REPO/actions/workflows/sandbox-image.yml/runs?head_sha={commit}"

[deploy.testflight]
enabled = false
# build_place = "build-mac"                # Vendetta place that builds the unsigned IPA
# build_cwd = "~/src/vendetta"             # repository path on build_place
# app_id = "<app-store-connect-app-id>"
# signing_dir_secret = "pass://Deploy/AppStoreSigningDir"
# asc_key_id_secret = "pass://Deploy/ASC/key_id"
# asc_issuer_id_secret = "pass://Deploy/ASC/issuer_id"
# asc_key_secret = "pass://Deploy/ASC/key"
# ios_after_checks = true
```

## Running a round

```sh
scripts/deploy/round.sh COMMIT_OR_REF TAG [--config PATH] [--dry-run] [--skip-tier] [--tier-only] [--rollback TAG]
```

Secrets are always referenced through `vendetta secret` (`pass://...`), never paths to key files in the repo.
