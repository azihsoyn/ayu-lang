#!/bin/sh
# Fetches the programs of The Computer Language Benchmarks Game, at the
# commit below, into bench/game/target/src, and checks the archive's SHA-256.
# They are BSD 3-clause (bench/game/target/src/LICENSE once fetched); none of
# them is kept in this repository.
set -eu
COMMIT=40296663ed350d5fe4a6ab5e367bab61cb77c219
SHA256=aabcf6726cdc14f0f45b99e5daba48584f94bbb48883fd3711a1d040474d1cb4
URL="https://salsa.debian.org/benchmarksgame-team/benchmarksgame/-/raw/$COMMIT/public/download/benchmarksgame-sourcecode.zip"

here=$(cd "$(dirname "$0")" && pwd)
target="$here/target"
mkdir -p "$target"
zip="$target/benchmarksgame-sourcecode.zip"
if [ ! -f "$zip" ]; then
  curl -sfL -o "$zip.part" "$URL"
  mv "$zip.part" "$zip"
fi
got=$(shasum -a 256 "$zip" | cut -d' ' -f1)
if [ "$got" != "$SHA256" ]; then
  echo "fetch.sh: $zip has SHA-256 $got, not $SHA256" >&2
  rm -f "$zip"
  exit 1
fi
rm -rf "$target/src"
mkdir -p "$target/src"
(cd "$target/src" && unzip -q "$zip")
echo "$target/src"
