# Apps: extensions and pins

The share extension and Home Screen pins ([Apps](apps.md); contract: docs/app-protocol.md, Home Screen pins).

- The share extension (`ios/Share`, VendettaKit's `ShareQueue`) never connects to Vendetta: it copies files into the App Group with a target and caption record and opens `vendetta://share/<id>`. The app takes each share by renaming it out of the queue, so it is sent once (`App/Sources/Model/Shares.swift`). `ShareQueue` stays plain Foundation so the extension links no Rust kit.
- The Pins widget (`ios/Widgets/HomePinsWidget.swift`) reads the `home` list the app writes into the App Group, through VendettaKit's plain-Foundation `HomePins`. isim draws no widgets: the widget is checked only by `HomePinsTests` and a signed build.
- A pin's `/pin.webmanifest` and `/pin-icon.svg` are made from the link alone by `app_web.rs` `pin_file`; `web/mock/home.ts` serves the same: change both together. The page tags come from `pins_pages.rs` and `plugins/apps/src/instances.rs` `with_app_meta`.

## Validation

Integration tests here run at Deploy, not in the gate; run one by hand when you change it.

`cargo nextest run -p vendetta-app home_pins page_meta pin_s_manifest`, `tests/app_transport.py`, `ios/scripts/kit-test.sh`, `ios/scripts/isim-home-pins.sh`, web `e2e/home-pins.spec.ts`.
