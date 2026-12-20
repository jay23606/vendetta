# Skills and MCP servers

You install a skill or an MCP server with Vendetta once, and every agent of yours has it:
Claude, omp, Codex, OpenCode and Antigravity, on every host joined to your
[coordinator](coordinator.md), whether Vendetta started the agent or you did by hand. People and
sandbox projects get what you pick for them with [`vendetta share`](people.md#sharing).

Vendetta keeps the library. It never reads a harness's own folders or configs for them; what is
already there comes in once, with `import`.

The [coordinator](coordinator.md) holds the library, so `[plugins.tools]` must be on in its
`coordinator.toml`. On a single host with no coordinator, the worker holds it.

## Skills

```sh
vendetta skill review OWNER/REPO/FOLDER     # print it whole; installs nothing
vendetta skill install OWNER/REPO/FOLDER    # review, confirm, install at that commit
vendetta skill install ~/my-skill --live    # a folder of yours, read as you edit it
vendetta skill update NAME                  # fetch, show what changed, move once confirmed
vendetta skill list [--json]                # name, source, commit
vendetta skill remove NAME
```

- A source is `OWNER/REPO[/FOLDER]` on GitHub, `HOST/OWNER/REPO[/FOLDER]`, or any git URL or path
  with `//FOLDER`; `--ref` picks a branch or tag. One repository folder may hold several
  skills: `install` lists them and installs the ones you name, or all.
- Nothing applies before you have seen that commit. `install` and `update` are refused if the
  source moved since the review. Only you install, update and remove; agents may `list` and
  `review`.
- Each file is scanned at install and update. A file named like a credential (`.env`, `*.pem`,
  `*credentials*`, …) or shaped like a token or a private key is shown, and installs only when
  you confirm it by its path and SHA-256. A skill over 32 MiB or 4,000 files, or holding a
  link, is refused.
- The worker you type `install` on fetches the source with its own git login and sends the files
  and commit to the library. A `--live` folder is read on the worker that holds it, which
  sends each change; keep it where no harness scans it.
- Skills are kept as read-only copies by content hash; an update makes a new copy and swaps it
  in atomically, so a session never reads a half-written skill.
- `vendetta`, `vendetta-teams`, `vendetta-alerts` and `vendetta-pages` are built in: always
  there, updated with Vendetta, and not removable.

Every agent of yours gets the whole library, later entries too. Each target has one folder,
`tools/TARGET/shared/`, in Claude's plugin layout: `.claude-plugin/plugin.json`,
`skills/NAME` (links to read-only copies in `store/`), and `.mcp.json`. A worker keeps the last
library it was told while the coordinator is away.
