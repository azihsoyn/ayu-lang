#!/bin/sh
# Records again each program in recordings/, in its own directory, from the
# made-up data beside it (`ayu run main.ayu --record=run.ayurec`), then
# checks that the recordings hold test data only (check.py). Run it when a
# program or its data changes, or when a change of behavior is meant.
#
#   tools/recordings/record.sh
#
# `ayu` is the one on PATH, or $AYU (an absolute path: each program runs in
# its own directory).
set -eu

ayu=${AYU:-ayu}
for main in recordings/*/main.ayu; do
  dir=$(dirname "$main")
  (cd "$dir" && "$ayu" run main.ayu --record=run.ayurec >/dev/null)
done
python3 tools/recordings/check.py
