#!/usr/bin/env python3
"""The repository's Ayu programs run by two compilers, compared.

    python3 tools/certificate/programs.py <old-ayu> <new-ayu>

Each example and lesson of the tour is run (`ayu run`), and the tests of the
examples, the tour, `x/` and `selfhost/` (`ayu test --json`), once by each
compiler: a change to a standard package or to the compiler that changes what
one of them prints, or a test's result, shows here. A program whose output
differs is not compared if it spawns tasks (their order is the system's), or
if it differs from itself in up to three runs more by the old compiler (the
time, random numbers). Each test's `work`, the instructions
it ran, is counted too: unlike a time, it is the same at each run.

Writes Markdown (for a job summary) to stdout; exits with 0 unless a
compiler cannot be run.
"""

import json
import subprocess
import sys
from pathlib import Path

# A run or a test longer than this is cut off, and says so.
TIMEOUT = 120


def run(cmd):
    try:
        p = subprocess.run(
            cmd, stdin=subprocess.DEVNULL, capture_output=True, text=True,
            timeout=TIMEOUT, errors="replace",
        )
        return p.returncode, p.stdout + p.stderr
    except subprocess.TimeoutExpired:
        return None, f"cut off after {TIMEOUT} s"


def programs():
    """The programs CI runs (.github/workflows/ci.yml, `programs`)."""
    runs = []
    for f in sorted(Path("examples").glob("*.ayu")) + sorted(Path("examples").glob("*/main.ayu")):
        text = f.read_text(errors="replace")
        # Servers run until stopped.
        if "listen(" in text or "http.serve" in text:
            continue
        runs.append(str(f))
    runs += [str(f) for f in sorted(Path("tour").glob("*.ayu"))]
    tests = [(r, ["--explore", "20"]) for r in runs]
    tests += [(str(d) + "/main.ayu", []) for d in sorted(Path("x").glob("*/")) if d.is_dir()]
    tests += [(str(d) + "/", []) for d in sorted(Path("selfhost").glob("*/")) if d.is_dir()]
    return runs, tests


def tests_of(ayu, target, extra):
    """Each test's (result, output) and work, by name; or why there are none."""
    code, out = run([ayu, "test", target, "--json", *extra])
    found = {}
    for line in out.splitlines():
        if not line.startswith("{"):
            continue
        try:
            t = json.loads(line)
        except ValueError:
            continue
        if "test" in t:
            found[t["test"]] = (t.get("result"), json.dumps(t.get("output")), t.get("work"))
    if not found:
        return None, f"exit {code}: " + " ".join(out.split())[:300]
    return found, None


def first_difference(a, b):
    al, bl = a.splitlines(), b.splitlines()
    for i in range(max(len(al), len(bl))):
        x = al[i] if i < len(al) else "(nothing)"
        y = bl[i] if i < len(bl) else "(nothing)"
        if x != y:
            return f"line {i + 1}: old `{x[:120]}`, new `{y[:120]}`"
    return "the exit status"


def main():
    old, new = sys.argv[1], sys.argv[2]
    runs, tests = programs()

    same_runs, different_runs, varying, concurrent = 0, [], [], []
    for f in runs:
        o, n = run([old, "run", f]), run([new, "run", f])
        if o == n:
            same_runs += 1
        # Tasks run on threads, in the order the system gives them, which a
        # few runs more on one machine need not show (tour/23 printed in one
        # order on a laptop each time and in the other on a CI runner).
        elif "spawn " in Path(f).read_text(errors="replace"):
            concurrent.append(f)
        # Up to three runs more: a die shows the same face twice one time
        # in six, three times more one in 216.
        elif any(run([old, "run", f]) != o for _ in range(3)):
            varying.append(f)
        else:
            different_runs.append((f, first_difference(o[1], n[1]) if o[0] == n[0] else
                                   f"exit {o[0]} before, {n[0]} after"))

    same_tests, different_tests, unrun = 0, [], []
    work = []  # (target, test, old work, new work)
    for target, extra in tests:
        o, why_o = tests_of(old, target, extra)
        n, why_n = tests_of(new, target, extra)
        if o is None or n is None:
            if (o is None) != (n is None) or why_o != why_n:
                unrun.append((target, why_o or "ran", why_n or "ran"))
            continue
        for name in sorted(set(o) | set(n)):
            if name not in o or name not in n:
                different_tests.append((target, name, "only in the " + ("new" if name in n else "old") + " version"))
                continue
            (ro, outo, wo), (rn, outn, wn) = o[name], n[name]
            if (ro, outo) != (rn, outn):
                what = f"{ro} before, {rn} after" if ro != rn else "its output changed"
                different_tests.append((target, name, what))
            else:
                same_tests += 1
            if isinstance(wo, int) and isinstance(wn, int):
                work.append((target, name, wo, wn))

    print("### Programs run by both compilers")
    print()
    print(f"**Runs** (`ayu run`): {same_runs} print the same, {len(different_runs)} differ, "
          f"{len(varying) + len(concurrent)} not compared")
    if different_runs:
        print()
        for f, what in different_runs:
            print(f"- `{f}`: {what}")
    if varying:
        print()
        print("Not compared, as they differ from run to run: " + ", ".join(f"`{f}`" for f in varying))
    if concurrent:
        print()
        print("Not compared, as they run tasks at once, in an order that may differ: "
              + ", ".join(f"`{f}`" for f in concurrent))
    print()
    print(f"**Tests** (`ayu test`): {same_tests} with the same result and output, {len(different_tests)} changed")
    if different_tests:
        print()
        for target, name, what in different_tests:
            print(f"- `{target}`: \"{name}\": {what}")
    if unrun:
        print()
        for target, o, n in unrun:
            print(f"- `{target}`: old: {o}; new: {n}")
    changed = [w for w in work if w[2] != w[3]]
    if work:
        total_o, total_n = sum(w[2] for w in work), sum(w[3] for w in work)
        print()
        print(f"**Work** (the instructions the tests ran, the same at each run): "
              f"{total_o:,} before, {total_n:,} after ({(total_n / max(total_o, 1) - 1) * 100:+.2f}%); "
              f"{len(changed)} of {len(work)} tests changed")
        if changed:
            changed.sort(key=lambda w: abs(w[3] / max(w[2], 1) - 1), reverse=True)
            print()
            print("| test | before | after | change |")
            print("| --- | ---: | ---: | ---: |")
            for target, name, wo, wn in changed[:15]:
                print(f"| `{target}`: {name} | {wo:,} | {wn:,} | {(wn / max(wo, 1) - 1) * 100:+.1f}% |")
            if len(changed) > 15:
                print()
                print(f"and {len(changed) - 15} more.")


if __name__ == "__main__":
    main()
