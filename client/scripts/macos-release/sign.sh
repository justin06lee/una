#!/bin/bash
# Sign, notarize and staple Una.app, then make the signed, notarized .dmg and
# the .zip. Runs on the Mac whose keychain has the Developer ID identity, in
# its GUI session (over plain ssh the login keychain is locked). Light work:
# codesign, two notarytool uploads, hdiutil. No building.
#   sign.sh DIR   (DIR holds the unsigned Una.app and Entitlements.plist)
# Env: IDENTITY (default: the team's Developer ID Application),
#      NOTARY_PROFILE (a `notarytool store-credentials` profile).
set -euo pipefail
cd "$1"
IDENTITY=${IDENTITY:-"Developer ID Application: Huiyun Lee (65UN46K6FA)"}
: "${NOTARY_PROFILE:?set NOTARY_PROFILE}"
plist=Una.app/Contents/Info.plist
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")
bid=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")
[ "$bid" = sh.tenet.una ] || { echo "bundle id is $bid, not sh.tenet.una" >&2; exit 1; }

notarize() { # file
  local out id status
  out=$(xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait --timeout 45m --output-format json) || true
  read -r id status < <(python3 -I -c '
import json, sys
try: d = json.loads(sys.stdin.read())
except ValueError: d = {}
print(d.get("id", "?"), d.get("status", "?"))' <<<"$out")
  echo "notarization of $(basename "$1"): $status ($id)"
  echo "$(basename "$1"): $id $status" >>notarization.txt
  if [ "$status" != Accepted ]; then
    [ "$id" = "?" ] || xcrun notarytool log "$id" --keychain-profile "$NOTARY_PROFILE" || true
    exit 1
  fi
}

# Inside out: any nested Mach-O first, then the app with its entitlements.
find Una.app/Contents -type f -perm -u+x ! -path '*/MacOS/una-desktop' -print0 |
  while IFS= read -r -d '' f; do
    file -b "$f" | grep -q Mach-O && codesign --force --timestamp --options runtime --sign "$IDENTITY" "$f"
  done
codesign --force --timestamp --options runtime --entitlements Entitlements.plist --sign "$IDENTITY" Una.app
codesign --verify --strict --deep --verbose=2 Una.app
codesign -d --entitlements - Una.app

rm -f notarization.txt Una-notarize.zip
ditto -c -k --keepParent Una.app Una-notarize.zip
notarize Una-notarize.zip
rm Una-notarize.zip
xcrun stapler staple Una.app
xcrun stapler validate Una.app
spctl -a -vv Una.app

zip=Una_${version}_universal.zip
dmg=Una_${version}_universal.dmg
rm -f "$zip" "$dmg"
ditto -c -k --keepParent Una.app "$zip"

stage=$(mktemp -d)
ditto Una.app "$stage/Una.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname Una -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
rm -rf "$stage"
codesign --force --timestamp --sign "$IDENTITY" "$dmg"
notarize "$dmg"
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl -a -vv -t open --context context:primary-signature "$dmg"
echo "signed: Una.app, $zip, $dmg"
