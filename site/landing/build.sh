#!/bin/sh
# Writes the landing page to site/landing/out, or to the folder given (relative
# to site/: site/build.sh gives it `book`, so the page is the site's index.html):
# the page that main.ayu draws, its stylesheet and the logos it shows.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
case ${1:-} in
  "") out=$here/out ;;
  /*) out=$1 ;;
  *) out=$here/../$1 ;;
esac
mkdir -p "$out"
(cd "$root" && cargo run --quiet -- run site/landing/main.ayu) > "$out/index.html"
mkdir -p "$out/landing"
cp "$here/style.css" "$here/card.png" "$root/assets/logo/ayu-mark.svg" "$root/assets/logo/ayu-mark-dark.svg" "$root/assets/logo/ayu-dark.svg" "$out/landing/"
