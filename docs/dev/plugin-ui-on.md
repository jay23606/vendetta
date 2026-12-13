# Plugin UI: what a click does

A contribution's or node's `on` ([Plugin UI](plugin-ui.md)) is one of:

- `{page: ID}`: one of the plugin's pages.
- `{navigate: ROUTE}`: `{chat: {topic}}`, `{terminal: {topic}}`, `{new_agent: {project?,
  draft?}}`, `{forward: {draft}}`, `{schedules: {}}`, `{schedule: {id}}`, `{tasks: {}}`,
  `{task: {id}}`, `{project: {name, person?}}`, `{settings: {}}`, `{home: {}}`,
  `{plugin_page: {plugin, page}}`, `{page_view: {page, preview?}}`. An unknown route skips
  the node.
  - On a node with `chat_key`, `{chat: {}}` opens that conversation: messaging fills the
    topic and drops the click when the chat isn't this person's. A `page_view` there gets
    that chat as `topic`; a plugin's own `topic` is dropped.
  - `page_view` (kit `ui::page_view`) opens a pages-folder page with the chat `page`
    `open` names, else `topic`; `preview: true` has no chat and refuses send and save.
    Save as app (kit `ui::save_as_app_draft`, into the composer, never sent) shows unless
    a held page opens this one with `page_view`; it waits for the `apps` plugin's `nav`
    page.
  - `draft` is composer text, never sent by itself; `forward` appends it after any draft
    in the picked chat.
- `{action: NAME}`: calls the plugin with its published args ([data
  flow](plugin-ui-flow.md#data-flow)); the reply may carry `notice` and an `on`.
- `{filter: {FACET: [VALUES]}}` (pages only): sets those facets.
- `{url: "https://…"}`: [links](plugin-ui-diffs.md#links).
- `{copy: TEXT}`: ≤ 4 KiB to the clipboard, "Copied"; no call.
