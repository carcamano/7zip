#!/bin/sh
# make-icon.sh
# SPDX-License-Identifier: LGPL-2.1-or-later
#
# Draws AppIcon.icns from the SVG files, with the tools of macOS. It is needed only after a
# change of these files, because AppIcon.icns is in the repository.

set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/AppIcon.iconset"

# draw <source> <size of the source> <size in pixels> <name>
draw() {
    sed "s/width=\"$2\" height=\"$2\" viewBox/width=\"$3\" height=\"$3\" viewBox/" \
        "$here/$1.svg" > "$work/$4.svg"
    sips -s format png "$work/$4.svg" --out "$work/AppIcon.iconset/icon_$4.png" > /dev/null
}

draw logo-16 16 16 16x16
draw logo-32 32 32 16x16@2x
draw logo-32 32 32 32x32
draw logo 1024 64 32x32@2x
draw logo 1024 128 128x128
draw logo 1024 256 128x128@2x
draw logo 1024 256 256x256
draw logo 1024 512 256x256@2x
draw logo 1024 512 512x512
draw logo 1024 1024 512x512@2x
iconutil -c icns "$work/AppIcon.iconset" -o "$here/AppIcon.icns"
