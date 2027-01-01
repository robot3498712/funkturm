<img src="crates/app/assets/logo.svg" width="128" alt="Funkturm logo">

# Funkturm

Live radio from your computer: two decks, two queues, a microphone and a stream to your station. Works with Icecast and Shoutcast servers.

Pictures and a guide are in the [wiki](https://github.com/robot3498712/funkturm/wiki).

## Your first show

1. Windows: unpack the zip and start `funkturm.exe`; nothing needs to be installed. Windows may warn about an unknown publisher the first time: **More info**, then **Run anyway**. Linux: make the `.AppImage` file executable (in its properties, or `chmod +x`) and start it. It runs on Ubuntu 22.04, Debian 12 and anything newer. To have Funkturm in your application menu, unpack the `.tar.gz` instead and run `install.sh`. Mac: see below.
2. If your station gives you a preset, drop it on the window. Funkturm tells you what you still need to fill in. A personal preset can include your password. Keep that file private. Otherwise enter your station's details under **Settings, Station**. **Test connection** checks them without going on air.
3. Drag music files or folders into a queue, or use **+ Files** and **+ Folder**.
4. Press **Play** on a deck, then **Go live**.

With **Auto mix** on, Funkturm crosses over to the next track by itself and takes turns between the decks. One queue is enough. You can take over whenever you like: move the crossfader, press **Fade to B** (or A), or load any track on a deck by double-clicking it.

- Once you have crossed over completely, the old track is done and the deck gets its next one. In between, both play and you can go back.
- **Next** throws the loaded track out. **Unload** puts a track nobody has heard back at the front of its queue; the deck then stays empty until you load a track or press **Next**.
- Played tracks do not come back by themselves. After a restart the track that was on air waits where it stopped.

## On a Mac

The Mac version is **experimental**: it is built and started automatically, but nobody has yet tried sound, microphone or a real broadcast with it. It needs macOS 11 or later, on Apple or Intel chips. Reports are welcome.

Open the `.dmg` and drag Funkturm onto Applications. macOS refuses the first start, because Funkturm is not registered with Apple: open **System Settings, Privacy & Security** and click **Open Anyway**. In the shortcuts below, use Cmd instead of Ctrl.

## Good to know

- **Mute here** silences only your computer. Your listeners keep hearing the show.
- When nothing plays and the mic is off, the broadcast ends by itself after 15 seconds, or a minute if you have only just gone live. A countdown warns you, and **Stay on air** stops it. Quiet passages never end the show.
- **Check title** marks tracks without proper tags, where artist and title come from the file name. Click it to correct them. Your music files are never changed.
- Tracks are measured in the background and played equally loud. Silence at the start and end is skipped. Both can be switched off under Mixing.
- If the connection drops, Funkturm reconnects by itself while the music plays on.
- **Record** saves the show as MP3 with a tracklist and a cue sheet in your music folder.
- Right-click a track to edit it, pre-listen in headphones or load it. Pre-listening needs a second sound output, chosen under Sound & recording.
- Colours, dark and light mode, text size and font are under **Settings, Look**.
- Windows and Linux draw in software by default, macOS uses the graphics chip. You can change **Draw with the graphics chip** under **Settings, Look** and restart Funkturm to try it.
- **Mic**: click to switch it on and off, or hold it while you talk.
- Your voice and jingles turn the music down for as long as they last.

| Keys | |
|---|---|
| Ctrl+M | Microphone on and off |
| Ctrl+Enter | Fade to the other deck |
| Delete | Remove the selected tracks |
| Ctrl+A | Select the whole queue |
| Alt+Up, Alt+Down | Move the selected tracks |
| Ctrl + and Ctrl - | Text size, Ctrl+0 for normal |

Plays FLAC, MP3, Opus, Ogg Vorbis, WAV, AIFF, AAC, M4A and ALAC.

Queues and settings are kept in your user profile (`%APPDATA%\Funkturm` on Windows, `~/.config/Funkturm` on Linux, `~/Library/Application Support/Funkturm` on a Mac), passwords in the password store of your system.

## Building it

Rust 1.95 or later, a C compiler and CMake: `cargo build --release`. Stations can read [docs/PRESETS.md](docs/PRESETS.md) to offer a preset file. See [devtools/README.md](devtools/README.md) for the tests and [docs/SPEC.md](docs/SPEC.md) for the design.

## Licence

AGPL-3.0. The headings use a cut of Fraunces under the [SIL Open Font License](crates/app/assets/fonts/OFL.txt). The sound effects follow the DSP engine of Felicity by Hamza Rizwan as used in Funkloch.
