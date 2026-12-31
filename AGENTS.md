# Funkturm: working rules

Read `docs/SPEC.md` first. It is the agreed design; propose changes in your report instead of drifting from it.

- Work only inside this folder.
- Never connect to a real station and never use SSH. Test against a local Icecast only.
- No station is mentioned anywhere: what is special about one belongs in its preset file (`docs/PRESETS.md`).
- Never write real passwords, keys or passkeys into files, logs or reports. Test passwords are made up and local.
- Do not commit or push. Leave changes in the working tree.
- Lean code: no speculative abstractions, few dependencies, each one justified. Comments only where the reason is not obvious.
- The audio callback must not allocate, lock, log or do I/O.
- All text is UTF-8 end to end. File paths are `Path`/`OsStr`, never forced through `String`.
- UI text is plain English that explains itself; no jargon without a short hint.
- Fix ordinary command errors yourself. Report only what you ran and saw; say plainly what was not tested.
- WSL: a command must start with `wsl.exe -d Debian --exec` itself (no pipe, chain or here-string in front of it). For longer work put a script in `devtools/` and run `wsl.exe -d Debian --exec bash /mnt/c/skripthost/\!GIT/Funkturm/devtools/<script>.sh`. First check access with a harmless command; if WSL access is refused, report it at once.
- No sudo in WSL. Stop every process you start, by its own PID.
