"""CPU time and memory while playing and idle: python devtools/load.py path/to/funkturm.exe (--features png, after live.py)"""
import ctypes
import json
import os
import shutil
import subprocess
import sys
import time
from ctypes import wintypes
from fixtures import root

kernel = ctypes.windll.kernel32
tracks = sorted((root / "live-data").glob("*.wav"))


class Memory(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [(n, ctypes.c_size_t) for n in ("peak", "now", "a", "b", "c", "d", "e", "f")]


def cpu(app):
    times = [ctypes.c_ulonglong() for _ in range(4)]
    kernel.GetProcessTimes(int(app._handle), *map(ctypes.byref, times))
    return (times[2].value + times[3].value) / 1e7


for name, extra in {"idle": {}, "playing": {"PLAY": "1"}, "playing, software drawing": {"PLAY": "1", "SLINT": "1"}}.items():
    data = root / "load"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir()
    (data / "settings.json").write_text(json.dumps({"muted": True}))
    env = os.environ | {"FUNKTURM_DATA": str(data), "FUNKTURM_SNAPSHOT": str(root / "load.png"), "FUNKTURM_WAIT": "14"}
    if "PLAY" in extra:
        env["FUNKTURM_PLAY"] = "1"
    if "SLINT" in extra:
        env["SLINT_BACKEND"] = "winit-software"
    app = subprocess.Popen([os.path.abspath(sys.argv[1]), *(tracks if "PLAY" in extra else [])], env=env)
    time.sleep(3)
    start, used = time.perf_counter(), cpu(app)
    time.sleep(8)
    share = (cpu(app) - used) / (time.perf_counter() - start)
    memory = Memory(cb=ctypes.sizeof(Memory))
    ctypes.windll.psapi.GetProcessMemoryInfo(int(app._handle), ctypes.byref(memory), memory.cb)
    print(f"{name}: {share:.1%} of one core, {memory.now / 2**20:.0f} MB", flush=True)
    app.wait(20)
