#!/bin/sh
# Builds ayu-bench-simdjson-cpp into target/: fetches simdjson's single-header
# release (pinned, its SHA-256 checked) and compiles it with -O3, as
# simdjson's own benchmarks build it.
#
#   bench/json/langs/cpp-simdjson/build.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
version=v5.5.0
url=https://raw.githubusercontent.com/simdjson/simdjson/$version/singleheader
mkdir -p "$here/target"
sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
fetch() {
  name=$1 want=$2
  if [ -f "$here/target/$name" ] && [ "$(sha256 "$here/target/$name")" = "$want" ]; then
    return
  fi
  curl -fsSL --retry 3 -o "$here/target/$name.part" "$url/$name"
  got=$(sha256 "$here/target/$name.part")
  if [ "$got" != "$want" ]; then
    rm -f "$here/target/$name.part"
    echo "$name: SHA-256 $got, expected $want" >&2
    exit 1
  fi
  mv "$here/target/$name.part" "$here/target/$name"
}
fetch simdjson.h 32ace8e818e47a9202539fbd7768c93ca9228f84c64ce0e6e7983f831181de4a
fetch simdjson.cpp cbc8e29213bcc634a137667cdb1b50cf51ce4708334a6db9aec5e69f92f007fe
"${CXX:-c++}" -O3 -std=c++17 -DNDEBUG -I "$here/target" -o "$here/target/ayu-bench-simdjson-cpp" \
  "$here/main.cpp" "$here/target/simdjson.cpp"
echo "simdjson $version"
