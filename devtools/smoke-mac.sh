#!/bin/bash
# Starts Funkturm from its disk image and waits for the window: smoke-mac.sh IMAGE.dmg PICTURE.png
set -eu
work=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$work/image" "$1" >/dev/null
cp -R "$work/image/Funkturm.app" "$work/"
hdiutil detach "$work/image" >/dev/null
program="$work/Funkturm.app/Contents/MacOS/funkturm"
lipo -archs "$program"
# Only the system's own libraries.
if otool -L "$program" | grep -E '^\s' | grep -vE '^\s+(/usr/lib/|/System/Library/)'; then
    exit 1
fi
cat >"$work/window.swift" <<'END'
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
for case let w as [String: Any] in CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as! [Any] {
    guard w[kCGWindowOwnerPID as String] as? Int == pid, let b = w[kCGWindowBounds as String] as? [String: Any],
        let width = b["Width"] as? Double, let height = b["Height"] as? Double, width > 400 else { continue }
    print("\(w[kCGWindowNumber as String]!) \(width)x\(height)")
}
END
swiftc -o "$work/window" "$work/window.swift"

FUNKTURM_DATA="$work/data" "$program" &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT
for _ in {1..30}; do
    sleep 1
    kill -0 $app 2>/dev/null || { echo "It ended by itself." >&2; exit 1; }
    found=$("$work/window" $app)
    if [[ -n $found ]]; then
        # Long enough for the restart without a graphics driver.
        sleep 6
        kill -0 $app
        "$work/window" $app
        screencapture -x -o -l "$("$work/window" $app | head -1 | cut -d' ' -f1)" "$2" || screencapture -x "$2"
        exit
    fi
done
echo "No window after 30 seconds." >&2
exit 1
