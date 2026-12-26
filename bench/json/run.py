"""What run.sh runs once the files are fetched: builds each language's program,
times them in turn, checks that they agree, and prints the table."""

import argparse
import datetime
import json
import os
import pathlib
import platform
import re
import shutil
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
LANGS = HERE / "langs"
sys.path.insert(0, str(HERE.parent))

from results import changed, keep  # noqa: E402 (bench/results.py)
from tables import JSON, header, row  # noqa: E402 (bench/tables.py)

# What the table in bench/README.md was measured with, where no file here
# says which version is used (Cargo.lock and go.mod do).
MEASURED_WITH = {"node": "26.15.1", "rust": "1.100.1"}

# What is compared, in the table's order. An id never changes, and a name may:
# what --save wrote on two days is compared by id.
ENTRANTS = [
    {"id": "ayu", "name": "ayu", "language": "Ayu", "source": "bench/json/langs/ayu"},
    {
        "id": "ayu-doc",
        "name": "ayu json.Doc",
        "language": "Ayu",
        "source": "bench/json/langs/ayu/json_doc.ayu",
        "note": "It makes no tree: `json.index` reads the text into a tape, and the count reads "
        "it there. Only the files are read this way.",
    },
    {
        "id": "serde-json",
        "name": "serde_json",
        "language": "Rust",
        "build": "rust",
        "source": "bench/json/langs/rust-serde",
    },
    {
        "id": "simd-json-owned",
        "name": "simd-json owned",
        "language": "Rust",
        "build": "rust",
        "source": "bench/json/langs/rust-simd-json",
        "note": "It writes into the text it reads; the copy made for that is not in its time.",
    },
    {
        "id": "simd-json-borrowed",
        "name": "simd-json borrowed",
        "language": "Rust",
        "build": "rust",
        "source": "bench/json/langs/rust-simd-json",
        "note": "Its strings stay in the text, which has to be kept; the others copy them out. "
        "It writes into the text it reads; the copy made for that is not in its time.",
    },
    {
        "id": "simdjson-dom",
        "name": "simdjson DOM",
        "language": "C++",
        "build": "cpp",
        "source": "bench/json/langs/cpp-simdjson",
        "note": "Its tree and decoded strings stay in one parser, used again for each text, so a "
        "tree is of use until the parser reads the next one; the others make a tree of its own "
        "each time. It reads a padded copy of the text, made once, outside its time.",
    },
    {
        "id": "simdjson-ondemand",
        "name": "simdjson On-Demand",
        "language": "C++",
        "build": "cpp",
        "source": "bench/json/langs/cpp-simdjson",
        "note": "It makes no tree: each value is read in the text where the count asks for it, and "
        "every number and literal is read, so the whole text is checked. One parser, used again; "
        "the padded copy of the text is made once, outside its time.",
    },
    {"id": "node", "name": "node", "language": "JavaScript", "source": "bench/json/langs/node"},
    {"id": "go", "name": "go", "language": "Go", "source": "bench/json/langs/go"},
]
BUILDS = {"rust": "lto = true, codegen-units = 1, mimalloc", "cpp": "-O3 -std=c++17 -DNDEBUG"}

# The file each benchmark reads; the two without one make their orders.
FILES = {
    "json_twitter": "twitter.json",
    "json_citm": "citm_catalog.json",
    "json_canada": "canada.json",
    "json_github": "github_events.json",
    "json_gsoc": "gsoc-2018.json",
    "json_marine": "marine_ik.json",
    "json_instruments": "instruments.json",
    "json_random": "random.json",
    "json_fhir": "synthea_fhir.json",
    "json_gosource": "golang_source.json",
    "json_unicode": "string_unicode.json",
}


def bytes_of(bench, results):
    """The bytes of JSON that one run reads or writes, or None if not known."""
    if bench in FILES:
        size = (HERE / "data" / FILES[bench]).stat().st_size
        return size * (20_000_000 // size + 1)
    # json_write's result is the bytes it wrote, and json_read reads the same text.
    return results.get("json_write")


def output(cmd, cwd=ROOT):
    """What `cmd` prints, or None if it fails or is not there."""
    try:
        done = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    except OSError:
        return None
    return done.stdout.strip() if done.returncode == 0 else None


def build(cmd, cwd):
    """Builds quietly. False, with what it printed, if it fails."""
    print(f"building: {' '.join(cmd)} ({cwd.relative_to(ROOT)})", file=sys.stderr)
    done = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if done.returncode != 0:
        print(done.stderr, file=sys.stderr)
    return done.returncode == 0


def locked(lang, package):
    """The version of `package` in a Rust program's Cargo.lock."""
    text = (LANGS / lang / "Cargo.lock").read_text()
    return re.search(rf'name = "{re.escape(package)}"\nversion = "([^"]+)"', text)[1]


def version(text):
    return re.search(r"\d+(\.\d+)+", text)[0]


def prepare():
    """Builds the programs. The columns, each (id, command, directory), the
    versions, and why an id has no column: {id: reason}."""
    missing = {}
    cargo = ["cargo", "build", "--release", "--quiet", "--locked"]
    versions = {"rust": version(output(["rustc", "--version"]) or "0.0")}
    if not build([*cargo, "-p", "ayu-bench"], ROOT):
        sys.exit("the Ayu compiler did not build")
    target = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    bench = str(ROOT / target / "release/ayu-bench")
    columns = [("ayu", [bench, "--json"], ROOT), ("ayu-doc", [bench, "--json", "--doc"], ROOT)]

    def rust(lang, program, packages, kinds):
        cwd = LANGS / lang
        if not build([*cargo, "--target-dir", "target"], cwd):
            sys.exit(f"{lang} did not build")
        for package in packages:
            versions[package] = locked(lang, package)
        for column, args in kinds:
            columns.append((column, [str(cwd / "target/release" / program), *args], cwd))

    rust("rust-serde", "ayu-bench-serde", ["serde_json", "mimalloc"], [("serde-json", [])])
    rust(
        "rust-simd-json",
        "ayu-bench-simdjson",
        ["simd-json"],
        [("simd-json-owned", ["owned"]), ("simd-json-borrowed", ["borrowed"])],
    )
    cpp = LANGS / "cpp-simdjson"
    if shutil.which(os.environ.get("CXX", "c++")):
        if build(["./build.sh"], cpp):
            versions["simdjson"] = re.search(r"v([\d.]+)", (cpp / "build.sh").read_text())[1]
            versions["c++"] = version(output([os.environ.get("CXX", "c++"), "--version"]) or "0.0")
            program = str(cpp / "target/ayu-bench-simdjson-cpp")
            columns.append(("simdjson-dom", [program, "dom"], cpp))
            columns.append(("simdjson-ondemand", [program, "ondemand"], cpp))
        else:
            missing["simdjson-dom"] = missing["simdjson-ondemand"] = "its program did not build"
    else:
        missing["simdjson-dom"] = missing["simdjson-ondemand"] = "no C++ compiler is installed"
    if node := output(["node", "--version"]):
        versions["node"] = version(node)
        columns.append(("node", ["node", "main.mjs"], LANGS / "node"))
    else:
        missing["node"] = "node is not installed"
    go = LANGS / "go"
    if shutil.which("go"):
        if build(["go", "build", "-o", "target/ayu-bench-json", "."], go):
            versions["go"] = version(output(["go", "env", "GOVERSION"], go))
            columns.append(("go", [str(go / "target/ayu-bench-json")], go))
        else:
            missing["go"] = "its program did not build"
    else:
        missing["go"] = "go is not installed"
    for name, why in missing.items():
        print(f"left out: {name}: {why}", file=sys.stderr)
    return columns, versions, missing


def measure(column, runs, names):
    """One round of a column: {benchmark: (result, [ns of each run])}."""
    name, cmd, cwd = column
    text = subprocess.run(
        [*cmd, "--runs", str(runs), *names], cwd=cwd, check=True, stdout=subprocess.PIPE, text=True
    ).stdout
    if name.startswith("ayu"):
        return {b["name"]: (b["result"], b["run_ns"]) for b in json.loads(text)["benchmarks"]}
    rows = {}
    for line in text.splitlines():
        bench, result, *times = line.split()
        rows[bench] = (int(result), [int(t) for t in times])
    return rows


def cpu():
    """The processor's model, and how many cores the system sees."""
    model = output(["sysctl", "-n", "machdep.cpu.brand_string"])
    if not model and pathlib.Path("/proc/cpuinfo").exists():
        found = re.search(r"model name\s*: (.+)", pathlib.Path("/proc/cpuinfo").read_text())
        model = found and found[1]
    return {"model": model or platform.machine(), "arch": platform.machine(), "cores": os.cpu_count()}


def main():
    parser = argparse.ArgumentParser(prog="run.sh", description="Measures the JSON benchmarks.")
    parser.add_argument("--rounds", type=int, default=3, help="times each language has its turn (3)")
    parser.add_argument("--runs", type=int, default=15, help="runs of a benchmark in a round (15)")
    parser.add_argument("--quick", action="store_true", help="one round of 3 runs: a first look")
    parser.add_argument("--save", metavar="FILE", help="write every time, as JSON, to FILE")
    parser.add_argument("--keep", action="store_true", help="the same, in bench/results, for the site")
    parser.add_argument("names", nargs="*", metavar="name", help=", ".join(JSON))
    args = parser.parse_args()
    if unknown := [n for n in args.names if n not in JSON]:
        parser.error(f"no benchmark {', '.join(unknown)}; there are {', '.join(JSON)}")
    rounds, runs = (1, 3) if args.quick else (max(args.rounds, 1), max(args.runs, 1))
    names = [n for n in JSON if not args.names or n in args.names]
    if args.keep and (args.quick or args.names):
        parser.error("--keep is for a whole measurement: leave out --quick and the names")
    if args.keep and changed():
        parser.error("--keep is for a measurement of a commit: commit the changes first")

    columns, versions, missing = prepare()
    shown = {e["id"]: e["name"] for e in ENTRANTS}
    for name, used in MEASURED_WITH.items():
        if versions.get(name, used) != used:
            print(f"note: {name} {versions[name]} here; README.md's table has {used}", file=sys.stderr)

    # A round is one language after the other, so what else the machine does
    # in a moment falls on one round of one of them.
    times = {n: {column[0]: [] for column in columns} for n in names}
    results = {}
    agree = True
    for i in range(rounds):
        for column in columns:
            print(f"round {i + 1} of {rounds}: {column[0]}", file=sys.stderr)
            for bench, (result, ns) in measure(column, runs, names).items():
                expected = results.setdefault(bench, result)
                if result != expected:
                    print(f"{bench}: {column[0]} gives {result}, Ayu {expected}", file=sys.stderr)
                    agree = False
                times[bench][column[0]].append(ns)
    if not agree:
        sys.exit(1)

    def median(per_round):
        """The median of the rounds' medians, in nanoseconds."""
        return round(statistics.median(statistics.median(ns) for ns in per_round))

    machine = {"cpu": cpu(), "os": f"{platform.system()} {platform.release()}"}
    print(header([shown[column[0]] for column in columns]))
    for n in names:
        print(row(n, [median(t) / 1e6 if t else None for t in times[n].values()]))
    print()
    print(f"{rounds} round{'s' if rounds > 1 else ''} of {runs} runs, on {machine['cpu']['model']}, {machine['os']}; "
          + ", ".join(f"{k} {v}" for k, v in versions.items()))

    if args.save or args.keep:
        document = {
            "format": 1,
            "kind": "json",
            "date": datetime.date.today().isoformat(),
            "commit": output(["git", "rev-parse", "HEAD"]),
            "uncommitted_changes": changed(),
            "machine": machine,
            "versions": versions,
            "builds": BUILDS,
            "entrants": [
                {**e, "missing": missing[e["id"]]} if e["id"] in missing else e for e in ENTRANTS
            ],
            "rounds": rounds,
            "runs": runs,
            "benchmarks": [
                {
                    "id": n,
                    "name": n.removeprefix("json_"),
                    "group": "write" if n == "json_write" else "read",
                    "what": JSON[n],
                    "better": "less",
                    # As text: JavaScript rounds whole numbers above 2^53.
                    "result": str(results[n]) if n in results else None,
                    "bytes": bytes_of(n, results),
                    "times": [
                        {"in": entrant, "median_ns": median(t), "rounds_ns": t}
                        if t
                        else {"in": entrant, "missing": "its program left this benchmark out"}
                        for entrant, t in times[n].items()
                    ],
                }
                for n in names
            ],
        }
        if args.save:
            pathlib.Path(args.save).write_text(json.dumps(document, separators=(",", ":")) + "\n")
            print(f"saved in {args.save}", file=sys.stderr)
        if args.keep:
            print(f"kept in {keep(document)}", file=sys.stderr)


if __name__ == "__main__":
    main()
