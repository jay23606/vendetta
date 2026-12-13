# People, sharing, sandboxes, and providers: tests

How to run `people.md`'s area checks where `tests/map.toml` doesn't say. Integration tests here run at Deploy, not in the gate; run one by hand when you change it.

- Sandbox checks (`sandbox_logic`, `sandbox_omp`, `sandbox_codex_agy`, `tmux_sandboxes`, `secrets_sandboxes`, `remote_services`) run on the fake provisioner unless `--runtime` names Docker or Podman. The fake needs bwrap.
- `tests/sandbox_people_logic.py` sets `VENDETTA_TEST_PEOPLE_RUNTIME=fake`; people's image, limits, and isolation need `python3 tests/sandboxes.py --runtime podman --people`.
- Image and runtime changes need `tests/sandboxes.py` on a real runtime; SSH image copy and updates `tests/sandboxes_ssh.py` on Podman.
- The link's host side runs in seconds: `cargo nextest run -p vendetta-people link::scripted`.
- In-process sandbox tests use `world::sandbox`'s runtime ([instances.md](instances.md)).
- `tests/people_cli.py` uses a stand-in `systemctl` (`tests/stand_in_instances.py`, units in the test's own `XDG_CONFIG_HOME`); never sudo, the owner's units, or the tailnet.
- `tests/vms_sandbox.py --kind vm|microvm` is `exclusive = "kvm"`. Its runtime folder links the user's systemd and libvirt sockets, it holds libvirt's session open from the real folders, and gives provision-vm a stand-in `systemctl`. It fails on any process left with the test's folders.
