#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
bash devtools/linux.sh build -p funkturm-core --example stream
bash devtools/icecast.sh start
trap 'bash devtools/icecast.sh stop' EXIT
python3 -B devtools/radio.py
