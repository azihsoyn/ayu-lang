#!/bin/sh
# Builds the Ayu pages into out/, with the official benchmark's stylesheet.
set -e
cd "$(dirname "$0")"
AYU=${AYU:-ayu}
# rows/ is drawn by a virtual DOM (--vdom), derived/ with its compiled updates.
for d in rows derived; do
  flags=""
  [ $d = rows ] && flags="--vdom"
  (cd $d && $AYU build rows.ayu --target web $flags -o ../out/$d 2>/dev/null)
  sed -i '' 's#</head>#<link href="/css/currentStyle.css" rel="stylesheet"/></head>#' out/$d/index.html
done
