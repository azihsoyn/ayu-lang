#!/bin/sh
# Installs the Z3 that Ayu's proofs are made with (tools/z3/VERSION), from
# Z3's own release, its SHA-256 checked. Prints the directory of the `z3`
# command:
#
#   tools/z3/install.sh [directory]     # default: ~/.cache/ayu/z3-<version>
#   export AYU_SMT="$(tools/z3/install.sh)/z3"
set -eu

here=$(cd "$(dirname "$0")" && pwd)
version=$(cat "$here/VERSION")
dir=${1:-"$HOME/.cache/ayu/z3-$version"}

# The release's assets and their SHA-256 (from GitHub's release page).
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)
    asset="z3-$version-arm64-osx-13.3"
    sha=a4a878121e81dfc297d027dd0b51dc4f08feb4296d6ecace42bfbc87a29d6d58 ;;
  Darwin-x86_64)
    asset="z3-$version-x64-osx-13.3"
    sha=79e93b0564b82bf2c1b355df130bab543b1ff88d597c985632770fea05f1b249 ;;
  Linux-x86_64)
    asset="z3-$version-x64-glibc-2.39"
    sha=b548bac48ef2452b4e09ea2945cf4b011d5f43fcf39e4799df268ee7e0769d85 ;;
  *)
    echo "no Z3 $version release for $(uname -s) $(uname -m)" >&2
    exit 1 ;;
esac

if [ -x "$dir/bin/z3" ] && "$dir/bin/z3" --version | grep -q "Z3 version $version "; then
  echo "$dir/bin"
  exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --retry 3 -o "$tmp/z3.zip" \
  "https://github.com/Z3Prover/z3/releases/download/z3-$version/$asset.zip"
if command -v sha256sum >/dev/null; then
  got=$(sha256sum "$tmp/z3.zip" | cut -d' ' -f1)
else
  got=$(shasum -a 256 "$tmp/z3.zip" | cut -d' ' -f1)
fi
if [ "$got" != "$sha" ]; then
  echo "$asset.zip: SHA-256 $got, expected $sha" >&2
  exit 1
fi
unzip -q "$tmp/z3.zip" -d "$tmp"
mkdir -p "$dir"
rm -rf "$dir/bin"
cp -R "$tmp/$asset/bin" "$dir/bin"
"$dir/bin/z3" --version >&2
echo "$dir/bin"
