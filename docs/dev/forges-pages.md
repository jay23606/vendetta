# Forges: pages

The `forges` page and each item's ([Forges](forges.md)), built in `plugins/forges/src/page.rs`.

## Page `forges`

- Contribution `forges` (`nav`, "Issues"), `badge` the owner's open items,
  `on_demand: ["item-"]`.
- Facets: `state` (chips), then menus: `project`, `kind`, `mine` (`assigned`, `authored`,
  `review`; logins compared without case), `label` (the 30 most used).
- `open` and `closed` lists name ≤ 15 KiB of keys each and drop their oldest rows past
  that, since a node is ≤ 16 KiB.
- Each `item:KEY` row opens `item-HASH` and carries New agent, Send to agent, and Copy link
  as `actions`, the same `on`s as the item page's buttons.
- `refresh` → `{action: "refresh"}`; a failing host or repo is an `alarm` notice.

Item page `item-HASH` (on request, ≤ 32): buttons New agent (`new_agent {project?, draft}`),
Send to agent (`forward {draft}`), Copy link (`copy`), Open (`url`), then description and
comments. `draft` is `Issue #12 in me/app: TITLE\nURL\n\n` so the owner types the ask
after it. Text lines are one `text` node each (an app may draw newlines as spaces), code
fence lines `mono`.

## Item detail

- Description (≤ 4,000 chars) and the latest 20 comments (≤ 1,500 each), oldest first, as
  plain text by `plain_text`: HTML comments and control characters dropped, Markdown kept
  as written. GitLab's `system` notes are left out.
- Asked when an item page opens (`UiWanted`); the fetch thread reads it before its next
  repo. Reread on open after 2 min (15 s after a failure) and whenever the item's
  `updated_ms` changes while the page is kept.
- Memory only: never in the cache.

## Per surface

Every client must support the routes this page uses: `{copy}`, `new_agent.draft` (project
preselected), and `forward` (pick a live agent, draft after any existing one), plus row
`actions`. The chooser lists its routes in `ROUTES`. How each draws them: [Plugin UI:
clients](plugin-ui-clients.md).
