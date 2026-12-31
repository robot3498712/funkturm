"""Pictures of the window in several states: python devtools/shots.py path/to/funkturm.exe name=json ... (needs --features png)

The JSON holds settings, and under "env" further test variables without FUNKTURM_, for example
main='{"look":{"mode":2,"scheme":1},"env":{"PLAY":"1"}}'. Saves devtools/local/shot-NAME.png.
"""
import json
import os
import shutil
import subprocess
import sys
from fixtures import root

files = [root / f"{i}.flac" for i in range(7)]
running = []
for arg in sys.argv[2:]:
    name, _, text = arg.partition("=")
    settings = json.loads(text or "{}")
    data = root / f"shot-{name}"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    env = {f"FUNKTURM_{k}": v for k, v in settings.pop("env", {}).items()}
    extra = settings.pop("files", [])
    (data / "settings.json").write_text(json.dumps({"muted": True} | settings), encoding="utf-8")
    picture = root / f"shot-{name}.png"
    picture.unlink(missing_ok=True)
    running.append((name, picture, subprocess.Popen([os.path.abspath(sys.argv[1]), *files, *extra], env=os.environ | {
        "FUNKTURM_DATA": str(data), "FUNKTURM_SNAPSHOT": str(picture), "FUNKTURM_WAIT": "4"} | env)))
for name, picture, app in running:
    print(name, app.wait(40), picture.exists())
