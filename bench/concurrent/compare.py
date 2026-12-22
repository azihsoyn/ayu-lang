#!/usr/bin/env python3
"""Runs the task workloads in Ayu (on greent, and on OS threads) and in Go,
and prints one table.

    python3 bench/concurrent/compare.py [--rounds N] [--keep]

Each program runs every workload five times and prints `name result
microseconds`; a round runs each program once, and the table has the median
of the rounds' medians. Go is left out if it is not installed. Fails if a
workload's result differs between them. `--keep` writes the measurement into
bench/results (`tasks`), for the tables of README.md and bench/README.md
(`bench/readme.py`) and the site.
"""

import argparse

import os
import pathlib
import shutil
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

from results import document, keep, output, times  # noqa: E402 (bench/results.py)
from tables import TASKS, header, row  # noqa: E402 (bench/tables.py)

# What is compared. An id never changes, and a name may.
ENTRANTS = [
    {"id": "ayu", "name": "ayu", "language": "Ayu", "source": "bench/concurrent/tasks.ayu"},
    {"id": "go", "name": "go", "language": "Go", "source": "bench/concurrent/go"},
    {
        "id": "ayu-os-threads",
        "name": "ayu on OS threads",
        "language": "Ayu",
        "source": "bench/concurrent/tasks.ayu",
        "note": "A thread of the operating system for each task (AYU_RUNTIME=threads), not greent.",
    },
]


def run(cmd, cwd, env=None):
    """What `cmd` prints, as {name: (result, median ms)}."""
    env = {**os.environ, **(env or {})}
    out = subprocess.run(cmd, cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout
    results, times = {}, {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) != 3:
            sys.exit(f"unexpected line from {cmd[0]}: {line}")
        results[parts[0]] = int(parts[1])
        times.setdefault(parts[0], []).append(int(parts[2]) / 1000)
    return {name: (results[name], statistics.median(ts)) for name, ts in times.items()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds", type=int, default=1, help="times each program has its turn (1)")
    parser.add_argument("--keep", action="store_true", help="keep the measurement in bench/results")
    given = parser.parse_args()
    if given.keep and output(["git", "status", "--porcelain"]):
        parser.error("--keep is for a measurement of a commit: commit the changes first")
    rounds = max(given.rounds, 1)
    ayu = ["cargo", "run", "--release", "--quiet", "--", "run", str(HERE / "tasks.ayu")]
    # On greent (the default), and with an OS thread for each task.
    commands = [("ayu", ayu, ROOT, None)]
    if shutil.which("go"):
        commands.append(("go", ["go", "run", "."], HERE / "go", None))
    commands.append(("ayu-os-threads", ayu, ROOT, {"AYU_RUNTIME": "threads"}))
    per_round = {c[0]: {} for c in commands}
    results = {}
    for i in range(rounds):
        print(f"round {i + 1} of {rounds}", file=sys.stderr)
        for entrant, cmd, cwd, env in commands:
            for name, (result, ms) in run(cmd, cwd, env).items():
                results.setdefault(entrant, {})[name] = result
                per_round[entrant].setdefault(name, []).append(ms)

    shown = {e["id"]: e["name"] for e in ENTRANTS}
    print(header([shown[c[0]] for c in commands]))
    failed = False
    for name, expected in results["ayu"].items():
        cells = []
        for entrant, *_ in commands:
            if results[entrant][name] != expected:
                print(f"{name}: {shown[entrant]} gives {results[entrant][name]}, Ayu {expected}", file=sys.stderr)
                failed = True
            cells.append(statistics.median(per_round[entrant][name]))
        print(row(name, cells))
    if failed:
        sys.exit(1)

    if given.keep:
        versions = {}
        if go := output(["go", "env", "GOVERSION"], HERE / "go"):
            versions["go"] = go.removeprefix("go")
        ran = [e for e in ENTRANTS if e["id"] in per_round]
        benchmarks = [
            {
                "id": name,
                "name": name,
                "group": "tasks",
                "what": TASKS[name],
                "better": "less",
                "result": str(results["ayu"][name]),
                "times": times({e["id"]: [round(ms * 1e6) for ms in per_round[e["id"]][name]] for e in ran}),
            }
            for name in results["ayu"]
        ]
        doc = document("tasks", versions=versions, builds={}, entrants=ran, rounds=rounds, runs=5, benchmarks=benchmarks)
        print(f"kept in {keep(doc)}", file=sys.stderr)


if __name__ == "__main__":
    main()
