#!/usr/bin/env python3
"""Runs other languages' Wasm on Wasmtime and on greent, and checks that the
two agree.

    python3 bench/engines.py

greent (https://github.com/azihsoyn/greent-wasmtime) is the runtime `ayu run`
and Ayu's executables run a program with tasks on. This checks it as a WASI
runtime for Wasm that other compilers made, beside the `wasmtime` command:

- bench/other's programs, built for wasm32-wasip1 from Rust, Go
  (GOOS=wasip1) and MoonBit (its `wasm` target);
- once bench/game/fetch.sh has fetched them, every Go and Rust program of the
  Benchmarks Game whose problem is in bench/game, built for wasm32-wasip1 as
  bench/game/run.py builds them, at the size its output is checked at;
- the Rust ones without crates again for wasm32-wasip1-threads, which only
  greent runs (the `wasmtime` command no longer has wasi-threads), against
  the Benchmarks Game's own output.

A program agrees when both print the same bytes and both succeed or both
fail (the code a failure exits with may differ: Wasmtime's is 134 on a trap,
greent's 1). Fails if any program does not agree. The `greent` command is
`GREENT`, or `greent` on the PATH: `cargo build --release --features cli` in
greent's repository builds it.
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "game"))
import run as game  # noqa: E402

GREENT = os.environ.get("GREENT") or shutil.which("greent")
WASMTIME = shutil.which("wasmtime")


def outcome(cmd):
    """What `cmd` printed, and whether it succeeded."""
    try:
        done = subprocess.run(cmd, capture_output=True, timeout=300)
    except subprocess.TimeoutExpired:
        return None, False
    return done.stdout, done.returncode == 0


def other(work):
    """bench/other's modules: (label, module, args)."""
    found = []
    rust = HERE / "other" / "rust"
    build = ["cargo", "build", "--release", "--quiet", "--target", "wasm32-wasip1"]
    if subprocess.run(build, cwd=rust, capture_output=True).returncode == 0:
        found.append(("other rust", rust / "target/wasm32-wasip1/release/ayu-bench-rust.wasm", []))
    if shutil.which("go"):
        module = work / "go.wasm"
        env = dict(os.environ, GOOS="wasip1", GOARCH="wasm")
        if subprocess.run(["go", "build", "-o", str(module), "."], cwd=HERE / "other" / "go", env=env, capture_output=True).returncode == 0:
            found.append(("other go", module, []))
    if shutil.which("moon"):
        moonbit = HERE / "other" / "moonbit"
        if subprocess.run(["moon", "build", "--release", "--target", "wasm"], cwd=moonbit, capture_output=True).returncode == 0:
            found.append(("other moonbit", moonbit / "_build/wasm/release/build/benchmarks.wasm", []))
    return found


def benchmarks_game(work):
    """The Benchmarks Game's Go and Rust programs: (label, module, args, threads)."""
    found = []
    if not game.SRC.exists():
        print("bench/game/fetch.sh has not fetched the Benchmarks Game's programs: they are left out", file=sys.stderr)
        return found
    names = [p.stem for p in sorted((HERE / "game").glob("*.ayu"))]
    for name in names:
        small = game.SIZES[name][1]
        for label, lang, path in game.programs(name):
            if lang not in game.WASM or not shutil.which(game.WASM[lang][0][0]):
                continue
            cmd, ext = game.WASM[lang]
            module = work / f"{name}.{label}.wasm"
            env = dict(os.environ, GOOS="wasip1", GOARCH="wasm") if lang == "go" else None
            if game.build(cmd, ext, path, module, env):
                found.append((f"{name} {label}", module, [str(small)], False))
            if lang == "rust" and not game.crates(path):
                threads = work / f"{name}.{label}.threads.wasm"
                cmd = [a.replace("wasm32-wasip1", "wasm32-wasip1-threads") for a in cmd]
                if game.build(cmd, ext, path, threads):
                    found.append((f"{name} {label} (threads)", threads, [str(small)], True))
    return found


def main():
    if not WASMTIME:
        sys.exit("engines.py: the `wasmtime` command is not installed")
    if not GREENT:
        sys.exit("engines.py: no greent: set GREENT, or put `greent` on the PATH")
    agree = True
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        work = pathlib.Path(tmp)
        for label, module, args in other(work):
            w = outcome([WASMTIME, "run", str(module), *args])
            g = outcome([GREENT, str(module), *args])
            # Each line is `name result ms`: the times differ.
            same = [l.split()[:2] for l in (w[0] or b"").splitlines()] == [l.split()[:2] for l in (g[0] or b"").splitlines()]
            ok = same and w[1] == g[1] and w[1]
            rows.append((label, "agree" if ok else "DIFFER"))
            agree &= ok
        for label, module, args, threads in benchmarks_game(work):
            name = label.split()[0]
            want = (game.SRC / name / f"{args[0]}_out").read_bytes()
            g = outcome([GREENT, str(module), *args])
            if threads:
                # Only greent runs it: checked against the expected output.
                ok = g == (want, True)
                rows.append((label, "greent prints the expected output" if ok else "greent DIFFERS from the expected output"))
            else:
                w = outcome([WASMTIME, "run", str(module), *args])
                ok = w[0] == g[0] and w[1] == g[1]
                what = "agree" if ok else "DIFFER"
                if ok and not w[1]:
                    what = "agree (both fail)"
                elif ok and w[0] != want:
                    what = "agree (on output other than the expected)"
                rows.append((label, what))
            agree &= ok
    print("| program | wasmtime and greent |")
    print("| --- | --- |")
    for label, what in rows:
        print(f"| {label} | {what} |")
    if not agree:
        sys.exit(1)


if __name__ == "__main__":
    main()
