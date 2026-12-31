# Station presets

A preset is a small file that a station offers to its DJs. It fills in the server settings, so that only the personal things are left: show name and password. The DJ drops it on the window or picks it under **Settings, Station, From a preset file**.

It is JSON in UTF-8, named `something.funkturm` (`.json` works too). Only `funkturm_station`, `name` and `host` are required:

```json
{
  "funkturm_station": 1,
  "name": "Radio Example",
  "host": "radio.example.org",
  "port": 8000,
  "mount": "/live",
  "kbps": 192
}
```

| Field | Meaning | If left out |
|---|---|---|
| `funkturm_station` | Version of this format, always 1 | |
| `name` | Name of the station in the app | |
| `protocol` | `icecast` or `shoutcast` | `icecast` |
| `host`, `port` | Address of the server, without `http://` | port 8000 |
| `mount`, `user` | Icecast only | `/live`, `source` |
| `tls` | Encrypted connection | `false` |
| `kbps` | 64, 96, 128, 160, 192, 256 or 320 | 192 |
| `opus` | Ogg Opus instead of MP3, Icecast only | `false` |
| `max_kbps` | The station takes MP3 up to this quality; hides the choice of format | no limit |
| `show`, `description`, `genre`, `website` | Suggestions the DJ can change | empty |
| `public` | List the stream in public directories | `false` |
| `needs_show` | Going live needs a show name | `false` |
| `description_label`, `description_hint` | What the station uses the stream description for, for example a member number | "Description" |
| `description_digits` | That text is required and must be a number | `false` |
| `listeners_mount` | Mount point the listeners are counted at, if it is not the DJ's own | `mount` |
| `titles` | How the station's site shows titles, so that the app can point out differences: `drop_brackets` (leaves out `[text]`), `ampersand` (what `&` becomes), `without_artist` (a note for titles without an artist) | nothing |

Passwords do not belong in a preset and are ignored. Unknown fields are ignored too.

Adding a preset again renews the station for the same server and keeps what the DJ has filled in. If the address, port, mount point or encryption differs, it becomes a new station without a password, so a changed file cannot send a saved password somewhere else.
