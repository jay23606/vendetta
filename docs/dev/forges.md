# Forges

Issues and pull requests from GitHub, GitLab, and Forgejo as a [plugin page](plugin-ui.md),
with open pulls' CI and review. Config: [plugins](../plugins.md#forges),
[keys](../configuration-keys.md).

- `crates/forge`: `Item`, `PullStatus`, the `Forge` trait, `parse_remote`, the refresh
  policy (`poll`), `fake`. No HTTP.
- `plugins/forges`: one module per forge (`github.rs`, `gitlab.rs`, `forgejo.rs`), made in
  `main.rs`'s `make`; shared HTTP in `http.rs`; `projects.rs`, `cache.rs`, `page.rs`.
- `plugins/github` keeps the github.com login and serves `github.token`
  (`{token, host, account}`) to plugin `forges` only.

## Tokens

- GitLab and Forgejo tokens come from the host's `token` (`{command}`, `{env}`, or
  `{secret}` read with `secret_config` at `["hosts", N, "token"]`) and live in memory only:
  loaded on first use and again after a `401`. A host without `token` is not read.
- GitHub without `token` asks the github plugin's `token` service on its own connection,
  on first use and after a `401` (each minute while failing), and never stores it. That
  plugin must serve the same host; its `api` is not followed (set the forges host's `api`
  for a stand-in).
- No token, header, or response body reaches a log, the page, the cache, or state.
- Each person's worker runs its own copy with their own connections.

## HTTP

- `https` only (`http` on loopback for tests). No redirects. 20 s timeout per request.
- GraphQL (CI and review for GitHub and GitLab) goes only to the REST base's origin;
  `errors` with no `data` fail.
- Rate limit: 429, or 403 with `Retry-After` or remaining `0`. Other 403, 404, 410 →
  `NotFound`; 401 → `Unauthorized`.
- GitLab and Forgejo can't sort closed after open, so each kind is two lists (open, then
  closed in the 30-day window). Each list's first page is asked with its own ETag; the
  listing is `NotModified` only when all answer `304`. The joined ETag is kept only when
  every list fit one page (`read_chains`).
- Forgejo's `since` is the window's first day, so the URL (and its ETag) holds all day.
- CI and review don't move a pull's `updated_at`, so `pulls` runs after every successful
  listing (a `304` too) of a repo with open pulls, ≤ 50 newest. A failure keeps the last
  statuses and never fails the listing. Forgejo keeps a finished commit's status and
  rereads reviews only when the pull's `updated_at` moved.

## Refresh (`poll`)

- One fetch thread, one repo at a time, each every 5 min, conditional on its ETag.
- A host's `account` is asked first; its repos wait while it fails (retried each minute).
- Backoff from 1 min doubling to 1 h; a rate limit waits for its reset. `Unauthorized`
  re-asks the account (and GitHub's token); `NotFound` empties the repo.
- Refresh reads repos not read in the last 30 s and not backing off, and rereads the
  projects' remotes (else every 10 min; every 15 s while no project has a repo).
- Items whose `url` isn't https are dropped.
- Limits: 64 repos; 1,500 rows or 1.5 MiB on the page, open items first.

## Projects and repos

Projects are `list_tmux_sessions`' `{tmux_session_name, cwd}`, asked on a new connection
each time: a connection opened before the tmux terminal plugin started never lists its
sessions. A repo two projects name goes to the first by name. Only repos on a configured
host are read; `repos` adds more with no project.

## Cache

`forges/cache.json` (0600, written whole via `.tmp` and rename, on its own thread, ≤ every
30 s and on exit, ≤ 8 MiB): logins and each repo's items, ETag, and last read. Never a
token, body, or comment. Loaded and published before the first read; cached repos are
reread 5 min after their cached read with the ETag. A file of another version, too large,
a link, or bad is ignored. Repos no project names are dropped once the terminal plugin
has listed its sessions.

## Pages

[Forges: pages](forges-pages.md).

## Tests

`tests/forges.py` runs the real plugin against a loopback stand-in per forge (`FORGES`,
one `StandIn` subclass each). Timers: `VENDETTA_TEST_FORGE_MIN_REFRESH_MS`,
`VENDETTA_TEST_FORGE_SAVE_EVERY_MS`. Runs at Deploy; run it by hand when you change it.
