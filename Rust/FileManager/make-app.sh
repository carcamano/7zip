#!/bin/sh
# make-app.sh
# SPDX-License-Identifier: LGPL-2.1-or-later
#
# Builds "target/7-Zip Mac GUI.app" with an ad-hoc signature, for use on this Mac.

set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
target=${CARGO_TARGET_DIR:-$here/target}
name="7-Zip Mac GUI"
binary=sevenzip-mac-gui
export MACOSX_DEPLOYMENT_TARGET=11.0

cargo build --release --locked --manifest-path "$here/Cargo.toml" --target-dir "$target"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -n 1)

app="$target/$name.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/release/$binary" "$app/Contents/MacOS/$binary"
cp "$here/icon/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
sed "s/@VERSION@/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
