# Pictures

The `vendetta-pictures` plugin (`draws_pictures`) and the worker's store of what it draws
(`agents::pictures`). Contract: docs/protocol.md "Pictures".

## Rules

- A new look bumps `STYLE` (`src/style.rs`), so every conversation is drawn again. Its
  reference is `styleB` in `docs/dev/plans/avatars-styles.html`; `style/tests.rs` holds that
  generator's values, so change both together. `examples/samples.rs` draws keys to compare by
  eye.
- The same key and slot draw the same bytes on every host and after every restart: seed from
  the key's FNV-1a hash, never a random source or the clock.
- A draw stays cheap: one pixel buffer, about 2 ms in release, near 20 KiB of PNG (limit 64).
- No timer polls: work follows events. Draw only what `picture_targets` lists.
- The Master's conversation never gets one; the owner's own picture always wins.
- A client that gave up fetching a picture keeps it failed across ordinary chat changes and
  retries only on reconnect (`welcome`) or a new picture ID (web `useBlobUrl`, iOS
  `BlobLoader`).

## Validation

`cargo nextest run -p vendetta-pictures`, `-p vendetta-agents pictures`, and
`-p vendetta-app avatars`.
