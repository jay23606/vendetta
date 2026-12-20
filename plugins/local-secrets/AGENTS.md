# Local secrets plugin

`vendetta-local-secrets` serves `secrets-local` (docs/protocol.md, "Plugin secrets") to its host alone, a
worker or the coordinator. Guide: docs/secrets.md.

## Rules

- Only the worker or coordinator calls it. A call on behalf of a plugin (`plugin:NAME`, set by the host
  from the plugin's connection, never an argument) sees, reveals and updates only what that plugin saved;
  `update` has no other caller, and never touches an item the owner or an agent saved.
- Vaults are sealed files (`vault.rs`): ChaCha20-Poly1305 by `ring`, a fresh nonce per write, the vault's
  name authenticated, 0600 in a 0700 folder, written whole and renamed.
- The key (`key.rs`) is made once, sealed by `systemd-creds` to the TPM where there is one, else a private
  file. One that cannot be opened is `secrets_locked`: never make another beside it. Keys travel by pipes,
  never argv; zero what held them. Errors are fixed words (`fault.rs`), never a name or a value.
- `vendetta_secrets::plugin_api` is the one handler of `plugin_secret_*` on both hosts: a coordinator
  reads `local://` itself, with no worker, once the owner confirmed it on the Master's worker (hashes in
  `secrets-confirmed.json`); other schemes go to that worker. Agents never reach a coordinator's `local://`.
