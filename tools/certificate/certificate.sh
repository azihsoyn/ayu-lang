#!/bin/sh
# The change certificate of a change to the standard packages: for each
# package the change touches, what `ayu compat` says of its API and what
# `ayu diff` says of its functions' behavior, written as Markdown (for a pull
# request's job summary). It reports; it fails only if a command cannot run.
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

for p in $packages; do
  dir=src/std/$p
  echo
  echo "### std/$p"
  echo
  if [ -n "$new" ]; then
    git cat-file -e "$new:$dir/$p.ayu" 2>/dev/null && present=yes || present=no
  else
    [ -f "$dir/$p.ayu" ] && present=yes || present=no
  fi
  if [ "$present" = no ]; then
    echo "Removed."
    continue
  fi
  if ! git cat-file -e "$old:$dir/$p.ayu" 2>/dev/null; then
    echo "New: nothing to compare with."
    continue
  fi

  # API: each change to a public item, then the bump it needs.
  compat_out=$($ayu compat "$old" ${new:+"$new"} "$dir" 2>&1) || true
  echo "**API** (\`ayu compat\`)"
  echo
  echo '```'
  printf '%s\n' "$compat_out" | grep -v '^not checked: '
  echo '```'

  # Behavior: each function the same (proved), different (with an input),
  # or not compared (with why). Those not compared are run on generated
  # inputs, and on the arguments the tests of the repository's programs
  # (as programs.py runs them) call them with.
  from=""
  for prog in examples/*.ayu examples/*/main.ayu tour/*.ayu x/*/main.ayu selfhost/*/; do
    [ -e "$prog" ] && from="$from --from=$prog"
  done
  # shellcheck disable=SC2086 # each a path without spaces
  diff_out=$($ayu diff "$old" ${new:+"$new"} "$dir" --all --inputs $from 2>&1) || {
    echo
    echo "**Behavior** (\`ayu diff\`): could not run"
    echo
    echo '```'
    printf '%s\n' "$diff_out" | tail -20
    echo '```'
    continue
  }
  # The functions in the changed lines: those a hunk starts in (git names
  # the line `fn ...` above it) and those whose `fn` line changed.
  touched=$(git diff --no-ext-diff -U0 "$old" ${new:+"$new"} -- "$dir" \
    | sed -nE 's/^(@@.*@@ |[+-])[[:space:]]*(pub )?fn ([A-Za-z_][A-Za-z0-9_]*).*/\3/p' \
    | sort -u | tr '\n' ' ')
  count() { printf '%s\n' "$diff_out" | grep -c "^$1: " || true; }
  same=$(count same)
  different=$(count different)
  unchecked=$(count 'not compared')
  echo
  echo "**Behavior** (\`ayu diff\`): $same the same (proved), $different different, $unchecked not compared"
  if [ -n "$touched" ]; then
    echo
    echo "The functions in the changed lines:"
    echo
    echo '```'
    # An entry names `std/json:number` or `std/json:Value.eq`: the part
    # after the last `.` or `:` is the name the source writes.
    printf '%s\n' "$diff_out" | awk -v names="$touched" -v q="'" '
      BEGIN { n = split(names, a, " "); for (i = 1; i <= n; i++) want[a[i]] = 1 }
      /^inputs: / { next }
      {
        s = index($0, q); if (s == 0) next
        rest = substr($0, s + 1); e = index(rest, q); if (e == 0) next
        k = split(substr(rest, 1, e - 1), parts, /[.:]/)
        if (parts[k] in want) print
      }'
    echo '```'
  fi
  if [ "$different" -gt 0 ]; then
    echo
    echo '```'
    printf '%s\n' "$diff_out" | grep '^different: '
    echo '```'
  fi
  # Those not compared whose text changed, old against new on generated
  # inputs and on recorded ones: evidence, not a proof.
  inputs=$(printf '%s\n' "$diff_out" | grep '^inputs: ' || true)
  if [ -n "$inputs" ]; then
    echo
    echo "**On inputs** (\`ayu diff --inputs\`, the changed functions not compared; generated, and recorded from the tests of the repository's programs):"
    echo
    echo '```'
    printf '%s\n' "$inputs"
    echo '```'
  fi
  other=$(printf '%s\n' "$diff_out" \
    | grep -E '^(contract changed|signature changed|added|removed): ' || true)
  if [ -n "$other" ]; then
    echo
    echo '```'
    printf '%s\n' "$other"
    echo '```'
  fi
  if [ "$unchecked" -gt 0 ]; then
    echo
    echo "<details><summary>Not compared, and why</summary>"
    echo
    echo '```'
    printf '%s\n' "$diff_out" | grep '^not compared: '
    echo '```'
    echo
    echo "</details>"
  fi
done
