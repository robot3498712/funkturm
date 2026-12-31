# Checks

Run from the repository root in PowerShell. Windows needs Rust MSVC, the C++ build tools, CMake, Python 3 and FFmpeg with ffprobe. The Linux helpers use Debian 13 amd64, Python 3, gcc, g++, make and a user Rust installation in ~/.cargo. They unpack missing CMake and Icecast packages under the user's home directory.

```powershell
cargo build
cargo test
cargo clippy --all-targets
cargo build --release
(Get-Item target/release/funkturm.exe).Length
python devtools/fixtures.py
cargo test -p funkturm-core --test formats -- --ignored
./devtools/snapshot.ps1
wsl.exe -d Debian --exec bash /mnt/c/skripthost/!GIT/Funkturm/devtools/test.sh
wsl.exe -d Debian --exec bash /mnt/c/skripthost/!GIT/Funkturm/devtools/radio.sh
python -B devtools/verify.py
```

`cargo test` covers the mixer (crossfades, mixing by hand, loudness, mic, jingles), effects, recording and reconnecting, without a sound card or network.

## The whole app against a local station

```powershell
cargo build --release -p funkturm --features png
python -B devtools/live.py target/release/funkturm.exe
python -B devtools/live.py target/release/funkturm.exe opus
```

If a local Icecast answers on port 18000 (`wsl.exe -d Debian --exec bash /mnt/c/.../devtools/icecast.sh start`, afterwards `stop`), that is used, otherwise `fakecast.py`, a small stand-in. Before a release, test against the real one.

The app plays three tracks with Japanese, Icelandic and Arabic names, goes live while muted and records. A listener connection saves what arrives as `devtools/local/live.mp3`; the window is saved as `live.png`.

The `png` feature is for tests only: it reads the `FUNKTURM_SNAPSHOT`, `FUNKTURM_PAGE`, `FUNKTURM_PLAY`, `FUNKTURM_WAIT`, `FUNKTURM_MOUSE` (a path to press and drag along, `x,y x,y`) and `FUNKTURM_PASSWORD` variables and never touches the password store. Build releases without it. `FUNKTURM_DATA` moves the settings folder in every build.

`devtools/shots.py` takes pictures of the window with given settings, several at once. `devtools/place.py` moves the real window, closes it and checks that it comes back in the same place.

`devtools/effects.py` streams noise with different effects and compares what listeners receive.

`devtools/load.py` measures CPU time and memory while idle and playing.

`devtools/icon.py` draws the app icon and the logo on the About page, `devtools/font.py` cuts the heading font from Fraunces.

## The parts

The generated tones, long paths, listener recording and window snapshot live under ignored `devtools/local`. The screenshot feature feeds tagged files into the same queue reader and captures the rendered Slint window. Check Explorer drops separately by dragging into each half after resizing and moving the window.

The radio test starts local Icecast on loopback ports 18000 and 18001, runs the Rust example, verifies admin XML and saves a single listener connection. The on-demand relay requests /dj, which falls back to /auto. Starting the relay on demand avoids a two-minute retry after an initial request before the automatic source exists. The test stops the fixture when it exits. Run verify.py afterwards for an independent decode of both channels. Icecast 2.4 can cut an MP3 frame during a source change. Inspect FFmpeg diagnostics as well as the tone sequence.

## Manual local stream

Use `icecast.sh start` and `icecast.sh stop` with the same WSL prefix. Set FUNKTURM_PASSWORD in the process environment to the local test source password from icecast.sh. Keep real credentials out of the shell history. These protocols send credentials in clear text.

```powershell
cargo run -p funkturm-core --example stream -- 127.0.0.1 18000 /dj "Night show" 123456 Jazz devtools/local/0.flac devtools/local/1.flac
```

Use `shoutcast` instead of the mount for a v1 source login on the base port plus one. The example uses a single 192 kbps MP3 encoder across files. The file reader and encoder run outside any audio callback. Metadata uses a separate worker.

## Desktop drops

Slint 1.19.1's winit backend does not translate OS file events into Slint DropArea events. The app uses its winit 0.30 event hook. DroppedFile preserves the PathBuf but omits the point. Explorer captures the mouse, so Windows reads GetCursorPos and subtracts the client origin in physical pixels. Linux uses X11 QueryPointer with the same calculation. The queues share the window equally. Native Wayland needs another drop integration. Keep the winit adapter under review on Slint upgrades.

## Packages

GitHub builds them: `.github/workflows/build.yml` runs the tests on Windows, Linux and a Mac for every push and pull request. Started by hand it also makes the packages, to download from the run. A tag such as `v0.2.4`, matching the version in `crates/app/Cargo.toml`, puts them into a draft release that you check and publish.

`devtools/package.ps1` makes the Windows zip here, in `dist/`. `devtools/package.sh` makes the AppImage and the tar.gz in an Ubuntu 22.04 container; the command is at its top. The Linux program needs at least the glibc of the system it is built on, which is why that system is an old one. `devtools/package-mac.sh` makes the disk image on a Mac, signed only for itself, so that macOS asks before the first start. `devtools/smoke.sh` starts a Linux package on an invisible screen and takes a picture; `devtools/smoke-mac.sh` does so on a Mac. Never build packages with the `png` feature: it contains the test hooks.

The AppImage holds only the program and three keyboard libraries that some desktops lack. Everything else it needs is part of every desktop, and `package.sh` stops if that changes. The actions, the AppImage runtime and Rust are pinned to exact versions: update them on purpose.

Without a usable graphics driver the app starts itself again with `SLINT_BACKEND=winit-software`. Set that variable to test this way of drawing.
