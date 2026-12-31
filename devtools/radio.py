"""Run in Debian against the loopback-only Icecast fixture."""
import base64
import os
import subprocess
import threading
import time
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path
from fixtures import root, titles

exe = Path.home() / ".cache/funkturm/target/debug/examples/stream"
url = "http://127.0.0.1:18000"
children = []


def source(mount, *files, password="local-test"):
    child = subprocess.Popen([exe, "127.0.0.1", "18000", mount, "Night show", "123456", "Jazz", *files],
                             env=dict(os.environ, FUNKTURM_PASSWORD=password), stderr=subprocess.PIPE)
    children.append(child)
    return child


def stats(mount):
    auth = base64.b64encode(b"admin:local-admin").decode()
    request = urllib.request.Request(url + "/admin/stats", headers={"Authorization": "Basic " + auth})
    with urllib.request.urlopen(request, timeout=3) as response:
        node = ET.parse(response).find(f"source[@mount='{mount}']")
        return {} if node is None else {tag.tag: tag.text for tag in node}


def wait_for(mount, condition, timeout=6):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        data = stats(mount)
        if condition(data):
            return data
        time.sleep(.1)
    raise AssertionError((mount, data))


def check_titles(child, mount):
    for title in titles:
        data = wait_for(mount, lambda d: d.get("title") == title)
        assert data["server_name"] == "Night show", data
        assert data["server_description"] == "123456", data
        assert data["genre"] == "Jazz", data
        if mount == "/dj" and title == titles[0]:
            full = source("/overflow", tracks[0])
            assert full.wait(6) != 0 and b"ServerFull" in full.stderr.read()
        print(mount, title, flush=True)
    assert child.wait(6) == 0, child.stderr.read()


def listen(response):
    with response, (root / "listener.mp3").open("wb") as out:
        while not done.is_set():
            chunk = response.read(4096)
            if not chunk:
                break
            out.write(chunk)
        if done.is_set():
            complete.set()


done = threading.Event()
complete = threading.Event()
listener = None
tracks = [root / f"{i}.flac" for i in range(len(titles))]
try:
    invalid = source("missing-slash", tracks[0])
    assert invalid.wait(6) != 0 and b"WrongMount" in invalid.stderr.read()
    for mount in ["/dj", "shoutcast"]:
        bad = source(mount, tracks[0], password="local-wrong")
        assert bad.wait(6) != 0 and b"WrongPassword" in bad.stderr.read()
    auto = source("/auto", root / "auto.mp3")
    wait_for("/auto", lambda d: d.get("title") == "auto")
    busy = source("/auto", tracks[0])
    assert busy.wait(6) != 0 and b"MountInUse" in busy.stderr.read()
    print("Wrong password and occupied mount passed", flush=True)
    time.sleep(2)
    response = urllib.request.urlopen(url + "/radio", timeout=5)
    listener = threading.Thread(target=listen, args=(response,))
    listener.start()
    time.sleep(3)
    check_titles(source("/dj", *tracks), "/dj")
    time.sleep(4)
    done.set()
    listener.join(6)
    assert complete.is_set(), "listener lost its connection"
    check_titles(source("shoutcast", *tracks), "/stream")
finally:
    done.set()
    if listener:
        listener.join(6)
    for child in children:
        if child.poll() is None:
            child.terminate()
        try:
            _, err = child.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            child.kill()
            _, err = child.communicate()
        if err:
            print(err.decode())
