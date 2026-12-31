"""Runs the real app against the local Icecast if icecast.sh has started it, else against fakecast.py, and listens in.

Checks title, show name and user ID at the server, that the sound arrives although the app is
muted, and leaves devtools/local/live.png and live.mp3 to look at and listen to.
Usage: python devtools/live.py path/to/funkturm[.exe] [opus] (built with --features png)
"""
import array
import base64
import json
import os
import shutil
import socket
import subprocess
import sys
import threading
import time
import urllib.request
import xml.etree.ElementTree as ET
import fakecast
from fixtures import root

url = "http://127.0.0.1:18000"
with socket.socket() as probe:
    if probe.connect_ex(("127.0.0.1", 18000)):
        fakecast.start()
        print("against the stand-in for Icecast")
data = root / "live-data"
shutil.rmtree(data, ignore_errors=True)
data.mkdir(parents=True)
station = dict(id="test", label="Local test", kind="icecast", host="127.0.0.1", port=18000,
               mount="/dj", user="source", show="Nachtflug 🎧 ночь", description="123456", genre="Jazz",
               extras=dict(max_kbps=192, listeners_mount="/radio", titles=dict(drop_brackets=True, ampersand="and")))
opus = sys.argv[2:] == ["opus"]
if opus:
    station |= dict(mount="/opus", opus=True, kbps=96, extras=None)
public = "/opus" if opus else "/radio"
sound = root / ("live.opus" if opus else "live.mp3")
(data / "settings.json").write_text(json.dumps({
    "stations": [station], "muted": True, "record_with_stream": True,
    "record_folder": str(data / "recordings"), "mixing": {"fade_seconds": 2.0}}), encoding="utf-8")

tracks = []
for i, (name, hz) in enumerate([("坂本龍一 - 戦場のメリークリスマス", 440), ("Björk & Friends - Jóga [Live]", 660), ("فيروز - نسم علينا الهوى", 880)]):
    path = data / f"{name}.wav"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"sine={hz}:r=44100:d=8", "-ac", "2", path], check=True)
    tracks.append(path)

env = dict(os.environ, FUNKTURM_DATA=str(data), FUNKTURM_SNAPSHOT=str(root / "live.png"), FUNKTURM_PLAY="1",
           FUNKTURM_PASSWORD="local-test", FUNKTURM_WAIT="20")
app = subprocess.Popen([os.path.abspath(sys.argv[1]), *tracks], env=env)


def stats():
    auth = base64.b64encode(b"admin:local-admin").decode()
    request = urllib.request.Request(url + "/admin/stats", headers={"Authorization": "Basic " + auth})
    with urllib.request.urlopen(request, timeout=3) as response:
        xml = response.read()
        node = ET.fromstring(xml).find("source[@mount='" + station["mount"] + "']")
        if node is not None and node.find("title") is not None:
            # What the station's website gets to see.
            (root / f"stats-{len(seen)}.xml").write_bytes(xml)
        return {} if node is None else {tag.tag: tag.text for tag in node}


def listen():
    with urllib.request.urlopen(url + public, timeout=5) as response, sound.open("wb") as out:
        try:
            while chunk := response.read(2048):
                out.write(chunk)
        except OSError:
            pass


seen, listener = [], None
while app.poll() is None:
    now = stats()
    if now and not listener:
        listener = threading.Thread(target=listen)
        listener.start()
    if now.get("title") and now["title"] not in seen:
        seen.append(now["title"])
        print(now["title"], "|", now["server_name"], "|", now["server_description"], flush=True)
        assert (now["server_name"], now["server_description"]) == (station["show"], "123456"), now
    time.sleep(.2)
assert app.returncode == 0, app.returncode
listener.join()
assert opus or seen == [t.stem for t in tracks][:len(seen)] or sorted(seen) == sorted(t.stem for t in tracks), seen
if opus:
    comments = sound.read_bytes().decode("utf-8", "ignore")
    for name in ("TITLE=Jóga [Live]", "ARTIST=فيروز"):
        assert name in comments, name
audio = array.array("f", subprocess.check_output(["ffmpeg", "-v", "error", "-i", sound, "-ac", "1", "-ar", "44100", "-f", "f32le", "-"]))
peak = max(map(abs, audio))
heard = []
for i in range(0, len(audio) - 22050, 22050):
    block = audio[i:i + 22050]
    hz = 2 * sum(a < 0 <= b for a, b in zip(block, block[1:]))
    level = (sum(s * s for s in block) / len(block)) ** .5
    for tone in (440, 660, 880):
        if abs(hz - tone) < 12 and level > .05 and heard[-1:] != [tone]:
            heard.append(tone)
print("tones heard by the listener:", heard, "peak", round(peak, 3), "seconds", len(audio) / 44100)
assert len(heard) >= 2, heard
for path in sorted((data / "recordings").iterdir()):
    print(path.name, path.stat().st_size)
    if path.suffix == ".txt":
        print(path.read_text(encoding="utf-8"))
