#!/usr/bin/env python3
"""Runs the benchmarks in Ayu, Rust, Go and MoonBit (and the json ones in
JavaScript, on Node, and in Rust with simd-json) and prints the tables of
bench/README.md.

    python3 bench/other/compare.py [--runs N] [name...]

The first tables, of the programs and of JSON, have each language as it is
usually run: Ayu from `ayu-bench`, Rust from `rust/`, Go from `go/`, MoonBit from
`moonbit/`, built for native. The last is the same programs compiled to Wasm
and run by the `wasmtime` command: Rust (`rust/`, for wasm32-wasip1), Go
(GOOS=wasip1) and MoonBit (its `wasm` target, which always runs every
benchmark 15 times); and MoonBit's wasm-gc, which `moon` runs on V8. A column
whose toolchain is not installed is left out. Fails if a program's result
differs from Ayu's.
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
sys.path.insert(0, str(HERE.parent))

from tables import header, row  # noqa: E402 (bench/tables.py)


# Go's newer JSON package, much faster at reading, is still behind an experiment.
GO = {"GOEXPERIMENT": "jsonv2"}


def lines(cmd, cwd, env=None):
    """What `cmd` prints, as {name: (result, ms)} from `name result ms` lines."""
    env = None if env is None else {**os.environ, **env}
    out = subprocess.run(cmd, cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout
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
        wasi = {**GO, "GOOS": "wasip1", "GOARCH": "wasm"}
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
    programs = [b for b in ayu if not b["name"].startswith("json_")]
    documents = [b for b in ayu if b["name"].startswith("json_")]
    ayu_column = ("ayu", {b["name"]: (b["result"], b["run_ms"]) for b in ayu})
    # The same functions as `ayu-bench` runs, built with Rust's best settings.
    if not build(["cargo", "build", "--release", "--quiet"], HERE / "rust"):
        sys.exit("the Rust versions did not build")
    rust = lines([str(HERE / "rust/target/release/ayu-bench-rust"), *args], HERE)
    go = lines(["go", "run", ".", *args], HERE / "go", GO) if shutil.which("go") else {}
    moonbit = {}
    if programs and shutil.which("moon"):
        for target in ["native", "wasm-gc"]:
            cmd = ["moon", "run", "--release", "--target", target, ".", "--", *args]
            moonbit[target] = lines(cmd, HERE / "moonbit")
    agree = True

    if programs:
        columns = [ayu_column, ("rust", rust)]
        if go:
            columns.append(("go", go))
        if "native" in moonbit:
            columns.append(("moonbit", moonbit["native"]))
        print("Programs:")
        print()
        agree = table(programs, columns) and agree
        agree = by_hand(ayu, go) and agree

    if documents:
        columns = [ayu_column, ("serde_json", rust)]
        simdjson = HERE / "simdjson"
        if shutil.which("cargo") and build(["cargo", "build", "--release", "--quiet"], simdjson):
            program = str(simdjson / "target/release/ayu-bench-simdjson")
            for kind in ["owned", "borrowed"]:
                columns.append((f"simd-json {kind}", lines([program, kind, *args], simdjson)))
        if shutil.which("node"):
            columns.append(("node", lines(["node", "main.mjs", *args], HERE / "node")))
        if go:
            columns.append(("go", go))
        print()
        print("JSON:")
        print()
        agree = table(documents, columns) and agree

    if programs and shutil.which("wasmtime"):
        with tempfile.TemporaryDirectory() as scratch:
            columns = [ayu_column, *on_wasmtime(args, scratch)]
        if "wasm-gc" in moonbit:
            columns.append(("moonbit wasm-gc, on V8", moonbit["wasm-gc"]))
        if len(columns) > 1:
            print()
            print("On Wasmtime:")
            print()
            agree = table(programs, columns) and agree
    sys.exit(0 if agree else 1)


if __name__ == "__main__":
    main()
