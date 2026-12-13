# Chooser: secrets and Settings

Agents' [secret](plans/secrets.md) requests answered in the chooser (`apps/tui/src/secrets_ui.rs`, `pages_ui.rs`), and the `settings` slot's pages (`plugin_page/controls.rs`). Read [Chooser](chooser.md) first.

## Behavior to preserve

The owner's rules.

- A request shows on its agent's overview card (matched by conversation key) in place of what the agent does, outranking the card's question or approval while open; selected, it shows field, place, time left, the quoted reason, command, and answers.
- Keys match an approval's: 1 the default scope (This session), 2 Deny, then other scopes (3 Once, 4 Project), Always last and confirmed first, then a save's Other vault…. Never put an allow on 2.
- A card whose request came, went, or changed takes no number key for a second, so a press meant for the old one never answers the new.
- An ask (`secret ask`) opens with its allow key a bullets-only field (typing, paste; Enter sends, Esc drops). The text is zeroed when dropped and never drawn, logged, or kept. A confirmation names what it confirms, lists up to six lines of what it applies, and its allow key confirms.
- Every open request is also on the Secret requests page (a notice tab "N secret requests" and a Settings row), so one without a card still shows. Its cards only answer.
- When `secret_requests` is refused or fails, cards clear; never answer from a stale list.
- Settings is the last plugin tab (the `settings` route): one row per `settings` contribution by `order`; one not from `vendetta` says "from PLUGIN".
- A `toggle_row` flips on Enter (a locked one says why), shows `…` until answered, and asks first per its `ask` or `confirm_off`. An ask whose first choice is destructive opens with nothing selected, and closes when its node changes. `source` shows after the status ("From coordinator", "Set here"; nothing for `default` or unknown).
- A `multiline` ask field shows six lines and counts the rest; Enter opens `$VISUAL`/`$EDITOR` (else `vi`) as Alt+Shift+E does. Over 16,384 characters, or a failed editor, leaves it unchanged. An unknown field kind offers no choice.

## Validation

Integration tests here run at Deploy, not in the gate; run one by hand when you change it.

`cargo test -p vendetta-tui`, and the chooser's checks ([Chooser](chooser.md#validation)).
