# Schemas

The control socket's OpenRPC (`crates/protocol/src/schema.rs`) and the app protocol's JSON Schema (`crates/app-wire/src/schema.rs`); docs/protocol.md and docs/app-protocol.md, "Schema".

## Rules

- Every method's arguments and answer, and every app frame, are typed. A new method or frame gets both types, is registered in its group's `schemas()` (or `frames.rs` and `request()`), and is named in its docs page.
- A part another party defines (a plugin's service result, a page's nodes) may be `serde_json::Value` with a doc comment saying whose; an answer is never left open.
- Regenerate `docs/schema/` with `UPDATE_SCHEMA=1 cargo test -p vendetta-protocol -p vendetta-app-wire schema`. It is written one method or type per line to stay small; `tests/fixtures/file_limits.mjs` caps it.
