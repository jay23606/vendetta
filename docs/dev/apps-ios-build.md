# iOS builds and CI

User page: `docs/apps.md`; checks: [apps-ios-checks.md](apps-ios-checks.md).

## Build

Unsigned IPA on a Mac (sign on device or with your own account):

```sh
cd ios
make project                                   # regenerate the Xcode project (XcodeGen)
make mobile-build-ipa IPA_OUTPUT=$PWD/Vendetta.ipa
```

### Signed builds from CI

`.forgejo/workflows/ios.yml` (Mac runner) builds the unsigned IPA, signs it per identity (`ios/scripts/ci-sign.sh`), and publishes each as an install page on R2 (`publish-ota.py`). Install links are in `summary.txt` on the `ci-logs` branch (`install NAME: URL`); test-host crash reports in `crashes/` there. Signing runs whenever an IPA was built, even if tests failed. Version is `VERSION`, build is run number + 34.

| Secret | Holds |
| --- | --- |
| `IOS_SIGNING_<NAME>` | One identity: JSON with `p12` and `profile` (base64), `password`, `prefix` (its R2 folder), optional `share_profile` (base64) and `display_name` |
| `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | S3 keys of a Cloudflare token with R2 object read/write on the IPA bucket only |
| `IOS_APPSTORE_SIGNING` | App Store identity: `p12`, `profile`, `share_profile` (base64), `password` |
| `ASC_API_KEY` | App Store Connect API key: `key_id`, `issuer_id`, `p8` |

- Each identity signs with its own bundle ID, team, and push environment, so each is a separate app (`adhoc/dev.gngeorgiev.vendetta.dev` is "Vendetta Dev").
- Add one: put `adhoc.p12`, `adhoc.password`, `adhoc.mobileprovision`, optional `share.mobileprovision` and `display_name` in a folder, then `ios/scripts/set-signing-secret.py adhoc DIR PREFIX < forgejo-token`. App Store secrets: `set-signing-secret.py appstore DIR` and `asc-key DIR`.
- With both App Store secrets set, each run also uploads to TestFlight (`summary.txt`: `testflight: uploaded` or `FAILED`); runs with `test_prefix` skip it and publish under that folder. The store app is "Vendetta Terminal"; the home screen shows "Vendetta".
- The share extension needs `share_profile` (bundle ID + `.share`); without it the app installs without the extension. Both profiles need the App Group `group.` + bundle ID. App Groups can only be created and assigned in the developer portal, not the API. Changing an App ID's capabilities invalidates its profiles: make new ones and store the identities again.
- The Mac caches checkout and builds in `~/Library/Caches/vendetta-ci/ios` (reset past 30 GB); run the workflow with `clean` to build from scratch.
