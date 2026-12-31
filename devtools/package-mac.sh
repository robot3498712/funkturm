#!/bin/bash
# Builds the Mac package, for Apple and Intel chips: dist/Funkturm-<version>-macos-experimental.dmg
# Needs a Mac with Xcode's command line tools, CMake and Rust with both targets.
set -eu
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
# LAME asks which Intel processor it runs on. The answer is in the compiler's own library, which Rust leaves out.
export CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS="-C link-arg=$(clang --print-libgcc-file-name)"
clang --print-libgcc-file-name
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked --profile dist -p funkturm --target $target
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)
work=$(mktemp -d)
app="$work/image/Funkturm.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist
lipo -create -output "$app/Contents/MacOS/funkturm" target/{aarch64,x86_64}-apple-darwin/dist/funkturm
sed "s/VERSION/$version/" packaging/Info.plist >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp LICENSE crates/app/assets/fonts/OFL.txt "$app/Contents/Resources/"

icons="$work/funkturm.iconset"
mkdir "$icons"
for size in 16 32 128 256; do
    sips -z $size $size crates/app/assets/icon.png --out "$icons/icon_${size}x$size.png" >/dev/null
done
cp "$icons/icon_32x32.png" "$icons/icon_16x16@2x.png"
cp "$icons/icon_256x256.png" "$icons/icon_128x128@2x.png"
iconutil -c icns -o "$app/Contents/Resources/funkturm.icns" "$icons"

# Not registered with Apple. Apple chips refuse programs without any signature, so it gets a plain one.
codesign --force --sign - "$app"
codesign --verify --strict "$app"

ln -s /Applications "$work/image/Applications"
cp packaging/mac-first-start.txt "$work/image/Read me first.txt"
image="dist/Funkturm-$version-macos-experimental.dmg"
# Sometimes something else still holds the image for a moment.
for attempt in 1 2 3; do
    hdiutil create -ov -volname Funkturm -srcfolder "$work/image" -format UDZO "$image" && break
    [[ $attempt -lt 3 ]]
    sleep 5
done
ls -l "$image"
