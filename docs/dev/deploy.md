# Deploying a checkout

What a deploy round needs on top of `install.sh` (`docs/install.md`).

`install.sh` skips the web client when Bun, the pinned `wasm-bindgen` CLI, or the
`wasm32-unknown-unknown` target is missing, leaving an old client served. So after `install.sh`,
from the round's checkout:

```sh
tests/slot scripts/deploy-web.sh --remote HOST   # one --remote per other host that serves the apps
```

It fails on a missing tool or uncommitted `web/` changes, and checks each host serves this build's
`index.html`. A round that touched `web/` and doesn't see the bundle name change has failed.
