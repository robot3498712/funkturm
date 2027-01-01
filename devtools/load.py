"""CPU, GPU, memory and startup: python devtools/load.py one.exe [other.exe ...] (built with --features png, after live.py)

Versions take turns within each scenario, so that whatever else the computer does hits all of them alike.
Options: --only=playing,startup  --seconds=8  --starts=8  --size=1100x720  --scale=1.5"""
import ctypes
import json
import os
import shutil
import statistics
import subprocess
import sys
import time
from ctypes import wintypes
import fakecast
from fixtures import root

kernel, user, psapi, pdh = (getattr(ctypes.windll, n) for n in ("kernel32", "user32", "psapi", "pdh"))
user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
tracks = sorted((root / "live-data").glob("*.wav"))
options = dict(a[2:].split("=") for a in sys.argv[1:] if a.startswith("--"))
apps = [os.path.abspath(a) for a in sys.argv[1:] if not a.startswith("--")]
seconds, starts = float(options.get("seconds", 8)), int(options.get("starts", 8))


class Memory(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("faults", wintypes.DWORD)] + [(n, ctypes.c_size_t) for n in ("peak", "now", "a", "b", "c", "d", "e", "f", "private")]


class Value(ctypes.Structure):
    _fields_ = [("status", wintypes.DWORD), ("value", ctypes.c_double)]


class Item(ctypes.Structure):
    _fields_ = [("name", wintypes.LPWSTR), ("value", Value)]


def cpu(app):
    times = [ctypes.c_ulonglong() for _ in range(4)]
    kernel.GetProcessTimes(int(app._handle), *map(ctypes.byref, times))
    return (times[2].value + times[3].value) / 1e7


def cycles(app):
    n = ctypes.c_ulonglong()
    kernel.QueryProcessCycleTime(int(app._handle), ctypes.byref(n))
    return n.value


def memory(app):
    m = Memory(cb=ctypes.sizeof(Memory))
    psapi.GetProcessMemoryInfo(int(app._handle), ctypes.byref(m), m.cb)
    return m.now / 2**20, m.private / 2**20


def gpu_time(app):
    """Sum per-process node running times in 100 ns units if PDH names are unavailable."""
    if ctypes.sizeof(ctypes.c_void_p) != 8:
        return None
    # x64 D3DKMT_ENUMADAPTERS and D3DKMT_QUERYSTATISTICS (Windows SDK d3dkmthk.h).
    gdi = ctypes.windll.gdi32
    adapters = (wintypes.DWORD * (1 + 16 * 5))()
    if gdi.D3DKMTEnumAdapters(ctypes.byref(adapters)):
        return None
    total = None
    for i in range(adapters[0]):
        at = 1 + 5 * i
        try:
            query = (wintypes.DWORD * (0x328 // 4))()
            query[1:3] = adapters[at + 1:at + 3]  # adapter LUID
            if gdi.D3DKMTQueryStatistics(ctypes.byref(query)):
                continue
            nodes = query[7]
            query[0] = 6  # D3DKMT_QUERYSTATISTICS_PROCESS_NODE
            ctypes.c_void_p.from_buffer(query, 16).value = int(app._handle)
            for node in range(nodes):
                query[0x320 // 4] = node
                if not gdi.D3DKMTQueryStatistics(ctypes.byref(query)):
                    total = (total or 0) + ctypes.c_longlong.from_buffer(query, 24).value
        finally:
            gdi.D3DKMTCloseAdapter(ctypes.byref(adapters, at * 4))
    return total


class Gpu:
    """Busy time of all GPU engines, in percent of one engine, for one process."""

    def __init__(self, app):
        pid = app.pid
        self.query, self.counter = ctypes.c_void_p(), ctypes.c_void_p()
        self.valid = not (
            pdh.PdhOpenQueryW(None, 0, ctypes.byref(self.query))
            or pdh.PdhAddEnglishCounterW(self.query, rf"\GPU Engine(pid_{pid}_*)\Utilization Percentage", 0, ctypes.byref(self.counter))
            or pdh.PdhCollectQueryData(self.query)
        )

        if not self.valid:
            self.app = app
            self.first = gpu_time(app)
            self.start = time.perf_counter()

    def read(self):
        try:
            if not self.valid:
                last = gpu_time(self.app)
                if self.first is not None and last is not None:
                    return (last - self.first) / (time.perf_counter() - self.start) / 1e5
                return None
            if pdh.PdhCollectQueryData(self.query):
                return None
            size, count = wintypes.DWORD(), wintypes.DWORD()
            read = lambda b: pdh.PdhGetFormattedCounterArrayW(self.counter, 0x8200, ctypes.byref(size), ctypes.byref(count), b)
            read(None)
            if not size.value:
                return None
            buffer = ctypes.create_string_buffer(size.value)
            if read(buffer):
                return None
            items = ctypes.cast(buffer, ctypes.POINTER(Item))
            values = [items[i].value for i in range(count.value)]
            if values and all(v.status in (0, 1) for v in values):
                return sum(v.value for v in values)
        finally:
            if self.query:
                pdh.PdhCloseQuery(self.query)


def window(pid):
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)
    def each(h, _):
        p = wintypes.DWORD()
        user.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value == pid and user.IsWindowVisible(h) and user.GetWindowTextLengthW(h):
            found.append(h)
        return True

    user.EnumWindows(each, 0)
    return found[0] if found else None


def wait_window(app):
    deadline = time.perf_counter() + 15
    while not (h := window(app.pid)):
        if app.poll() is not None or time.perf_counter() >= deadline:
            raise RuntimeError(f"No window for process {app.pid}, exit code {app.returncode}")
        time.sleep(0.002)
    return h


def launch(exe, name, live=False, play=False, soft=False, wait=40):
    data = root / f"load-{name}"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir()
    width, height = map(int, options.get("size", "1100x720").split("x"))
    settings = {"muted": True, "window": {"x": 200, "y": 30, "width": width, "height": height}}
    if live:
        settings["stations"] = [dict(id="t", label="Test", kind="icecast", host="127.0.0.1", port=18000, mount="/dj", user="source", show="x", kbps=192)]
    (data / "settings.json").write_text(json.dumps(settings))
    env = {k: v for k, v in os.environ.items() if not k.startswith("FUNKTURM_")}
    env["FUNKTURM_DATA"] = str(data)
    if "scale" in options:
        env["SLINT_SCALE_FACTOR"] = options["scale"]
    if wait:
        env |= {"FUNKTURM_SNAPSHOT": str(data / "end.png"), "FUNKTURM_WAIT": str(wait)}
    if play:
        if not tracks:
            raise RuntimeError("Run live.py first to make the test tracks")
        env["FUNKTURM_PLAY"] = "1"
    if live:
        env["FUNKTURM_PASSWORD"] = "local-test"
    if soft:
        env["SLINT_BACKEND"] = "winit-software"
    start = time.perf_counter()
    return subprocess.Popen([exe, *(tracks if play else [])], env=env), start


def run(exe, minimised=False, **how):
    app, _ = launch(exe, "run", wait=max(40, int(seconds) + 20), **how)
    try:
        h = wait_window(app)
        time.sleep(4.5)
        if how.get("live"):
            assert "/dj" in fakecast.sources, "not on air"
        if minimised:
            user.ShowWindow(h, 6)
            time.sleep(1.5)
            assert user.IsIconic(h), "window did not minimise"
        gpu, start, used, work = Gpu(app), time.perf_counter(), cpu(app), cycles(app)
        time.sleep(seconds)
        took = time.perf_counter() - start
        if app.poll() is not None:
            raise RuntimeError("App exited during measurement")
        if how.get("live") and "/dj" not in fakecast.sources:
            raise RuntimeError("Broadcast ended during measurement")
        now, private = memory(app)
        return (cpu(app) - used) / took * 100, (cycles(app) - work) / took / 1e6, gpu.read(), now, private
    finally:
        app.kill()
        app.wait()
        time.sleep(0.5)


def startup(exe):
    """Milliseconds until the window shows, and CPU time spent until the app has settled."""
    app, start = launch(exe, "start", wait=0)
    try:
        wait_window(app)
        shown = (time.perf_counter() - start) * 1000
        user.WaitForInputIdle(int(app._handle), 5000)
        time.sleep(max(0.5, 1.5 - (time.perf_counter() - start)))
        return shown, cpu(app) * 1000
    finally:
        app.kill()
        app.wait()


scenarios = {
    "idle": {},
    "playing": dict(play=True),
    "on air": dict(play=True, live=True),
    "on air, minimised": dict(play=True, live=True, minimised=True),
    "playing, software drawing": dict(play=True, soft=True),
}
only = [*scenarios, "startup"]
if "only" in options:
    names = {name.replace(", ", "-").replace(" ", "-"): name for name in only}
    only = [names[key.strip().replace(" ", "-")] for key in options["only"].split(",")]
if any("on air" in o for o in only):
    fakecast.start()
for name in only:
    if name == "startup":
        times = {exe: [] for exe in apps}
        for i in range(starts + 1):
            for exe in apps:
                times[exe].append(startup(exe))
        for exe in apps:
            shown, used = zip(*times[exe][1:])  # the first start only fills the disk cache
            print(f"startup, {os.path.basename(exe)}: window after {statistics.median(shown):.0f} ms ({min(shown):.0f} to {max(shown):.0f}), {statistics.median(used):.0f} ms CPU", flush=True)
        continue
    for exe in apps:
        c, m, g, now, private = run(exe, **scenarios[name])
        gpu = "unavailable" if g is None else f"{g:.1f}%"
        print(f"{name}, {os.path.basename(exe)}: CPU {c:.1f}% of one core ({m:.0f} Mcycles/s), GPU {gpu}, memory {private:.0f} MiB private, {now:.0f} MiB in use", flush=True)
