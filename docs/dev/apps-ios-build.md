# iOS builds and CI

User page: `docs/apps.md`; checks: [apps-ios-checks.md](apps-ios-checks.md).

## Build

Unsigned IPA on a Mac (sign on device or with your own account):

```sh
cd ios
make project                                   # regenerate the Xcode project (XcodeGen)
make mobile-build-ipa IPA_OUTPUT=$PWD/Vendetta.ipa
```

### TestFlight

Each deploy whose changes touch `ios/` uploads one TestFlight build, split so the App Store keys stay on the deploy host:

- The Mac builds the unsigned IPA in its own worktree: `scripts/kit.sh apple`, then `KIT_BUILT=1 scripts/build-ipa.sh OUT.ipa N`, with N one above App Store Connect's highest build number. It copies the IPA and its SHA-256 to the deploy host.
- The deploy host checks the checksum, signs the IPA with `ios/scripts/sign-ipa.sh` (`SIGNING_DIR` holding the App Store identity: `adhoc.p12`, `adhoc.password`, and the app's, `share`, and `widget` profiles), uploads it with `ios/scripts/testflight-upload.py` (`ASC_KEY_ID`, `ASC_ISSUER_ID`, `ASC_KEY_FILE`), and waits until App Store Connect reports the build `VALID`.

Version is `VERSION`; Apple refuses a build number twice. The store app is "Vendetta Terminal"; the home screen shows "Vendetta".

### Signing

- `sign-ipa.sh` signs on Linux or macOS with `rcodesign`; bundle IDs, team, App Groups, and push environment come from the profiles. Each identity is a separate app (`dev.gngeorgiev.vendetta.dev` is "Vendetta Dev").
- The share extension needs its profile (bundle ID + `.share`), the Live Activities extension its own (`.widgets`); without one the app installs without that extension. Profiles need the App Group `group.` + bundle ID. App Groups can only be created and assigned in the developer portal, not the API. Changing an App ID's capabilities invalidates its profiles: make new ones.
