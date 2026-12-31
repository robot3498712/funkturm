#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
bash devtools/linux.sh test -p funkturm-core -- --include-ignored --nocapture
