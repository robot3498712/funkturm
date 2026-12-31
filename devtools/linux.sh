#!/bin/bash
# Runs cargo in Debian 13 without root: missing build packages are unpacked in the home folder.
set -eu
source "$HOME/.cargo/env"
export CARGO_TARGET_DIR="$HOME/.cache/funkturm/target"
# The test machine has 2 GB of memory.
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
export CARGO_PROFILE_DEV_DEBUG=0
tools="$HOME/.cache/funkturm/tools"
mkdir -p "$tools"
pushd "$tools" >/dev/null
if [[ ! -x usr/bin/cmake ]]; then
    apt-get download cmake cmake-data libarchive13t64 libjsoncpp26 librhash1 libuv1t64
    for file in *.deb; do dpkg-deb -x "$file" .; done
fi
if [[ ! -x usr/bin/pkgconf || ! -e usr/lib/x86_64-linux-gnu/pkgconfig/alsa.pc ]]; then
    apt-get download pkgconf pkgconf-bin libpkgconf3 libasound2-dev libasound2t64 libasound2-data \
        libfontconfig-dev libfreetype-dev libpng-dev libbrotli-dev zlib1g-dev libbz2-dev
    for file in *.deb; do dpkg-deb -x "$file" .; done
fi
popd >/dev/null
export PATH="$tools/usr/bin:$PATH"
export LD_LIBRARY_PATH="$tools/usr/lib/x86_64-linux-gnu"
export LIBRARY_PATH="$LD_LIBRARY_PATH"
export PKG_CONFIG_PATH="$LD_LIBRARY_PATH/pkgconfig:$tools/usr/share/pkgconfig"
export PKG_CONFIG_SYSROOT_DIR="$tools"
cd "$(dirname "$0")/.."
cargo "$@"
