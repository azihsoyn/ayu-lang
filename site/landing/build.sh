#!/bin/sh
# Writes the landing page to site/landing/out (or to the folder given): the page
# that main.ayu draws, its stylesheet and the logos it shows.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=${1:-$here/out}
mkdir -p "$out"
(cd "$root" && cargo run --quiet -- run site/landing/main.ayu) > "$out/index.html"
cp "$here/style.css" "$root/assets/logo/ayu-mark-dark.svg" "$root/assets/logo/ayu-dark.svg" "$out/"
