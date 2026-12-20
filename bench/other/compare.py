#!/usr/bin/env python3
"""Runs the programs in Ayu, Rust, Go and MoonBit and prints the tables of
bench/README.md. (The JSON ones are bench/json/run.sh's.)

    python3 bench/other/compare.py [--runs N] [name...]

The first table has each language as it is usually run: Ayu from `ayu-bench`, Rust from `rust/`, Go from `go/`, MoonBit from
`moonbit/`, built for native. The last is the same programs compiled to Wasm
and run by the `wasmtime` command: Rust (`rust/`, for wasm32-wasip1), Go
(GOOS=wasip1) and MoonBit (its `wasm` target, which always runs every
benchmark 15 times); and MoonBit's wasm-gc, which `moon` runs on V8. A column
whose toolchain is not installed, or is too old for its program, is left out.
After the tables come the toolchains' versions, and each column left out with
why. Fails if a program's result differs from Ayu's.
"""

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

from tables import PROGRAMS, header, row  # noqa: E402 (bench/tables.py)

# What each toolchain says its version is, asked in the directory its programs
# are built in (Go takes the version that `go.mod` names).
VERSIONS = [
    (["rustc", "--version"], HERE / "rust"),
    (["go", "version"], HERE / "go"),
    (["moon", "version"], HERE / "moonbit"),
    (["wasmtime", "--version"], HERE),
]

# The columns the tables do not have, each with why.
left_out = []


def leave_out(column, why):
    left_out.append(f"{column}: {why}")
    print(f"left out: {column}: {why}", file=sys.stderr)


def installed(tool, *columns):
    """Whether there is a command `tool`. Without it, `columns` are left out."""
    if shutil.which(tool):
        return True
    for column in columns:
        leave_out(column, f"there is no `{tool}`")
    return False


def measured_with():
    """Prints the versions, and what was left out."""
    print()
    print("Measured with:")
    print()
    for cmd, cwd in VERSIONS:
        if shutil.which(cmd[0]):
            said = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
            first = (said.stdout.strip().splitlines() or [f"{cmd[0]}: no version"])[0]
            print(f"- {first}")
    if left_out:
        print()
        print("Left out of the tables:")
        print()
        for column in left_out:
            print(f"- {column}")


def lines(cmd, cwd):
    """What `cmd` prints, as {name: (result, ms)} from `name result ms` lines."""
    out = subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True).stdout
    rows = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) == 3:
            rows[parts[0]] = (int(parts[1]), float(parts[2]))
    return rows


def table(ayu, columns):
    """Prints the columns as a table. False if a result differs from Ayu's."""
    print(header([name for name, _ in columns]))
    agree = True
    for b in ayu:
        name = b["name"]
        times = []
        for column, rows in columns:
            if name not in rows:
                times.append(None)
                continue
            result, ms = rows[name]
            if result != b["result"]:
                print(f"{name}: {column} gives {result}, Ayu {b['result']}", file=sys.stderr)
                agree = False
            times.append(ms)
        print(row(name, times))
    return agree


def by_hand(ayu, go):
    """The batch benchmarks that Go also runs split by hand over the cores
    (`<name>_par`), beside the plain Ayu program: what an automatic
    parallelization (SPEC §9.1) has to reach. False if a result differs."""
    batch = [b for b in ayu if b["name"] + "_par" in go]
    if not batch:
        return True
    print()
    print("Split by hand over the cores (Go), against the plain programs:")
    print()
    return table(
        batch,
        [
            ("ayu", {b["name"]: (b["result"], b["run_ms"]) for b in batch}),
            ("go by hand", {b["name"]: go[b["name"] + "_par"] for b in batch}),
            ("go", go),
        ],
    )


def build(column, cmd, cwd, env=None):
    """Runs a build command quietly. If it fails (a missing target, a compiler
    that is too old), `column` is left out, and this is False."""
    env = None if env is None else {**os.environ, **env}
    done = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        why = (done.stderr.strip().splitlines() or ["it said nothing"])[-1].strip()
        leave_out(column, f"`{' '.join(cmd)}` failed: {why}")
    return done.returncode == 0


def on_wasmtime(args, scratch):
    """The columns of the programs that Wasmtime runs."""
    columns = []
    if installed("cargo", "rust on Wasmtime"):
        rust = HERE / "rust"
        if build("rust on Wasmtime", ["cargo", "build", "--release", "--quiet", "--target", "wasm32-wasip1"], rust):
            module = rust / "target/wasm32-wasip1/release/ayu-bench-rust.wasm"
            columns.append(("rust", lines(["wasmtime", "run", str(module), *args], HERE)))
    if installed("go", "go on Wasmtime"):
        module = pathlib.Path(scratch) / "go.wasm"
        wasi = {"GOOS": "wasip1", "GOARCH": "wasm"}
        if build("go on Wasmtime", ["go", "build", "-o", str(module), "."], HERE / "go", wasi):
            columns.append(("go", lines(["wasmtime", "run", str(module), *args], HERE)))
    if installed("moon", "moonbit on Wasmtime"):
        moonbit = HERE / "moonbit"
        if build("moonbit on Wasmtime", ["moon", "build", "--release", "--target", "wasm"], moonbit):
            module = moonbit / "_build/wasm/release/build/benchmarks.wasm"
            columns.append(("moonbit", lines(["wasmtime", "run", str(module)], HERE)))
    return columns


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("names", nargs="*", metavar="name")
    given = parser.parse_args()
    if unknown := [n for n in given.names if n not in PROGRAMS]:
        parser.error(f"no program {', '.join(unknown)}; there are {', '.join(PROGRAMS)}")
    args = ["--runs", str(given.runs), *(given.names or PROGRAMS)]
    ayu = json.loads(
        subprocess.run(
            ["cargo", "run", "--release", "--quiet", "-p", "ayu-bench", "--", "--json", *args],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    )["benchmarks"]
    ayu_column = ("ayu", {b["name"]: (b["result"], b["run_ms"]) for b in ayu})
    # The same functions as `ayu-bench` runs, built with Rust's best settings.
    if not build("rust", ["cargo", "build", "--release", "--quiet"], HERE / "rust"):
        sys.exit("the Rust versions did not build")
    rust = lines([str(HERE / "rust/target/release/ayu-bench-rust"), *args], HERE)
    go = lines(["go", "run", ".", *args], HERE / "go") if installed("go", "go") else {}
    moonbit = {}
    if installed("moon", "moonbit", "moonbit wasm-gc"):
        for target in ["native", "wasm-gc"]:
            column = "moonbit" if target == "native" else "moonbit wasm-gc"
            if build(column, ["moon", "build", "--release", "--target", target], HERE / "moonbit"):
                cmd = ["moon", "run", "--release", "--target", target, ".", "--", *args]
                moonbit[target] = lines(cmd, HERE / "moonbit")

    columns = [ayu_column, ("rust", rust)]
    if go:
        columns.append(("go", go))
    if "native" in moonbit:
        columns.append(("moonbit", moonbit["native"]))
    print("Programs:")
    print()
    agree = table(ayu, columns)
    agree = by_hand(ayu, go) and agree

    if installed("wasmtime", "the table of Wasm programs"):
        with tempfile.TemporaryDirectory() as scratch:
            columns = [ayu_column, *on_wasmtime(args, scratch)]
        if "wasm-gc" in moonbit:
            columns.append(("moonbit wasm-gc, on V8", moonbit["wasm-gc"]))
        if len(columns) > 1:
            print()
            print("On Wasmtime:")
            print()
            agree = table(ayu, columns) and agree
    measured_with()
    sys.exit(0 if agree else 1)


if __name__ == "__main__":
    main()
