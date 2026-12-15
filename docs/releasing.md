# Releasing the macOS app

A release is a universal `Una.app`, signed with the team's Developer ID,
notarized and stapled, shipped on GitHub Releases as:

| asset | what |
| --- | --- |
| `Una_<v>_universal.dmg` | signed, notarized, stapled disk image (for people) |
| `Una_<v>_universal.zip` | the stapled app, zipped |
| `Una.app.tar.gz` + `.sig` | the same app for the updater, and its minisign signature |
| `latest.json` | the update manifest |
| `SHA256SUMS` | checksums of all of the above |

## The updater

`tauri-plugin-updater` (macOS only) reads
`https://github.com/justin06lee/una/releases/latest/download/latest.json` —
GitHub's "latest" skips drafts and pre-releases. If its `version` is newer, Una
asks, downloads `Una.app.tar.gz`, checks its signature against the `pubkey` in
`apps/desktop/src-tauri/tauri.conf.json`, replaces the app in place and
relaunches. It checks 5 s after launch and from the tray's **Check for
Updates…** (src/updater.rs).

- The private key is in ghostly as **una updater signing key (tauri minisign)**.
  Losing it means shipping a release with a new `pubkey` that users install by
  hand once.
- `UNA_UPDATE_ENDPOINT=<url>` points a run at another manifest, and
  `--install-update` installs without asking: that's how an update is tested
  (below). The signature check still applies.

## Steps

The Developer ID identity and the notary credentials live only on the signing
Mac; anything can build. Bump the version in `client/Cargo.toml` and
`apps/desktop/src-tauri/tauri.conf.json`, merge, then:

```sh
# 1. Build Mac (rust, bun, tauri-cli): unsigned universal app
client/scripts/macos-release/build.sh /tmp/una-rel      # -> /tmp/una-rel/Una.app

# 2. Signing Mac, in its GUI session (the login keychain is locked over ssh):
#    copy Una.app + apps/desktop/src-tauri/Entitlements.plist into one folder
NOTARY_PROFILE=<notarytool profile> client/scripts/macos-release/sign.sh <folder>
#    -> stapled Una.app, Una_<v>_universal.zip/.dmg, notarization.txt

# 3. Back on the build Mac, with the signed folder: updater files + checksums
#    (feed the key through the environment, never argv)
TAURI_SIGNING_PRIVATE_KEY=$(ghostly get "una updater signing key (tauri minisign)" --field pass) \
  client/scripts/macos-release/manifest.sh <folder> v<v>

# 4. Tag and publish
git tag -a v<v> -m "una v<v>" && git push origin v<v>
gh release create v<v> <folder>/{Una_<v>_universal.dmg,Una_<v>_universal.zip,Una.app.tar.gz,Una.app.tar.gz.sig,latest.json,SHA256SUMS}
```

Check before publishing: `spctl -a -vv Una.app` says
`source=Notarized Developer ID`, and `xcrun stapler validate` passes for the
app and the dmg.

## Testing an update

On a Mac, with release N unpacked in a temp folder and a signed N+1 served
locally (build it with `--config '{"version":"<N+1>"}'`, sign it, and run
`manifest.sh` with `URL_BASE=http://127.0.0.1:8765`):

```sh
UNA_UPDATE_ENDPOINT=http://127.0.0.1:8765/latest.json \
  /tmp/t/Una.app/Contents/MacOS/una-desktop --install-update
```

Una should log `update available`, swap `/tmp/t/Una.app` for N+1 and
relaunch it. A tampered tarball or `.sig` must be refused.

## Permissions when the signature changes

macOS ties Microphone and Accessibility grants to the app's designated
requirement. Updates keep the same Developer ID and bundle id, so grants
survive. Moving from an ad-hoc build to a signed release (or the other way)
does not: quit Una, reset its grants (`tccutil reset Microphone sh.tenet.una`,
`tccutil reset Accessibility sh.tenet.una`), install the release and grant
them again.
