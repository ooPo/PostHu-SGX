#!/bin/sh
# Builds PostHu-SGX.app, a universal (Apple Silicon and Intel) app bundle,
# plus a universal posthu-tool, from release builds of both architectures:
#
#   scripts/macos-app.sh <output dir>
#
# Needs the Rust targets aarch64-apple-darwin and x86_64-apple-darwin, CMake
# and the Xcode command line tools. SDL3 is compiled in, so the app needs
# nothing installed. The bundle is signed ad hoc (no Apple Developer ID),
# which is what Apple Silicon requires to run it at all.
set -eu
out=$1
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The oldest macOS supported; SDL3 and Rust both reach back further.
export MACOSX_DEPLOYMENT_TARGET=11.0
# SDL's availability checks (@available) call a helper in clang's runtime
# library, which Rust's link leaves out.
runtime="$(xcrun clang -print-resource-dir)/lib/darwin/libclang_rt.osx.a"
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=$runtime"

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked --target "$target" \
        -p posthu-sgx -p posthu-tools --features posthu-sgx/bundled-sdl
done

app="$out/PostHu-SGX.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for bin in posthu-sgx posthu-tool; do
    case $bin in
        posthu-sgx) dest="$app/Contents/MacOS/$bin" ;;
        *) dest="$out/$bin" ;;
    esac
    lipo -create -output "$dest" \
        "target/aarch64-apple-darwin/release/$bin" \
        "target/x86_64-apple-darwin/release/$bin"
done

cp assets/PostHu-SGX.icns "$app/Contents/Resources/"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>PostHu-SGX</string>
    <key>CFBundleDisplayName</key>
    <string>PostHu-SGX</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.oopo.posthu-sgx</string>
    <key>CFBundleIconFile</key>
    <string>PostHu-SGX</string>
    <key>CFBundleExecutable</key>
    <string>posthu-sgx</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>LSMinimumSystemVersion</key>
    <string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.games</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" > /dev/null

codesign --force --sign - "$out/posthu-tool"
codesign --force --sign - "$app"
echo "$app (version $version)"
