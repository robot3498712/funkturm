"""Moves the real window, closes it and checks that it comes back in the same place (Windows, app without test hooks works too).

Usage: python devtools/place.py path/to/funkturm.exe
"""
import ctypes
import json
import os
import shutil
import subprocess
import sys
import time
from ctypes import wintypes
from fixtures import root

user = ctypes.windll.user32
user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
data = root / "place"
shutil.rmtree(data, ignore_errors=True)
data.mkdir(parents=True)
settings = data / "settings.json"
settings.write_text('{"muted":true}')


def run(act):
    app = subprocess.Popen([os.path.abspath(sys.argv[1])], env=os.environ | {"FUNKTURM_DATA": str(data)})
    try:
        found = []

        @ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
        def each(window, _):
            pid = wintypes.DWORD()
            user.GetWindowThreadProcessId(window, ctypes.byref(pid))
            if pid.value == app.pid and user.IsWindowVisible(window) and user.GetWindowTextLengthW(window):
                found.append(window)
            return True

        for _ in range(100):
            user.EnumWindows(each, 0)
            if found:
                break
            time.sleep(.1)
        window = found[0]
        time.sleep(1)
        act(window)
        time.sleep(1)
        rect = wintypes.RECT()
        user.GetWindowRect(window, ctypes.byref(rect))
        state = (rect.left, rect.top, rect.right, rect.bottom), bool(user.IsZoomed(window))
        user.PostMessageW(window, 0x10, 0, 0)  # close
        app.wait(10)
        return state
    finally:
        if app.poll() is None:
            app.kill()


def check(name, a, b):
    print(name, a, b, "ok" if a == b else "DIFFERENT")
    assert a == b


still = lambda w: None
first = run(lambda w: user.MoveWindow(w, 137, 91, 1040, 720, True))
check("moved and resized", first, run(still))
big = run(lambda w: user.ShowWindow(w, 3))
check("maximised", big, run(still))
check("back from maximised", first, run(lambda w: user.ShowWindow(w, 9)))
run(lambda w: user.ShowWindow(w, 6))
check("closed while minimised", first, run(still))
saved = json.loads(settings.read_text(encoding="utf-8"))
saved["window"] |= {"x": -9000, "y": 5000}
settings.write_text(json.dumps(saved), encoding="utf-8")
lost = run(still)
print("screen gone:", lost)
assert 0 <= lost[0][0] < 500 and 0 <= lost[0][1] < 500
