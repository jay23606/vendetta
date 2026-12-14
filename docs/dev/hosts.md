# Hosts

Hosts a worker makes as VMs (`hosts`, docs/hosts.md). Read with `sandboxes.md` and `coordinator.md`; design: `plans/vms.md`.

## Rules

- The enrollment code goes from the coordinator's answer into `HostSpec.enroll` and the provisioner's stdin only: never an argv, log, error, job step, or `made.json`.
- A create's record is written before the provisioner runs and removed when it fails with no VM left.
- A create needs this worker joined and linked; one at a time (the coordinator keeps one pending invite). A link timeout (`VENDETTA_TEST_HOST_LINK_MS`) leaves the VM up.
- A call with `at` is checked as the owner's here, then forwarded through the coordinator, which passes on `route::HOST_CALLS` only.
- A provisioned worker is contained: left out of `seal_keys`, refused by `credential_put` for its holder keys and by `coordinator_invite_for`, and answered the holder by `lease_acquire`, so its plugins read standby. Only its parent invites, lists, and removes it.
- Destroy is refused while any agent of its worker runs (`host_busy`).
- Seeded config: `[plugins.terminal-tmux]`, `[claude] login = "coordinator"`, its tags, and `[sandboxes] runtime` `podman` on a `vm`, `none` on a `microvm`.
- A loopback `[coordinator] url` reaches the VM as its default gateway, which passt maps to this host's loopback for that host alone (`HostSpec.host_loopback`); every other VM's passt runs with `--no-map-gw` (`vendetta_vm::net`).

## Tests

`tests/vms_host.py --kind vm|microvm` is `exclusive = "kvm"`. It copies the parent's locally built sandbox image in with `podman save`/`load` (a local build matches no registry), holds libvirt's session open from the real folders so the worker never starts one in the test's, and fails on any process left with the test's folders.
