"""The measurements kept in bench/results: one file each, and index.json, which
lists them newest first, for the site to draw. The tables of README.md and
bench/README.md are written from the same files (readme.py), so one
measurement is what all three show.

A file is one kind of measurement (`programs`, `wasm`, `tasks`, `json`), in
one form: which programs were compared (`entrants`), and for each benchmark
the median time of each, with the medians of the rounds it came from."""

import datetime
import json
import os
import pathlib
import platform
import re
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
RESULTS = HERE / "results"


def keep(document):
    """Writes a measurement into bench/results and lists it. Refuses one that
    cannot be traced to a commit."""
    if document["uncommitted_changes"] or not document["commit"]:
        sys.exit("not kept: commit the changes first, so that the commit says what was measured")
    RESULTS.mkdir(exist_ok=True)
    name = f"{document['date']}-{document['kind']}-{document['commit'][:8]}.json"
    path = RESULTS / name
    if path.exists():
        sys.exit(f"not kept: {name} is there already")
    path.write_text(json.dumps(document, separators=(",", ":")) + "\n")
    index()
    return path


def index():
    """Makes index.json again from the files that are there. Of one day's, one
    that is not listed yet is newer than those that are."""
    listed = RESULTS / "index.json"
    known = [f["file"] for f in json.loads(listed.read_text())["files"]] if listed.exists() else []
    files = []
    for path in RESULTS.glob("*.json"):
        if path.name != "index.json":
            d = json.loads(path.read_text())
            files.append({"file": path.name, "kind": d["kind"], "date": d["date"], "commit": d["commit"]})
    files.sort(key=lambda f: known.index(f["file"]) if f["file"] in known else -1)
    files.sort(key=lambda f: f["date"], reverse=True)
    (RESULTS / "index.json").write_text(json.dumps({"format": 1, "files": files}, indent=1) + "\n")


def newest(kind):
    """The newest measurement of `kind`, or None if there is none."""
    listed = RESULTS / "index.json"
    if not listed.exists():
        return None
    for f in json.loads(listed.read_text())["files"]:
        if f["kind"] == kind:
            return json.loads((RESULTS / f["file"]).read_text())
    return None


def output(cmd, cwd=ROOT):
    """What `cmd` prints, or None if it fails or is not there."""
    try:
        done = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    except OSError:
        return None
    return done.stdout.strip() if done.returncode == 0 else None


def changed():
    """Whether the tree has changes that are not committed. Those in
    bench/results are left out: one measurement keeps several files there,
    and the commit says what was measured, not what was kept."""
    return bool(output(["git", "status", "--porcelain", "--", ".", ":!bench/results"]))


def machine():
    """The processor's model, how many cores the system sees, and the system."""
    model = output(["sysctl", "-n", "machdep.cpu.brand_string"])
    if not model and pathlib.Path("/proc/cpuinfo").exists():
        found = re.search(r"model name\s*: (.+)", pathlib.Path("/proc/cpuinfo").read_text())
        model = found and found[1]
    cpu = {"model": model or platform.machine(), "arch": platform.machine(), "cores": os.cpu_count()}
    return {"cpu": cpu, "os": f"{platform.system()} {platform.release()}"}


def median_ns(per_round):
    """The median of the rounds' times, each already a median, in nanoseconds."""
    return round(statistics.median(per_round))


def document(kind, *, versions, builds, entrants, rounds, runs, benchmarks):
    """A measurement of `kind`, with what every kind says of where and when it
    was made."""
    return {
        "format": 1,
        "kind": kind,
        "date": datetime.date.today().isoformat(),
        "commit": output(["git", "rev-parse", "HEAD"]),
        "uncommitted_changes": changed(),
        "machine": machine(),
        "versions": versions,
        "builds": builds,
        "entrants": entrants,
        "rounds": rounds,
        "runs": runs,
        "benchmarks": benchmarks,
    }


def times(per_entrant):
    """The `times` of a benchmark from {entrant id: [ns of each round]}: an
    entrant with no rounds did not run it, and is left out."""
    return [
        {"in": entrant, "median_ns": median_ns(rounds), "rounds_ns": rounds}
        for entrant, rounds in per_entrant.items()
        if rounds
    ]
