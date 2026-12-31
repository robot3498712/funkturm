"""Streams the same noise from the real app with different effects and compares what listeners receive.

Usage: python devtools/effects.py path/to/funkturm.exe [settings.json] (--features png; the file adds its effects as a run)
"""
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
import numpy as np
import fakecast
from fixtures import root

fakecast.start()
noise = root / "noise.wav"
subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "lavfi", "-i", "anoisesrc=c=pink:a=0.3:d=40:s=1", "-f", "lavfi", "-i", "anoisesrc=c=pink:a=0.3:d=40:s=2",
                "-filter_complex", "[0][1]amerge,volume='0.15+0.85*gt(mod(t,1),0.5)':eval=frame", "-ar", "44100", noise], check=True)
runs = {
    "plain": {},
    "equaliser": dict(on=["equaliser"], bands=[0, 0, 0, 0, 0, -12, 0, 0, 0, 0]),
    "bass": dict(on=["tone"], bass=12),
    "mono": dict(on=["surround"], width=0),
    "reverb": dict(on=["reverb"], reverb=0.8),
    "compressor": dict(on=["compressor"], squeeze=1),
    "switched on air": dict(on=[], bands=[0, 0, 0, 0, 0, -12, 0, 0, 0, 0]),
}
if len(sys.argv) > 2:
    runs["from file"] = json.loads(open(sys.argv[2], encoding="utf-8").read())["effects"]
apps, threads = [], []


def listen(mount, sound):
    for _ in range(60):
        try:
            with urllib.request.urlopen("http://127.0.0.1:18000" + mount, timeout=5) as r, sound.open("wb") as out:
                while chunk := r.read(2048):
                    out.write(chunk)
            return
        except OSError:
            time.sleep(.2)


for i, (name, effects) in enumerate(runs.items()):
    data = root / f"effects-{i}"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir()
    station = dict(id="t", label="t", kind="icecast", host="127.0.0.1", port=18000, mount=f"/e{i}", user="source", show="x", kbps=192)
    (data / "settings.json").write_text(json.dumps(dict(stations=[station], muted=True, effects=effects, window=dict(x=0, y=0, width=900, height=620))))
    env = dict(os.environ, FUNKTURM_DATA=str(data), FUNKTURM_SNAPSHOT=str(data / "s.png"), FUNKTURM_PLAY="1", FUNKTURM_PASSWORD="local-test", FUNKTURM_WAIT="14")
    if name == "switched on air":
        env |= dict(FUNKTURM_PAGE="2", FUNKTURM_MOUSE="261,97 261,97")
    apps.append(subprocess.Popen([os.path.abspath(sys.argv[1]), noise], env=env))
    threads.append(threading.Thread(target=listen, args=(f"/e{i}", data / "s.mp3")))
    threads[-1].start()
for app in apps:
    assert app.wait(40) == 0
for thread in threads:
    thread.join()


def measure(i):
    raw = subprocess.check_output(["ffmpeg", "-v", "quiet", "-i", root / f"effects-{i}/s.mp3", "-ac", "2", "-ar", "44100", "-f", "f32le", "-"])
    x = np.frombuffer(raw, np.float32).reshape(-1, 2)[-6 * 44100:]
    power = (np.abs(np.fft.rfft(x[:, 0])) ** 2)
    hz = np.fft.rfftfreq(len(x), 1 / 44100)
    level = lambda a, b: 10 * np.log10(power[(hz >= a) & (hz < b)].sum())
    side, mid = x[:, 0] - x[:, 1], x.sum(1)
    short = np.sqrt((x[:len(x) // 2205 * 2205, 0].reshape(-1, 2205) ** 2).mean(1))
    return dict(bass=level(40, 120) - level(2000, 4000), at_1k=level(900, 1100) - level(2000, 4000),
                width=10 * np.log10((side ** 2).mean() / (mid ** 2).mean() + 1e-9),
                loud_quiet=20 * np.log10(np.percentile(short, 85) / np.percentile(short, 15)), level=10 * np.log10((x ** 2).mean()))


print(f"{'':17}" + "".join(f"{k:>12}" for k in measure(0)) + "   (dB)")
for i, name in enumerate(runs):
    print(f"{name:17}" + "".join(f"{v:12.1f}" for v in measure(i).values()))
