# Chooser: the preview's chat, Chats' menus, profiles, People

The rest of the chooser: [chooser.md](chooser.md); Chats: [chooser-chats.md](chooser-chats.md).

## Behavior to preserve

- The preview shows the selected agent's terminal or its chat (`apps/tui/src/ui/chat_panel.rs`): Alt+v switches, `[tui.preview] show` picks the first. The chat is Chats' `ChatView` drawing only the open chat; after Shift+Enter its keys act as in Chats (`ui::chats::chat_outcome`): list keys go on to the Chats view, the box keeps Shift+Enter and Alt+q, Esc leaves the box then the chat.
- An agent in a sandbox, shared, or on another worker shows the worker's `screen` (through the coordinator), once a second, labelled read-only; one in no pane shows its chat with the reason on one line.
- Once Chats has its link, agent rows and history entries show their chat's unread replies. A chooser with `exit_on_jump = false` or chats in its preview links at start; others when Chats or the preview's chat first shows.
- The switcher's footer names Ctrl+g and Alt+v; while the preview's box has the keys, it lists the box's keys.
- `[tui.profiles.NAME]` merges over `[tui]` table by table; every profile is checked whichever is chosen, an unknown one is an error. `vendetta config check` runs `vendetta-tui check` for `[tui]`. `exit_on_jump = false` shows the jump's target and keeps the chooser open; only Abort (Ctrl+C) closes it (`leave!` in `event_loop.rs`).

## Chats' chat menu and page letters

- Alt+. lists the chat's actions in `vendetta_kit::chat_menu` order, then plugins' `chat_menu` items (read from `ui` frames before the chat engine, which drops them); voice and voice mode left out. Restart asks first, and again with force when refused as busy. Pins are per device (`chat_pins`). Usage & context reads `agents info` at once and every 10 s while shown (never a toast) and offers `set_choice` only where the harness has `changes_model_live` and the chat is not ended, shared, or a sandbox's.
- `fixtures/kit/chat_menu.json` is generated from web's `chatMenu` by `web/scripts/chat-menu-fixture.ts`; both the kit's and web's tests check it. Regenerate after changing web's.
- A plugin page's letter is the `letter` the worker gives its contribution ([plugin-ui.md](plugin-ui.md)), the same on every client; `g` then the letter opens it in Chats, the preview's chat, and the Overview.
- The list holds its order for `HOLD` after a key, so a digit opens the chat it showed; added or removed chats list at once. Ctrl+c in a box with text clears it (Ctrl+z undoes) before quitting.

## People's actions

- `people_ui/actions.rs` calls the worker's `people_*`, `share`, `unshare`, `leave_share`, `sandbox_project_create`, and `sharing_*` off the UI thread. Menu letters never take `h j k l q`.
- Add follows its job in the overview's `jobs`, then calls `people_connect`. Copies use OSC 52 (`clipboard.rs`), so they work over SSH. The QR code paints light modules white on black so it scans on any theme.

## Validation

Integration tests here run at Deploy, not in the gate; run one by hand when you change it.

`cargo nextest run -p vendetta-tui profiles the_preview_shows an_agent_outside`; `tests/tmux_chats.py` (a `--profile` chooser: preview chat, Alt+v, `exit_on_jump = false`); `tests/tmux_chats_fleet.py` (another worker's agent's read-only screen and chat).
