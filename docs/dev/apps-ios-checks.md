# iOS checks

The iOS app's checks on Linux ([Apps](apps.md) holds the area's rules).

- `ios/scripts/kit-test.sh`: VendettaKit's `swift test` on the kit's Linux library, with the swift.org toolchain (`~/.local/share/swift-toolchains`, `IOS_SWIFT`, or `swift` on `PATH`). On a Mac run `ios/scripts/kit.sh apple` first.
- App changes (`ios/App`, `ios/Share`, `ios/Widgets`, the kit, the project) also run `ios/scripts/linux-check.sh`: builds and links the app, extensions, and VendettaTests for arm64-apple-ios against Apple's SDK. `--isim` then runs VendettaTests in isim; `--isim VendettaTests/Class/testName` runs one.
- isim is never in the gate. `tests/run.py --tier deploy --changed` runs only the VendettaTests that ran what changed (coverage recorded in the shared git folder's `vendetta-isim-impact`); a change to VendettaKit, the kit, the project, or test helpers outside a test function runs them all.

## Setup on this host

- `~/.local/share/vendetta-ios/xcode/current` (or `XCODE_PIECES`): the iPhoneOS SDK, its XCTest, and Xcode's `usr/lib/swift` and `usr/lib/clang`. Never commit them.
- The swift.org Linux toolchain matching Xcode's Swift (`IOS_SWIFT`), LLVM 23's `ld64.lld` (`IOS_LD`), rustup's `aarch64-apple-ios`.
- For isim: isim and `~/.local/share/vendetta-ios/tools` (`isim_shim.py`, `isim_kit.sh`).
- Pages (`WKWebView`) need isim's web engine, which isim releases don't ship. Build `isim/runtime/isim-webkit.c` at the installed release's tag against WebKitGTK 6.0 and `gtk4-broadwayd`:
  `cc -O2 -std=gnu11 $(pkg-config --cflags webkitgtk-6.0 gtk4) isim-webkit.c -o isim-webkit $(pkg-config --libs webkitgtk-6.0 gtk4)`
  and install it as `~/.local/lib/isim/helpers/isim-webkit-VERSION`, or name it in `ISIM_WEBKIT_HELPER`. Without it pages are placeholders and tests needing it skip (`VENDETTA_ISIM_NO_WEB_ENGINE`).

## Gotchas

- isim keeps each AppModel's memory until its process ends: `isim-tests.py` runs one test per process under `systemd-run --user --scope -p MemoryMax=8G`, six at a time (`ISIM_TEST_JOBS`). Never run isim uncapped.
- isim's runtime occasionally segfaults a passing test: a crash is rerun once, the first log kept as `.log.crash`.
- `tests/slot` runs up to `VENDETTA_IOS_SLOTS` (3) iOS checks across checkouts, one per checkout: checks in a checkout share `target/ios-linux` (or `LINUX_CHECK_OUT`).
- What a screen shows for a state is a VendettaTests test on its model (`AppModel` on `MockServer`, knobs as statics or `setenv`), never a scenario: scenarios take minutes and fail under load. Move logic a view decides inline into a type the test can call. Scenarios keep only what the running app alone shows (`scripts/isim-smoke.sh` at Deploy).
- isim's frames and the in-app mock share the main thread: scenario steps wait on the screen (`drive`, `until_has`, `until_says` in `scripts/isim-scenario.sh`), never a fixed `wait`.
- `MUX_LONG_CHAT=N` (with `MUX_LONG_ITEMS`) makes a long chat; isim lays out few in reasonable time, keep N small. `MUX_ARRIVALS=TOPIC` makes a chat busy (every `MUX_ARRIVALS_MS`).
- `MUX_PERF_AGENTS=N` (`MockPerf`) adds N agents of `MUX_PERF_MESSAGES` (2000) messages each, older pages read by `older`; `MUX_PERF_STREAMS` stream turns (`MUX_PERF_STREAM_MS` per agent, 150; the server sends one `progress` per 2 s), `MUX_PERF_MISSED` arrive while the app is away. With `MUX_FRAME_PROBE=1` the chat's probe counts frames away from the end, blank frames, hitches, main-thread busy time and the first frame showing rows; `MUX_PERF_PRINT=1` writes it to `tmp/perf-probe.log`, `MUX_PERF_SCROLL=SECONDS` flicks the chat up then down without touches. `ChatPerfUITests` drive the same flows and run only with `VENDETTA_PERF=1`. Measure without UI tests where you can: their accessibility queries take a third or more of a long chat's main thread.
- isim's web engine always draws pages light, lays a web view out at its scaled size, and takes seconds to answer a page; an iPhone does none of these. Scenarios wait on its log (`ISIM_WEBKIT_DEBUG`) and count its synthetic taps as gestures (`MUX_SYNTHETIC_TAPS`, DEBUG only).
- The Linux build differs from Xcode: iOS 27's `@State` macro has only a macOS plugin, so it compiles against a SwiftUICore copy without it; asset catalogs, Info.plist, signing, and UI tests are not built.
- A VendettaTests test never asks the system for a permission (`VoiceRecorder.askPermission` answers for it): a prompt left unanswered in the test host is recorded as denied when the simulator shuts down, and the UI tests then find it refused.
