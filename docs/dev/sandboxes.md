# Sandboxes

Notes for `people::sandboxes`, `crates/provision`, `plugins/provision-*`, and `crates/link`. Rules: [people.md](people.md); tests: [people-tests.md](people-tests.md).

## Provisioners

- Nothing in the core names Docker or Podman outside `people::sandboxes::provisioner`. The contract is `crates/provision` (docs/plugins.md, "Writing a provisioner").
- `plugins/provision-fake` (`runtime = "fake"`) is tests only: bwrap namespaces over this host's read-only root. Only the `test-hooks` features take it, and only the itest build (`tests/fixtures/build.py`) enables them. Image, network, ownership, and limits are checked only on a real runtime.
- `provision-ssh` writes nothing to `~/.ssh`: it uses the owner's agent and known hosts, its master connection in the runtime folder.

## VM networks

- passt's arguments come from `vendetta_vm::net` alone: `--no-map-gw` unless a host's coordinator is on this host's loopback. A full VM runs its own passt (`vendetta-vm-net@NAME.service`) over vhost-user, never libvirt's passt backend, which cannot turn the mapping off. `tests/vms_sandbox.py` probes the gateway from the guest.

## Mounts and images

- Every copy-in, clone-volume, and fetch path asks `Sandbox::mounts()` (false on an SSH host and for `no_binds` runtimes, the VMs); image copies and `save`/`load` ask `remote()`.
- A project keeps the `runtime` it was made with (`projects.json`), else `[sandboxes] runtime`.
- Three image families from one Dockerfile: `sandbox` (containers), `guest` (VM sandboxes), `host`, each with its own tags and registry suffix. Adding `guest`/`host` binaries must not change the sandbox image's files or tags.
- Image currency is the install's, never the running worker's: a pulled image is judged by the installed `vendetta`'s sources, a person's build by the installed file's hash.
- Where this host's home is the image's (`/home/agent`), clone and inbox land in the state volume; `make_mount_points` creates them as the image's user first, since the runtime would make them as root.
- Inside, `refuse_clone` lets through only the sandbox's own clone (`VENDETTA_PROJECT_DIR`, resolved, no `..`) under its state's `sandboxes`.

## SSH hosts

- Nothing of this host is mounted. Before each container is made, its volumes are chowned back to the image's user in a throwaway root run.
- The image is copied by `save`/`load`; `layers.rs` empties layers the host already holds in the passing tar stream. A host refusing that stream gets the whole image.
- Read-only folders are copied in when their fingerprint changes; branches move as bundles. Sockets never cross: the link carries them.
- An SSH runtime answers slowly while making a sandbox: a status timeout leaves a sandbox whose link answers running, and others keep their last state while one is recreated; only then is a sandbox `unavailable`.

## Attached sandboxes

A host running its own Vendetta (`vendetta = true`): only that Vendetta's own sandboxes, through its provisioner. Here an attached sandbox serves no sockets, copies nothing in, skips ownership labels, and never reaps (the host renames `VENDETTA_ATTACH` to `VENDETTA_ATTACHED` inside so its reaper leaves ours alone). Proxies, sharing, project files, and `update-all` leave it out; the CLI refuses what only its host does.

## Attach pane

- Never ends on its own, so a session it alone fills, and the owner's client, survive a stop. Its argv keeps the attach's arguments; `route.rs` finds it by them.
- Every 2 s it execs a replaced installed binary in place (same pid, pty, argv), handing over its child; a failed exec keeps the old image.

## Updates

- `vendetta sandbox update-all` is the one entry point for moving sandboxes onto this install's image. A failed job restarts only when it waited for CI's image (`NOT_PUBLISHED`).
- Stopped sandboxes are recreated at once; running ones one at a time once none of their agents is mid-turn, open conversations resumed after (`vendetta agent resume` inside, reading the sandbox's own history). Then unused images go, here and on SSH hosts.
- An agent with no transcript yet is not history: name it as not restored. Declared agents resume too; the reconciler starts nothing of a file the host does not trust.
- A recreate writes `.updating` (pid and start time); while that process lives the sandbox reads `updating` and refuses writes and starts.

## Link

- One link per sandbox: `vendetta sandbox-report` inside, through the runtime's Engine API socket (no CLI process per sandbox) or else `exec_command`; JSON lines on `crates/link`'s envelope, the host dialing.
- Each proxied connection is a pipe joined on the host to the socket of that name only, never a path the sandbox names.
- Each pipe direction holds at most its window unacked.
- Any change to the lines or to channel/pipe numbering bumps `LINK_PROTOCOL`.
- A relink's backoff resets only once its events are subscribed, so a reporter that says hello and dies still backs off.
- Nothing spins on a refused pipe: the reporter takes at most 256 connections a second per socket; `vendetta mcp-bridge` backs off 250 ms doubling to 2 s after a connection that ended silently.
