#!/bin/sh
# Regenerates the app icons from assets/icon.svg (needs rsvg-convert, from
# librsvg, and macOS's iconutil). The results are committed, so building
# the app doesn't need either tool.
set -eu
cd "$(dirname "$0")/.."
set_dir=$(mktemp -d)/icon.iconset
mkdir -p "$set_dir"
for size in 16 32 128 256 512; do
    rsvg-convert -w $size -h $size assets/icon.svg -o "$set_dir/icon_${size}x${size}.png"
    double=$((size * 2))
    rsvg-convert -w $double -h $double assets/icon.svg -o "$set_dir/icon_${size}x${size}@2x.png"
done
iconutil -c icns -o assets/PostHu-SGX.icns "$set_dir"
rm -rf "$(dirname "$set_dir")"
echo assets/PostHu-SGX.icns
