#!/bin/sh
# The change certificate of a change to the standard packages: for each
# package the change touches, `ayu certificate` (its API, and its functions'
# behavior: proved the same, different, or compared on inputs), written as
# Markdown (for a pull request's job summary). It reports; it fails only if
# a command cannot run.
#
#   tools/certificate/certificate.sh <old-rev> [<new-rev>]
#
# Without <new-rev> the new version is the working tree. `ayu` is the one on
# PATH, or $AYU. `ayu diff` needs `z3` (tools/z3/install.sh).
set -eu

ayu=${AYU:-ayu}
old=${1:?usage: certificate.sh <old-rev> [<new-rev>]}
new=${2:-}

# The standard packages whose sources changed (not only their `ayu.proofs`).
if [ -n "$new" ]; then
  changed=$(git diff --name-only "$old" "$new" -- 'src/std/*.ayu')
else
  changed=$(git diff --name-only "$old" -- 'src/std/*.ayu')
fi
packages=$(printf '%s\n' "$changed" | sed -n 's|^src/std/\([^/]*\)/.*|\1|p' | sort -u)

echo "## Change certificate"
echo
echo "Compared with \`$(git rev-parse --short "$old")\`. It reports and fails nothing."
if [ -z "$packages" ]; then
  echo
  echo "No standard package's sources changed."
  exit 0
fi

# The functions not proved the same are also run on the arguments the tests
# of the repository's programs (as programs.py runs them) call them with.
from=""
for prog in examples/*.ayu examples/*/main.ayu tour/*.ayu x/*/main.ayu selfhost/*/; do
  [ -e "$prog" ] && from="$from --from=$prog"
done

for p in $packages; do
  dir=src/std/$p
  echo
  echo "### std/$p"
  if [ -n "$new" ]; then
    git cat-file -e "$new:$dir/$p.ayu" 2>/dev/null && present=yes || present=no
  else
    [ -f "$dir/$p.ayu" ] && present=yes || present=no
  fi
  if [ "$present" = no ]; then
    echo
    echo "Removed."
    continue
  fi
  if ! git cat-file -e "$old:$dir/$p.ayu" 2>/dev/null; then
    echo
    echo "New: nothing to compare with."
    continue
  fi
  # Its sections one level down, under the package's heading.
  # shellcheck disable=SC2086 # each a path without spaces
  if ! out=$($ayu certificate "$old" ${new:+"$new"} "$dir" $from 2>&1); then
    echo
    echo "Could not run:"
    echo
    echo '```'
    printf '%s\n' "$out" | tail -20
    echo '```'
    continue
  fi
  printf '%s\n' "$out" | sed -e '/^## Change certificate$/d' -e 's/^### /#### /'
done
