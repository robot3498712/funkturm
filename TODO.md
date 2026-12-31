# To do

## Next release: presets may contain the password

A station can hand each DJ a personal preset, so that one file is all it takes to go live. So far a password in a preset is ignored.

- New optional field `password`. Importing stores it in the system's password store, like one typed in.
- It replaces a password saved for the same station, so that a new preset is enough after the station has issued a new password.
- A changed address still becomes a new station. A password saved earlier is never sent there.
- The message after importing says whether anything is missing or the DJ can go live.
- Update `docs/PRESETS.md`, which says that passwords do not belong in a preset, and the wiki. Such a file is personal: stations should not publish it.

## Later: a mobile app

To settle first: Android only or iPhone too, and what a DJ needs on the go. Two decks may be too much for a phone; one queue, crossfade, microphone and going live may be enough. The core has no user interface of its own and could be reused.
