#!/bin/bash
# The updater files for a notarized Una.app: Una.app.tar.gz, its minisign
# signature and latest.json, plus SHA256SUMS over the release assets.
#   manifest.sh DIR TAG [NOTES]
# DIR holds the stapled Una.app and the .zip/.dmg from sign.sh. Needs
# tauri-cli and the updater key in TAURI_SIGNING_PRIVATE_KEY (with
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD if it has one) — never on the command
# line. URL_BASE overrides where latest.json says the tarball is.
set -euo pipefail
dir=$1 tag=$2 notes=${3:-"See https://github.com/justin06lee/una/releases/tag/$2"}
: "${TAURI_SIGNING_PRIVATE_KEY:?the updater key goes in TAURI_SIGNING_PRIVATE_KEY}"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=${TAURI_SIGNING_PRIVATE_KEY_PASSWORD-}
cd "$dir"
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' Una.app/Contents/Info.plist)
case $tag in # v<version>, or v<version>-<suffix> for a test pre-release
"v$version" | "v$version"-*) ;;
*) echo "Una.app is $version, the tag is $tag" >&2; exit 1 ;;
esac
xcrun stapler validate Una.app
url_base=${URL_BASE:-https://github.com/justin06lee/una/releases/download/$tag}

rm -f Una.app.tar.gz Una.app.tar.gz.sig
COPYFILE_DISABLE=1 tar --no-xattrs -czf Una.app.tar.gz Una.app
cargo tauri signer sign Una.app.tar.gz >/dev/null
sig=$(cat Una.app.tar.gz.sig)

python3 -I - "$version" "$notes" "$url_base/Una.app.tar.gz" "$sig" >latest.json <<'PY'
import datetime, json, sys
version, notes, url, sig = sys.argv[1:]
entry = {"signature": sig, "url": url}
print(json.dumps({
    "version": version,
    "notes": notes,
    "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    # One universal app serves both: the updater looks up {os}-{arch}.
    "platforms": {"darwin-aarch64": entry, "darwin-x86_64": entry},
}, indent=2))
PY
shasum -a 256 Una_"$version"_universal.dmg Una_"$version"_universal.zip Una.app.tar.gz Una.app.tar.gz.sig latest.json >SHA256SUMS
cat SHA256SUMS
