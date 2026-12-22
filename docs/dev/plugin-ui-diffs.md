# Plugin UI: diffs

Code and diff elements, marks on page nodes, and pages built on request, for
[Plugin UI](plugin-ui.md). First user: `plugins/diff` ([plan](plans/diff-plugin.md)).
The kit holds the shared logic: `vendetta_kit::diffs` (hunks, trees, drafts) and
`vendetta_kit::page_marks` (the marks block, for messaging and the chooser alike).

## Links

- `on: {url}`: https only, ≤ 2,000 chars, opened outside the app.
- A `button` with `back: true` returns to the page this one was opened from; where the
  app's own back does (iOS, the web on a phone, the chooser's Esc) it isn't drawn.
- `vendetta://page/PLUGIN/PAGE` in a chat message's Markdown opens that plugin's page.

## Elements

| Kind | Fields |
|---|---|
| `segmented` | `label`, `options: [{label, short?, count?, selected?, on?}]`: other views; the `selected` one is this page and has no `on`; `short` where room is short |
| `picker` | `label`, `options: [{label, spans?, selected?, on?}]`: one of many of the same view (a change's revisions); a choice replaces this page, in history too |
| `file_tree` | `entries: [{path, status, add, del, node}]` (`status` as `diff_file`'s, or `staged`, `unstaged`, `untracked`), `parts?` (keys of further `file_tree`s continuing the list, drawn only through this one); a click scrolls to `node` |
| `diff_file` | `path`, `old_path?`, `status` (`added`, `modified`, `deleted`, `renamed`, `binary`), `add`, `del`, `collapsed?`, `reason?` (`lockfile`, `generated`, `large`, `binary`), `lazy?`, `children` (`diff_hunk`, `thread`), `actions?: [{label, on}]`, `on?`, `mark?` |
| `diff_hunk` | `header?`, `old_start`, `new_start`, `lines: [[op, text]]` (`" "`, `"+"`, `"-"`), `mark?` |
| `thread` | `anchor {node, line?}`, `number?`, `state` (`open`, `addressed`, `outdated`), `kicker?`, `items: [{who: "owner"\|"agent", text, time?}]` |

- No node passes 16 KiB: a long tree continues in `parts`; a long hunk comes as
  consecutive `diff_hunk`s, the later without `header`.
- Hunks are plain text, no highlighting; unified when narrow (iOS under 700 pt, the
  chooser always), side by side when wide.
- A `lazy` `diff_file` has no hunks yet: expanding calls its first action (`item: 0`) and
  the hunks arrive by patch as new `children`. Apps draw a hunk's lines only near the
  screen.
- **Marks**: a node with `mark {item, labels?}` can be marked, whole or by line or range
  (`labels` words each line, `new 42`). Drafts stay on the device until sent as an
  ordinary `send` to the page's chat (the root node's `chat_key`; messaging adds the topic,
  [page marks](../app-protocol.md#page-marks)). Messaging checks marks against the page and
  writes the agent's block from the node alone: it never reads what the page is about.
  The chooser sends its marks as the agent's prompt.

## A chat's changes

`plugins/diff` names a conversation's changes `agent-HASH` and a manager's team's
`team-HASH` (the same hash of its key); `chat_changes` answers `agent-HASH`. The web's
inspector's Changes tab (`web/src/ui/InspectorChanges.tsx`) lists those pages' `row`s that
open a `change-` page by their title, toned state span, and mono `+N −M` span: keep those in
the rows. A lone change, or the one picked, shows in the tab as the plugin's own page (its views,
line comments, and Send to agent).

## This turn

`turn-ID` is a change's fourth view. `plugins/diff` holds one snapshot per live agent
(`turn.rs`): a git tree written when the worker reports a new `turn_started_ms`, from a
copy of the repo's index (the index and work tree are never touched) with changed and new
files added, `.gitignore` respected, and filters, hooks and monitors blanked. Its objects
sit in a folder of its own beside the repo's, replaced each turn, removed with the agent
and on plugin start. Every git call has a 10 s limit and the whole read 30 s; past 20,000
changed or new files or 64 MiB the work tree is "too large", and a file over 1 MiB is left
out and counted. The view builds the tree now the same way and diffs the two. The worker's
`turn_started_ms` moves on the harness's turn id (Claude's `turn.start`; Codex's rollout and
hooks; agy's last prompt step; omp's prompt; opencode's prompt message) and otherwise on the state turning to running. Each
snapshot has a folder of its own, removed with its last holder; sandbox agents are never
snapshotted.

## Pages on request

`ui_set_contributions` may name `on_demand` page id prefixes. Opening an unpublished page
with one asks the plugin (`ui_wanted {plugin, page}`) and waits ≤ 8 s, else it is gone. A
plugin keeps ≤ 32 such pages beside its 8 others and evicts the least recently wanted
itself; the worker refuses more.

`fresh` prefixes are rebuilt on every whole read (open, not patch): the worker asks and
waits ≤ 8 s for a republish, then serves what it has. Use it for unwatched views, such as
a work tree's uncommitted changes.
