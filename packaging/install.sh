#!/bin/bash
# For this user only: puts Funkturm into the application menu.
set -eu
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 funkturm "$HOME/.local/bin/funkturm"
install -Dm644 icon.png "$data/icons/hicolor/256x256/apps/funkturm.png"
mkdir -p "$data/applications"
sed "s|^Exec=funkturm|Exec=\"$HOME/.local/bin/funkturm\"|" funkturm.desktop >"$data/applications/funkturm.desktop"
echo "Funkturm is in your application menu now."
