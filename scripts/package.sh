#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

app="${1:-dist/Presswrite.app}"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
image="${2:-dist/Presswrite-$version.dmg}"
mkdir -p .build "$(dirname "$image")"
codesign --verify --deep --strict "$app"

stage=$(mktemp -d .build/presswrite-installer.XXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/payload"
ditto "$app" "$stage/payload/Presswrite.app"
ln -s /Applications "$stage/payload/Applications"

hdiutil create -quiet -srcfolder "$stage/payload" -volname "Install Presswrite" \
    -fs HFS+ -format UDZO -imagekey zlib-level=3 "$stage/Presswrite.dmg"
hdiutil verify -quiet "$stage/Presswrite.dmg"
mv -f "$stage/Presswrite.dmg" "$image"
echo "Packaged $image"
