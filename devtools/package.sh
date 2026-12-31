#!/bin/bash
# Builds the Linux packages: dist/Funkturm-<version>-linux-x86_64.AppImage and .tar.gz
# Runs inside an old system, so that the program starts on every newer one:
#   docker run --rm -v "$PWD:/src" -e RUST_VERSION=1.101.0 ubuntu:22.04 bash /src/devtools/package.sh
set -eu
if [[ ! -e /.dockerenv ]]; then
    echo "Run this in a container, see the comment at the top." >&2
    exit 1
fi
cd "$(dirname "$0")/.."
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -yq --no-install-recommends ca-certificates curl gcc g++ make cmake pkg-config binutils \
    libasound2-dev libfontconfig-dev libxkbcommon-x11-0 squashfs-tools

export CARGO_HOME="$PWD/target/linux/cargo" CARGO_TARGET_DIR="$PWD/target/linux" RUSTUP_HOME=/opt/rustup
curl -sSf --proto '=https' https://sh.rustup.rs |
    sh -s -- -y --no-modify-path --profile minimal --default-toolchain "${RUST_VERSION:-stable}"
"$CARGO_HOME/bin/cargo" build --locked --profile dist -p funkturm
program="$CARGO_TARGET_DIR/dist/funkturm"

# Every desktop has these. Anything else would have to go into the AppImage.
needed=$(readelf -d "$program" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
unknown=$(grep -vxE 'libasound\.so\.2|libfontconfig\.so\.1|libgcc_s\.so\.1|lib[cm]\.so\.6|ld-linux-x86-64\.so\.2' <<<"$needed" || true)
if [[ -n $unknown ]]; then
    echo "New system libraries, bundle them or allow them here: $unknown" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/app/Cargo.toml | head -1)
name="Funkturm-$version-linux-x86_64"
work=$(mktemp -d)
mkdir -p dist

mkdir "$work/$name"
cp "$program" README.md LICENSE crates/app/assets/icon.png packaging/funkturm.desktop "$work/$name/"
cp crates/app/assets/fonts/OFL.txt "$work/$name/LICENSE Fraunces.txt"
install -m755 packaging/install.sh "$work/$name/"
tar -C "$work" --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"

# An AppImage is a small program that unpacks what follows it: a compressed folder.
app="$work/app"
install -Dm755 "$program" "$app/usr/bin/funkturm"
install -Dm755 packaging/AppRun "$app/AppRun"
install -m644 packaging/funkturm.desktop crates/app/assets/fonts/OFL.txt LICENSE "$app/"
install -m644 crates/app/assets/icon.png "$app/funkturm.png"
ln -s funkturm.png "$app/.DirIcon"
mkdir "$app/usr/lib"
cp -L /usr/lib/x86_64-linux-gnu/{libxkbcommon-x11.so.0,libxkbcommon.so.0,libxcb-xkb.so.1} "$app/usr/lib/"
mksquashfs "$app" "$work/app.squashfs" -root-owned -noappend -comp zstd -Xcompression-level 19 -quiet -no-progress
curl -sSfL -o "$work/runtime" https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $work/runtime" | sha256sum -c
cat "$work/runtime" "$work/app.squashfs" >"dist/$name.AppImage"
chmod 755 "dist/$name.AppImage"

chown -R --reference=. dist target
ls -l dist/"$name".*
