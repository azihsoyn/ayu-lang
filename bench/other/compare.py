#!/usr/bin/env python3
"""Runs the benchmarks in Ayu, Rust, Go and MoonBit and prints one table.

    python3 bench/other/compare.py [--runs N] [name...]

Ayu and Rust come from `ayu-bench`; Go from `go/`, MoonBit from `moonbit/`
(built for wasm-gc and for native). A language whose toolchain is not
installed is left out. Fails if a program's result differs from Ayu's.
"""

import json
import pathlib
import shutil
import subprocess
import sys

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
    columns = [
        ("ayu", {b["name"]: (b["result"], b["run_ms"]) for b in ayu}),
        ("rust", {b["name"]: (b["result"], b["native_ms"]) for b in ayu}),
    ]
    if shutil.which("go"):
        columns.append(("go", lines(["go", "run", ".", *args], HERE / "go")))
    if shutil.which("moon"):
        for target in ["wasm-gc", "native"]:
            cmd = ["moon", "run", "--release", "--target", target, ".", "--", *args]
            columns.append((f"moonbit {target}", lines(cmd, HERE / "moonbit")))

    print("| benchmark | " + " | ".join(name for name, _ in columns) + " |")
    print("| --- |" + " ---: |" * len(columns))
    failed = False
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
                failed = True
            cells.append(f"{ms:.1f} ms")
        print(f"| `{name}` | " + " | ".join(cells) + " |")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
