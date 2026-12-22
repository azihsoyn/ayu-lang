#!/bin/sh
# Each run recorded in recordings/ replayed on its program as it is now
# (`ayu replay --against`, SPEC §12.8), written as Markdown for the change
# certificate: the same outcome as recorded, or where it differs. It
# reports; it fails only if `ayu` cannot run.
#
#   tools/recordings/replay.sh
#
# `ayu` is the one on PATH, or $AYU. A recording is replayed only if
# tools/recordings/check.py finds that every recording holds test data
# only, as a report shows what the run printed.
set -eu

ayu=${AYU:-ayu}
echo "### Recorded runs (\`ayu replay --against\`)"
echo
if ! check=$(python3 tools/recordings/check.py 2>&1); then
  echo "Not replayed: a recording holds more than test data."
  echo
  echo '```'
  printf '%s\n' "$check"
  echo '```'
  exit 0
fi
echo "Each run recorded in \`recordings/\` (made-up data), replayed on its program after the change, with the recorded answers only."
echo
echo '```'
for rec in recordings/*/run.ayurec; do
  [ -e "$rec" ] || continue
  dir=$(dirname "$rec")
  if out=$("$ayu" replay "$rec" --against "$dir/main.ayu" 2>&1); then
    printf '%s: %s\n' "$rec" "$(printf '%s\n' "$out" | tail -1)"
  else
    printf '%s\n\n' "$out"
  fi
done
echo '```'
