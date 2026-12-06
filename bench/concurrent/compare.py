#!/usr/bin/env python3
"""Runs the task workloads in Ayu and in Go and prints one table.

    python3 bench/concurrent/compare.py

Each program runs every workload five times and prints `name result
microseconds`; the table has the medians. Go is left out if it is not
installed. Fails if a workload's result differs between the two.
"""

import pathlib
import shutil
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def run(cmd, cwd):
    """What `cmd` prints, as {name: (result, median ms)}."""
    out = subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True).stdout
    results, times = {}, {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) != 3:
            sys.exit(f"unexpected line from {cmd[0]}: {line}")
        results[parts[0]] = int(parts[1])
        times.setdefault(parts[0], []).append(int(parts[2]) / 1000)
    return {name: (results[name], statistics.median(ts)) for name, ts in times.items()}


def main():
    ayu = ["cargo", "run", "--release", "--quiet", "--", "run", str(HERE / "tasks.ayu")]
    columns = [("ayu run", run(ayu, ROOT))]
    if shutil.which("go"):
        columns.append(("go", run(["go", "run", "."], HERE / "go")))

    print("| workload | " + " | ".join(name for name, _ in columns) + " |")
    print("| --- |" + " ---: |" * len(columns))
    failed = False
    for name, (expected, _) in columns[0][1].items():
        cells = []
        for column, rows in columns:
            result, ms = rows[name]
            if result != expected:
                print(f"{name}: {column} gives {result}, Ayu {expected}", file=sys.stderr)
                failed = True
            cells.append(f"{ms:.1f} ms")
        print(f"| `{name}` | " + " | ".join(cells) + " |")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
