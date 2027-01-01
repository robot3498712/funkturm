# Funkturm: specification

A small cross-platform desktop app for live radio DJs: two queues, a mixer, and a stream to an Icecast or Shoutcast server. It knows no station by name: what is special about one comes from a preset file ([PRESETS.md](PRESETS.md)). Licence: AGPL-3.0-only. Rust, UI in Slint. Windows first, then Linux; macOS is experimental: built, tested and started by GitHub only.

## Structure

Cargo workspace:
- `crates/core` (`funkturm-core`): decoding, tags, loudness, mixer, effects, encoders, server clients. No UI dependency. Testable without a sound card.
- `crates/app` (`funkturm`): Slint UI, settings, glue. The release is one executable.

Main crates: symphonia and libopus (decoding), lofty (tags), cpal (sound devices), LAME (MP3), ebur128, rubato, rtrb, rustls, keyring, rfd, Slint with software and OpenGL drawing.

## Audio path

deck A, deck B (each: track gain, deck volume) -> crossfade -> music effects -> ducking -> + mic -> limiter -> programme bus

The programme bus feeds two independent consumers:
1. **Stream and recording**: encoder thread. Never affected by local volume, mute or a sound device failing.
2. **Local monitor**: monitor volume and **Mute here** -> sound card.

The engine renders on its own thread, paced by a monotonic clock, in 32-bit float stereo at 44.1 kHz. The monitor adapts to the sound card's clock with a small adaptive resampler or drift correction, so neither drift nor unplugging the card disturbs the stream. Pre-listen (cue) goes to a second, optional sound device and never to the programme.

The mixer waits for the next 10 ms block. Silence keeps the same timing, look-ahead and device buffer fill as music. The scanner reads cached results on its own thread.

## Decks and queues

- Two decks side by side, each with its own queue. Drag tracks inside a queue, between queues and in from the file manager; also add files/folders, remove, clear, multi-select, keyboard use. Files dropped from outside land in the queue they are dropped on.
- **Auto** mode alternates between the decks and crossfades at the end of each track; if one queue is empty it carries on with the other. The DJ can take over at any time: crossfader by hand, fade now, skip, seek, pause, load any queued track next.
- Crossfade: length (0 to 20 s), curve (equal power default, linear), optional trimming of silence at start and end. Tracks shorter than two fades get a shorter fade.
- A track is finished once the crossfader has reached the other, playing deck, with or without auto mode; the last 2 % count as the end. A finished or paused track the audience has heard never starts by itself again and never returns to a queue. The one exception: an outgoing track that is still running takes over if nothing else is left.
- The fade button names its target and only leads on to the newer track, never back.
- An unloaded deck stays empty until something is loaded, Next is pressed or the show would fall silent.
- Queues, positions and settings survive a restart and a crash (atomic writes). An unreadable file is marked and skipped, never stops the show.
- Position, remaining time and a waveform per deck.

## Formats

In: FLAC, MP3, Opus, Ogg Vorbis, WAV, AIFF, AAC/M4A, ALAC. Any sample rate, mono and multichannel mixed to stereo.

## Loudness

Per track: ReplayGain tags or measured EBU R128 loudness (background scan, cached by path, size and mtime). Target default -16 LUFS (setting). Positive gain is bounded; the limiter at the end of the chain (default -1 dBFS, look-ahead) is always on.

## Tags

- Artist, title, album from tags. Missing or empty: suggested from the file name (`Artist - Title`, `NN - Artist - Title`, `NN. Artist - Title`, underscores), marked as a guess. No separator: the file name is the title.
- Any entry can be corrected in the queue by hand. Corrections belong to the queue entry and what is sent to the station; **music files are never modified**.
- The exact text that will be sent is visible before it goes out. Free text can be sent at any time and stays until the next track.
- Full Unicode incl. CJK, Arabic, Hebrew, Cyrillic, combining marks and emoji, in names, paths, tags, UI and stream titles. Text is sent as typed (no normalisation).

## Stations (profiles)

Any number of saved stations. Preset files fill in what is known, relabel fields and hide the ones that are not needed.

Protocols:
- **Icecast 2** (2.4 and later): `PUT` with `Expect: 100-continue`; falls back to the `SOURCE` method for older servers. Optional TLS.
- **Shoutcast** v1 style login (port + 1, password line, `OK2`, `icy-` headers); also reaches Shoutcast 2 servers (`password:#sid` / `user:password:#sid`).

Encodings: MP3 (CBR 64 to 320) and, for Icecast, Ogg Opus. AAC is not planned (encoder licensing).

Titles: MP3 -> `/admin/metadata?mode=updinfo&mount=...&charset=UTF-8&song=...` (Icecast) or `/admin.cgi?mode=updinfo&pass=...&song=...` (Shoutcast). Ogg -> new logical stream with new comments. Title updates are delayed so they match what is heard at the server as well as possible, and are sent on their own thread.

Passwords live in the operating system's credential store, never in settings, sessions or logs. If saving fails, tell the DJ and keep the password for this session.

A personal version 1 preset can supply a password. Public presets must omit it. A non-empty password replaces the one for the same station and works immediately for testing and going live. An empty or missing password leaves the existing one alone. A different protocol, host, port, mount or encryption setting creates a separate station with only the password from the new file. Importing opens the station settings and tells the DJ whether they can go live or what is missing. End the broadcast before importing.

A dropped connection reconnects by itself with growing delays (1 s to 30 s) while the show plays on; the title is sent again after reconnecting. Clear messages: wrong password, mount in use by another DJ, wrong mount, server full, not reachable.

"Test connection" checks address and password without going on air: Icecast looks at the password of an admin request it then refuses. A mount in use by another DJ only shows when going live.

The number of listeners comes from the public `/status-json.xsl` of an Icecast server, asked every 20 s while on air. It is searched rather than parsed, because some versions write invalid JSON. Nothing is shown if the server does not tell.

## Look

Funk, sleaze and platform boots, related to Funkloch: sunset rings from plum to gold, records as knobs and deck labels (lit while playing; turning ones were too distracting), a cut of Fraunces for headings and the loud buttons. The logo on the About page is too detailed for an icon, so the icon is a plain version of it; both are drawn by `devtools/icon.py`, the font cut by `devtools/font.py`.

- Five colour schemes, each for dark and light mode; both are tables in `types.slint`. The mode can follow the system.
- All text and everything holding text scales with `Look.u`; five sizes.
- Any installed font can replace both fonts of the app.
- Windows and Linux draw in software by default, macOS uses OpenGL: in software it would redraw the whole window for every change. **Settings, Look, Draw with the graphics chip** changes this for the next start. The choice is saved as `look.graphics_chip`. An explicit `SLINT_BACKEND` takes precedence. If the graphics driver fails at startup, the app restarts in software without changing the saved choice.
- Software drawing fits waveform bars to the physical pixels of the window and smooths the edges of the records at the current display scale.
- The main window does not carry the app's name. That, version, source and credits are on the About page.
- Window size, position and maximised state are remembered; a window whose screen is gone comes back on the main screen.
- Meters, fades and playback positions are checked every 40 ms. Deck progress and meter bars move in physical pixels. On Windows a minimised window skips drawing while the show, warnings, timers and saving continue. The current state is ready when the window returns.

## Mic

One large button, hold to talk or click to lock, with a configurable key. Music lowers by a set amount (default -12 dB) with smooth attack and release. Device, gain, level meter, optional high-pass, gate and compressor. The mic is never open at start. The DJ does not hear the mic locally unless switched on.

## Effects

Order can be changed, each can be switched off, presets can be saved: preamp, 10-band EQ, bass and treble, surround (stereo widening), balance, saturation, reverb, compressor. The Funkloch DSP (`engine/src/main/jni/dsp`, AGPL-3.0, credit Hamza Rizwan / Felicity and Funkloch in the source header) may be ported to portable Rust. Parameter changes are smoothed, no clicks.

## Also

- Mute here: silences only the local sound card; the button shows clearly that the stream continues.
- Record the show (as sent), with a tracklist as text and `.cue`.
- Warn after 8 s of low audio on air, even during playback. Also warn about clipping and the encoder or network falling behind.
- On air with both decks stopped or paused, no jingle and the mic closed, end the broadcast after 15 s (count down from 7 s). Before the first playback or open mic, allow 60 s (count down from 15 s). Pre-listening does not count. **Stay on air** suspends the timer until playback or an open mic. Reconnecting restarts the idle period and preserves the first-play status.
- An automatic end stops a linked recording like a manual end, clears either broadcast confirmation, keeps the window open and shows the reason until dismissed.
- Listen to the real station stream for checking.
- Jingle buttons, playing over the music with optional ducking.
- On-air time.
- The window works from 900x620 and at high DPI.

Not in version 1: VST/CLAP plugins, Winamp or foobar plugins, scratching, beat matching, library database.

## Not built yet

Agreed above, but missing in the app so far: a configurable mic key, changing the order of effects, balance and saved effect presets, listening to the real station stream, delaying titles to match the server.

Known limits: files dropped from the file manager work on Windows and X11, not on native Wayland. Listeners who are moved between the automatic DJ and a live one may hear a tiny break, because Icecast 2.4 cuts MP3 frames at that moment.
