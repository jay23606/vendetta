---
title: Local secrets
summary: Tokens and passwords sealed in files on this host
category: Integrations
platforms: linux
requires: systemd-creds for a TPM-bound key (optional)
docs: running/plugins#local-secrets
turn-on: `[plugins.local-secrets]`
---

Items for [secrets](https://docs.vendetta.sh/building/protocol/#secrets) kept in private encrypted files on this host (`local://VAULT/ITEM`), with a key `systemd-creds` seals to this host and its TPM where there is one.
