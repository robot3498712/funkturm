#!/bin/bash
# Starts a packaged Linux program on an invisible screen and waits for its window.
# Usage: smoke.sh PROGRAM PICTURE.png   Needs xvfb, x11-utils and imagemagick.
set -eu
if [[ -z ${SMOKE_SCREEN:-} ]]; then
    SMOKE_SCREEN=1 exec xvfb-run -a -s "-screen 0 1280x800x24" bash "$0" "$@"
fi
data=$(mktemp -d)
FUNKTURM_DATA="$data" "$(realpath "$1")" &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT
for _ in {1..30}; do
    sleep 1
    kill -0 $app 2>/dev/null || { echo "It ended by itself." >&2; exit 1; }
    if xwininfo -name Funkturm >/dev/null 2>&1; then
        # Long enough for the restart without a graphics driver.
        sleep 6
        kill -0 $app
        xwininfo -name Funkturm
        import -window root "$2"
        # One colour only would be an empty window.
        [[ $(identify -format %k "$2") -gt 50 ]]
        exit
    fi
done
echo "No window after 30 seconds." >&2
exit 1
