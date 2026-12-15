#!/bin/sh
# Fetches the JSON files the json_* benchmarks read (bench/README.md, "JSON
# files"), each from a pinned commit and its SHA-256 checked, into this
# directory. They are not in the repository: their text is other people's
# (tweets, a ticket catalogue, a map, GitHub's events).
#
#   bench/data/fetch.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
# miloyip/nativejson-benchmark (MIT), and simdjson/simdjson-data.
native=https://raw.githubusercontent.com/miloyip/nativejson-benchmark/478d5727c2a4048e835a29c65adecc7d795360d5/data
simd=https://raw.githubusercontent.com/simdjson/simdjson-data/4197c425e857f0ec38e89822fdd0bd9ea21f4daf/jsonexamples

sha256() {
  if command -v sha256sum >/dev/null; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

fetch() {
  name=$1 url=$2 want=$3
  if [ -f "$here/$name" ] && [ "$(sha256 "$here/$name")" = "$want" ]; then
    return
  fi
  curl -fsSL --retry 3 -o "$here/$name.part" "$url"
  got=$(sha256 "$here/$name.part")
  if [ "$got" != "$want" ]; then
    rm -f "$here/$name.part"
    echo "$name: SHA-256 $got, expected $want" >&2
    exit 1
  fi
  mv "$here/$name.part" "$here/$name"
  echo "$here/$name"
}

fetch twitter.json "$native/twitter.json" a08b769f32b95f426cbc3abafcec65c1a19d3eb544d4ddf320eae142c99efc5d
fetch citm_catalog.json "$native/citm_catalog.json" a73e7a883f6ea8de113dff59702975e60119b4b58d451d518a929f31c92e2059
fetch canada.json "$native/canada.json" f83b3b354030d5dd58740c68ac4fecef64cb730a0d12a90362a7f23077f50d78
fetch github_events.json "$simd/github_events.json" c9eebb2cf2d46649059e9d48700919bacb3e8e0fb58452065a1a9de7778fd22e
