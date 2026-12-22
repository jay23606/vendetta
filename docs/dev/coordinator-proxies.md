# Coordinator: proxies

The Claude and git proxies beside the coordinator: the owner's logins live on the coordinator's
host, and every enrolled worker's agents and sandboxes reach them over its link. Shared skills and
MCP tools are each worker's own tools plugin's (`plugins/tools/AGENTS.md`). Read `coordinator.md`
first; the proxies themselves: `plugins/claude-proxy/AGENTS.md`, `plugins/git-proxy/AGENTS.md`.

## Behavior to preserve

These rules are the owner's: change them only when asked.

- Only the coordinator's proxy refreshes the coordinator's Claude login. A worker joined to a
  coordinator that runs a proxy runs none of its own (its plugin waits in `standby`), except the
  Claude proxy while any of its targets takes this worker's own login (`[claude] login`), which
  then serves those alone.
- Code that runs on both is one copy. Who gets what is each worker's: its people, sharing store,
  resolver, and sandboxes never move. The coordinator asks the worker (`proxy_call`, the same
  handlers) and wraps ids, people, and folders as that worker's.
- Each worker target is one on the coordinator (`worker:ID`, `worker:ID/INNER`), folder `p/KEY`. A
  pipe names one of the worker's own targets and a socket of it, and joins that folder's socket
  only, never another worker's or a path the worker names. Until that proxy has asked the worker
  its targets (a coordinator just started), any target of its own joins, waiting for the proxy to
  bind there (`PIPE_CONNECT`): a worker relinking at once is never refused for it.
- The worker mirrors each target's folder: `gitconfig` copied whole, sockets 0600 in 0700 folders,
  this account only; the tools plugin's `shared/` is never the mirror's. Git sockets stay across
  link drops and restarts; a connection while unlinked ends at once. Leaving removes them.
- The worker keeps the coordinator's whole word (`Word`), targets it does not know yet
  included: the coordinator says each folder once a link, and a person's sandboxes are known
  only once their worker lists them. `refresh` serves a target, files too, while this worker has
  it, and where its targets cannot be read keeps those it had.
- `claude.sock` is bound only for targets whose login is the coordinator's, linked or not, so an
  agent started just after the link finds it. A connection waits up to 30 s (`PROXY_TOLD`) for the
  link and the coordinator's folder to have the socket, so it rides through a relink or restart;
  past that it is answered with an API error saying why.
- A socket is removed only if it is still the one bound (by inode), so the worker's own proxy
  taking a target over keeps its own.
- A worker keeps a proxy's reports only from the side that runs it for it now; the Claude proxy's
  two sides' reports are kept apart.
- Codex and agy are TCP-only, so they reach `codex.sock` and `agy.sock` through the worker's
  loopback bridge (`people::login_bridge`).
- Launch environment for host agents (`src/worker/proxies.rs` `launch_environment`) is added at
  launch and never kept in the saved launch.
- Only bytes and the proxies' own files cross: a worker never holds a token or a shared server's
  definition; the coordinator's proxy adds them.

## Where things live

- `coordinator::proxies`: what `coordinator.toml` runs and the plugins' calls answered from the workers.
- `src/worker/proxies.rs`: `proxy_call`, the supervisor's standby, the mirror, the sockets.

## Validation

Integration tests here run at Deploy, not in the gate; run one by hand when you change it
(`tests/map.toml`). `tests/coordinator_proxies.py` also prints CPU and memory.
