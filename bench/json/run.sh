#!/bin/sh
# Measures the JSON benchmarks in every language that is installed, checks that
# they give the same results, and prints the table. README.md says more.
#
#   bench/json/run.sh [--quick] [--rounds N] [--runs N] [--save FILE] [--keep] [name...]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
command -v python3 >/dev/null || { echo "run.sh needs python3" >&2; exit 1; }
command -v cargo >/dev/null || { echo "run.sh needs cargo: https://rustup.rs" >&2; exit 1; }
"$here/data/fetch.sh"
exec python3 "$here/run.py" "$@"
