#!/usr/bin/env python3
"""Runs the benchmarks in Ayu, Rust, Go and MoonBit (and the json ones in
JavaScript, on Node, and in Rust with simd-json) and prints two tables.

    python3 bench/other/compare.py [--runs N] [name...]

The first table is each language as it is usually run: Ayu and Rust from
`ayu-bench`, Go from `go/`, MoonBit from `moonbit/` (built for wasm-gc and
for native). The second is the same programs compiled to Wasm and run by
the `wasmtime` command, the engine `ayu run` uses: Rust (`rust/`, for
wasm32-wasip1), Go (GOOS=wasip1) and MoonBit (its `wasm` target, which
always runs every benchmark 15 times). A column whose toolchain is not
installed is left out. Fails if a program's result differs from Ayu's.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent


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
    print("| benchmark | " + " | ".join(name for name, _ in columns) + " |")
    print("| --- |" + " ---: |" * len(columns))
    agree = True
    for b in ayu:
        name = b["name"]
        cells = []
        for column, rows in columns:
            if name not in rows:
                cells.append("")
                continue
            result, ms = rows[name]
            if result != b["result"]:
                print(f"{name}: {column} gives {result}, Ayu {b['result']}", file=sys.stderr)
                agree = False
            cells.append(f"{ms:.1f} ms")
        print(f"| `{name}` | " + " | ".join(cells) + " |")
    return agree


def by_hand(ayu, go):
    """The batch benchmarks that Go also runs split by hand over the cores
    (`<name>_par`), beside the plain Ayu program: what an automatic
    parallelization (SPEC §9.1) has to reach. False if a result differs."""
    rows = [(b, go[b["name"] + "_par"]) for b in ayu if b["name"] + "_par" in go]
    if not rows:
        return True
    print()
    print("Split by hand over the cores (Go), against the plain programs:")
    print()
    print("| benchmark | ayu | go | go by hand |")
    print("| --- | ---: | ---: | ---: |")
    agree = True
    for b, (result, ms) in rows:
        name = b["name"]
        if result != b["result"]:
            print(f"{name}_par: go gives {result}, Ayu {b['result']}", file=sys.stderr)
            agree = False
        plain = f"{go[name][1]:.1f} ms" if name in go else ""
        print(f"| `{name}` | {b['run_ms']:.1f} ms | {plain} | {ms:.1f} ms |")
    return agree


def build(cmd, cwd, env=None):
    """Runs a build command quietly. False if it fails (a missing target)."""
    env = None if env is None else {**os.environ, **env}
    done = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)
    if done.returncode != 0:
        print(f"skipped: {' '.join(cmd)} failed", file=sys.stderr)
    return done.returncode == 0


def on_wasmtime(args, scratch):
    """The columns of the programs that Wasmtime runs."""
    columns = []
    if shutil.which("cargo"):
        rust = HERE / "rust"
        if build(["cargo", "build", "--release", "--quiet", "--target", "wasm32-wasip1"], rust):
            module = rust / "target/wasm32-wasip1/release/ayu-bench-rust.wasm"
            columns.append(("rust", lines(["wasmtime", "run", str(module), *args], HERE)))
    if shutil.which("go"):
        module = pathlib.Path(scratch) / "go.wasm"
        wasi = {"GOOS": "wasip1", "GOARCH": "wasm"}
        if build(["go", "build", "-o", str(module), "."], HERE / "go", wasi):
            columns.append(("go", lines(["wasmtime", "run", str(module), *args], HERE)))
    if shutil.which("moon"):
        moonbit = HERE / "moonbit"
        if build(["moon", "build", "--release", "--target", "wasm"], moonbit):
            module = moonbit / "_build/wasm/release/build/benchmarks.wasm"
            columns.append(("moonbit", lines(["wasmtime", "run", str(module)], HERE)))
    return columns


def main():
    args = sys.argv[1:]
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
    columns = [
        ayu_column,
        ("rust", {b["name"]: (b["result"], b["native_ms"]) for b in ayu}),
    ]
    go = {}
    if shutil.which("go"):
        go = lines(["go", "run", ".", *args], HERE / "go")
        columns.append(("go", go))
    if shutil.which("moon"):
        for target in ["wasm-gc", "native"]:
            cmd = ["moon", "run", "--release", "--target", target, ".", "--", *args]
            columns.append((f"moonbit {target}", lines(cmd, HERE / "moonbit")))
    if shutil.which("node"):
        columns.append(("node", lines(["node", "main.mjs", *args], HERE / "node")))
    if shutil.which("cargo") and any(b["name"].startswith("json_") for b in ayu):
        simdjson = HERE / "simdjson"
        if build(["cargo", "build", "--release", "--quiet"], simdjson):
            program = str(simdjson / "target/release/ayu-bench-simdjson")
            for kind in ["owned", "borrowed"]:
                columns.append((f"simd-json {kind}", lines([program, kind, *args], simdjson)))
    agree = table(ayu, columns)
    agree = by_hand(ayu, go) and agree

    if shutil.which("wasmtime"):
        with tempfile.TemporaryDirectory() as scratch:
            columns = [ayu_column, *on_wasmtime(args, scratch)]
        print()
        print("On Wasmtime:")
        print()
        agree = table(ayu, columns) and agree
    sys.exit(0 if agree else 1)


if __name__ == "__main__":
    main()
