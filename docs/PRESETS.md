# Station presets

A preset is a small file that sets up a station. Drop it on the window, open it with Funkturm or choose **Settings, Station, From a preset file**. Funkturm tells you whether you can go live or what you still need to fill in.

**Leave `password` out of public presets.** A file with a password is personal. Anyone who can read the file can see the password. Give it privately to the DJ it belongs to and never publish it.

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
| `password` | DJ password in double quotes, up to 300 characters on one line, without control characters | keep the existing password |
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

Funkturm saves a supplied password in your computer's password store. You can use it right away, including for **Test connection**. If your computer cannot save it, it works until you close Funkturm. Unknown fields are ignored.

Adding a preset again keeps the DJ's show details. A new password replaces the previous one. Leaving it out or using `""` keeps the previous password.

Changing the protocol, address, port, mount point or encryption creates a separate station. It gets only the password in the new file.
