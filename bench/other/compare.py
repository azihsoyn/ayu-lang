#!/usr/bin/env python3
"""Runs the programs in Ayu, Rust, Go and MoonBit and prints the tables of
bench/README.md. (The JSON ones are bench/json/run.sh's.)

    python3 bench/other/compare.py [--rounds N] [--runs N] [--keep] [name...]

A round runs each language in turn, so what else the machine does in a moment
falls on one round of one of them; a time is the median of the rounds'.
`--keep` writes the measurement into bench/results, two files (`programs` and
`wasm`), from which `bench/readme.py` writes the tables of README.md and
bench/README.md and the site draws its page.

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
import re
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent))

from results import document, keep, output, times  # noqa: E402 (bench/results.py)
from tables import PROGRAMS, header, row  # noqa: E402 (bench/tables.py)

# What is compared, by table. An id never changes, and a name may.
NATIVE = [
    {"id": "ayu", "name": "ayu", "language": "Ayu", "source": "bench/programs"},
    {"id": "rust", "name": "rust", "language": "Rust", "build": "rust", "source": "bench/other/rust"},
    {"id": "go", "name": "go", "language": "Go", "source": "bench/other/go"},
    {"id": "moonbit", "name": "moonbit", "language": "MoonBit", "source": "bench/other/moonbit"},
]
WASM = [
    {"id": "ayu", "name": "ayu", "language": "Ayu", "source": "bench/programs"},
    {
        "id": "rust",
        "name": "rust",
        "language": "Rust",
        "source": "bench/other/rust",
        "note": "Built for wasm32-wasip1, with Rust's own allocator, and run by the `wasmtime` command.",
    },
    {
        "id": "go",
        "name": "go",
        "language": "Go",
        "source": "bench/other/go",
        "note": "Built with GOOS=wasip1 and run by the `wasmtime` command.",
    },
    {
        "id": "moonbit",
        "name": "moonbit",
        "language": "MoonBit",
        "source": "bench/other/moonbit",
        "note": "Its `wasm` target, run by the `wasmtime` command; it runs each benchmark 15 times whatever `--runs` says.",
    },
    {
        "id": "moonbit-wasm-gc",
        "name": "moonbit wasm-gc, on V8",
        "language": "MoonBit",
        "source": "bench/other/moonbit",
        "note": "Its `wasm-gc` target, which `moon` runs on V8, not on Wasmtime.",
    },
]
BUILDS = {"rust": "lto = true, codegen-units = 1, mimalloc"}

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


def versions():
    """The toolchains' versions, by entrant id."""
    found = {}
    for key, cmd, cwd in [
        ("rust", ["rustc", "--version"], HERE / "rust"),
        ("go", ["go", "env", "GOVERSION"], HERE / "go"),
        ("moonbit", ["moon", "version"], HERE / "moonbit"),
        ("wasmtime", ["wasmtime", "--version"], HERE),
    ]:
        if said := output(cmd, cwd):
            found[key] = re.search(r"\d+(\.\d+)+", said.splitlines()[0])[0]
    return found


def one_round(args, scratch, built):
    """Each column once: {column: {name: (result, ms)}}. `built` is what
    built, so that a round builds nothing."""
    ayu = json.loads(
        subprocess.run(
            ["cargo", "run", "--release", "--quiet", "-p", "ayu-bench", "--", "--json", *args],
            cwd=ROOT,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
    )["benchmarks"]
    found = {"ayu": {b["name"]: (b["result"], b["run_ms"]) for b in ayu}}
    found["rust"] = lines([str(HERE / "rust/target/release/ayu-bench-rust"), *args], HERE)
    if "go" in built:
        found["go"] = lines(["go", "run", ".", *args], HERE / "go")
    for target in ["native", "wasm-gc"]:
        if target in built:
            cmd = ["moon", "run", "--release", "--target", target, ".", "--", *args]
            found["moonbit" if target == "native" else "moonbit wasm-gc"] = lines(cmd, HERE / "moonbit")
    for column, module in built.get("wasmtime", []):
        cmd = ["wasmtime", "run", str(module)] + ([] if column == "moonbit on Wasmtime" else args)
        found[column] = lines(cmd, HERE)
    return found


def build_all(scratch):
    """Builds every column that can be: {column: ...} of those that built."""
    if not build("rust", ["cargo", "build", "--release", "--quiet"], HERE / "rust"):
        sys.exit("the Rust versions did not build")
    built = {}
    if installed("go", "go"):
        built["go"] = True
    if installed("moon", "moonbit", "moonbit wasm-gc"):
        for target in ["native", "wasm-gc"]:
            column = "moonbit" if target == "native" else "moonbit wasm-gc"
            if build(column, ["moon", "build", "--release", "--target", target], HERE / "moonbit"):
                built[target] = True
    if installed("wasmtime", "the table of Wasm programs"):
        modules = []
        if installed("cargo", "rust on Wasmtime"):
            rust = HERE / "rust"
            if build("rust on Wasmtime", ["cargo", "build", "--release", "--quiet", "--target", "wasm32-wasip1"], rust):
                modules.append(("rust on Wasmtime", rust / "target/wasm32-wasip1/release/ayu-bench-rust.wasm"))
        if installed("go", "go on Wasmtime"):
            module = pathlib.Path(scratch) / "go.wasm"
            wasi = {"GOOS": "wasip1", "GOARCH": "wasm"}
            if build("go on Wasmtime", ["go", "build", "-o", str(module), "."], HERE / "go", wasi):
                modules.append(("go on Wasmtime", module))
        if installed("moon", "moonbit on Wasmtime"):
            moonbit = HERE / "moonbit"
            if build("moonbit on Wasmtime", ["moon", "build", "--release", "--target", "wasm"], moonbit):
                modules.append(("moonbit on Wasmtime", moonbit / "_build/wasm/release/build/benchmarks.wasm"))
        built["wasmtime"] = modules
    return built


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds", type=int, default=1, help="times each language has its turn (1)")
    parser.add_argument("--runs", type=int, default=5, help="runs of a program in a round (5)")
    parser.add_argument("--keep", action="store_true", help="keep the measurement in bench/results")
    parser.add_argument("names", nargs="*", metavar="name")
    given = parser.parse_args()
    if unknown := [n for n in given.names if n not in PROGRAMS]:
        parser.error(f"no program {', '.join(unknown)}; there are {', '.join(PROGRAMS)}")
    if given.keep and given.names:
        parser.error("--keep is for a whole measurement: leave out the names")
    if given.keep and output(["git", "status", "--porcelain"]):
        parser.error("--keep is for a measurement of a commit: commit the changes first")
    rounds = max(given.rounds, 1)
    args = ["--runs", str(given.runs), *(given.names or PROGRAMS)]

    # Each column's time of each program, a list of one median a round.
    per_round = {}
    results = {}
    with tempfile.TemporaryDirectory() as scratch:
        built = build_all(scratch)
        for i in range(rounds):
            print(f"round {i + 1} of {rounds}", file=sys.stderr)
            for column, rows in one_round(args, scratch, built).items():
                for name, (result, ms) in rows.items():
                    results.setdefault(column, {})[name] = result
                    per_round.setdefault(column, {}).setdefault(name, []).append(ms)

    import statistics

    def column(name):
        """{program: (result, median ms)} of a column that ran."""
        return {p: (results[name][p], statistics.median(ms)) for p, ms in per_round.get(name, {}).items()}

    ayu = [{"name": n, "result": results["ayu"][n], "run_ms": column("ayu")[n][1]} for n in per_round["ayu"]]
    native = [("ayu", column("ayu")), ("rust", column("rust"))]
    native += [(c, column(c)) for c in ["go", "moonbit"] if c in per_round]
    print("Programs:")
    print()
    agree = table(ayu, native)
    agree = by_hand(ayu, column("go") if "go" in per_round else {}) and agree
    wasm = [("ayu", column("ayu"))]
    for name, shown in [
        ("rust on Wasmtime", "rust"),
        ("go on Wasmtime", "go"),
        ("moonbit on Wasmtime", "moonbit"),
        ("moonbit wasm-gc", "moonbit wasm-gc, on V8"),
    ]:
        if name in per_round:
            wasm.append((shown, column(name)))
    if len(wasm) > 1:
        print()
        print("On Wasmtime:")
        print()
        agree = table(ayu, wasm) and agree
    measured_with()
    if not agree:
        sys.exit(1)

    if given.keep:
        found = versions()

        def kept(kind, entrants, columns):
            """The document of one table: `columns` maps an entrant's id to
            the column it was measured as."""
            entrants = [e for e in entrants if columns[e["id"]] in per_round]
            benchmarks = [
                {
                    "id": n,
                    "name": n,
                    "group": "programs",
                    "what": PROGRAMS[n],
                    "better": "less",
                    "result": str(results["ayu"][n]),
                    "times": times(
                        {
                            e["id"]: [round(ms * 1e6) for ms in per_round[columns[e["id"]]].get(n, [])]
                            for e in entrants
                        }
                    ),
                }
                for n in PROGRAMS
            ]
            used = {k: v for k, v in found.items() if k in columns or (kind == "wasm" and k == "wasmtime")}
            doc = document(
                kind,
                versions=used,
                builds=BUILDS if kind == "programs" else {},
                entrants=entrants,
                rounds=rounds,
                runs=given.runs,
                benchmarks=benchmarks,
            )
            print(f"kept in {keep(doc)}", file=sys.stderr)

        kept("programs", NATIVE, {"ayu": "ayu", "rust": "rust", "go": "go", "moonbit": "moonbit"})
        kept(
            "wasm",
            WASM,
            {
                "ayu": "ayu",
                "rust": "rust on Wasmtime",
                "go": "go on Wasmtime",
                "moonbit": "moonbit on Wasmtime",
                "moonbit-wasm-gc": "moonbit wasm-gc",
            },
        )


if __name__ == "__main__":
    main()
