#!/usr/bin/env python3
"""How fast the modules of the compiler written in Ayu run, next to the Rust
compiler's (SPEC §14, step 15).

    python3 -I tools/selfhost/compare.py [--ayu PATH] [--rounds N] [--runs N] [name...]

Builds each of bench/programs/*.ayu (or those named) twice, with `ayu build`
and with `ayu build --selfhost`, checks that the two runs give the same, and
times them: each round runs the two modules one after the other, `--runs`
times each, and the time of a module is the median of its runs over all
rounds. A run is `ayu run --release --built=<module>` with AYU_NO_CACHE=1, so
each time has Wasmtime's compilation in it, for both alike.

Prints a table of the two times and the ratio (above 1: the Ayu compiler's
module is slower), and the geometric mean of the ratios. Fails if any pair of
runs does not agree. The Rust compiler stays the one `ayu` runs by default
until the ratios are about 1.

This is not one of bench/'s tables: those are measured by ayu-bench and feed
the README and the site.
"""

import argparse
import math
import os
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
PROGRAMS = ROOT / "bench" / "programs"


def run(cmd, **kw):
    """`cmd`'s (status, stdout, stderr)."""
    done = subprocess.run(cmd, capture_output=True, text=True, **kw)
    return done.returncode, done.stdout, done.stderr


def build(ayu, program, out, selfhost, env):
    flags = ["--selfhost"] if selfhost else []
    status, _, err = run([ayu, "build", str(program), "-o", str(out), *flags], env=env)
    if status != 0:
        sys.exit(f"ayu build {' '.join(flags)} {program.name}: {err.strip()}")


def timed(ayu, program, module, env):
    """One run: (seconds, what it gave)."""
    start = time.perf_counter()
    gave = run([ayu, "run", "--release", f"--built={module}", str(program)], env=env)
    return time.perf_counter() - start, gave


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--ayu", default=str(ROOT / "target" / "release" / "ayu"))
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("names", nargs="*")
    args = parser.parse_args()
    if not pathlib.Path(args.ayu).is_file():
        sys.exit(f"{args.ayu} is not there: `cargo build --release`, or give --ayu")
    programs = sorted(PROGRAMS.glob("*.ayu"))
    if args.names:
        programs = [p for p in programs if p.stem in args.names]
        missing = set(args.names) - {p.stem for p in programs}
        if missing:
            sys.exit(f"not in bench/programs: {', '.join(sorted(missing))}")
    env = dict(os.environ, AYU_NO_CACHE="1")
    env.pop("AYU_RUNTIME", None)
    env.pop("AYU_ADMIN_PORT", None)
    rows = []
    with tempfile.TemporaryDirectory() as work:
        work = pathlib.Path(work)
        for p in programs:
            rust, ours = work / f"{p.stem}-rust.wasm", work / f"{p.stem}-selfhost.wasm"
            build(args.ayu, p, rust, False, env)
            build(args.ayu, p, ours, True, env)
            times = {rust: [], ours: []}
            for _ in range(args.rounds):
                for module in (rust, ours):
                    for _ in range(args.runs):
                        seconds, gave = timed(args.ayu, p, module, env)
                        times[module].append((seconds, gave))
            gave = {m: {g for _, g in t} for m, t in times.items()}
            if len(gave[rust]) != 1 or gave[rust] != gave[ours]:
                sys.exit(f"{p.stem}: the two modules do not give the same: {gave}")
            r = statistics.median(s for s, _ in times[rust]) * 1000
            o = statistics.median(s for s, _ in times[ours]) * 1000
            sizes = (rust.stat().st_size, ours.stat().st_size)
            rows.append((p.stem, r, o, o / r, sizes))
    print("| benchmark | rust compiler (ms) | ayu compiler (ms) | ratio | module bytes (rust / ayu) |")
    print("| --- | ---: | ---: | ---: | ---: |")
    for name, r, o, ratio, (rs, os_) in rows:
        print(f"| `{name}` | {r:.1f} | {o:.1f} | {ratio:.2f} | {rs} / {os_} |")
    mean = math.exp(statistics.mean(math.log(x[3]) for x in rows))
    print(f"\ngeometric mean of the ratios: {mean:.2f} ({args.rounds} rounds of {args.runs} runs, AYU_NO_CACHE=1)")


if __name__ == "__main__":
    main()
