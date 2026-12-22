#!/usr/bin/env python3
"""Writes the tables of README.md and bench/README.md from the measurements
kept in bench/results, so that they show what the site shows.

    python3 bench/readme.py          # write them
    python3 bench/readme.py --check  # fail if one differs from its file

A table is written between two lines:

    <!-- bench programs -->
    <!-- /bench -->

which name the kind of measurement (`programs`, `wasm`, `tasks`, `json`);
the newest file of that kind fills it. The opening line may keep some of the
rows and columns, in its own order:

    <!-- bench programs rows=fib,trees entrants=ayu,rust,go -->

and `form=ratio` makes a table of Ayu next to the second entrant, how many
times faster or slower, from the fastest row to the slowest.
"""

import argparse
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

from results import newest  # noqa: E402 (bench/results.py)
from tables import header, row  # noqa: E402 (bench/tables.py)

PAGES = [ROOT / "README.md", HERE / "README.md", HERE / "ROADMAP.md"]

SECTION = re.compile(r"(<!-- bench (?P<spec>[^>]*?) -->\n)(?P<body>.*?)(<!-- /bench -->)", re.S)


def table(spec):
    """The text of the table `spec` asks for, or None if there is no
    measurement of its kind."""
    kind, *options = spec.split()
    found = newest(kind)
    if found is None:
        return None
    picked = dict(o.split("=", 1) for o in options)
    entrants = found["entrants"]
    if "entrants" in picked:
        by_id = {e["id"]: e for e in entrants}
        entrants = [by_id[i] for i in picked["entrants"].split(",") if i in by_id]
    benchmarks = found["benchmarks"]
    if "rows" in picked:
        by_id = {b["id"]: b for b in benchmarks}
        benchmarks = [by_id[i] for i in picked["rows"].split(",") if i in by_id]
    if picked.get("form") == "ratio":
        lines = ratio(benchmarks, entrants)
    else:
        lines = [header([e["name"] for e in entrants])]
        for b in benchmarks:
            ns = {t["in"]: t["median_ns"] for t in b["times"] if "median_ns" in t}
            lines.append(row(b["id"], [ns[e["id"]] / 1e6 if e["id"] in ns else None for e in entrants]))
    rounds = found["rounds"]
    lines.append("")
    lines.append(
        f"Measured on {found['date']} at `{found['commit'][:8]}`: the median of "
        f"{rounds} round{'s' if rounds != 1 else ''} of {found['runs']} runs "
        f"([{found['date']}-{kind}-{found['commit'][:8]}.json](bench/results/{found['date']}-{kind}-{found['commit'][:8]}.json))."
    )
    return "\n".join(lines) + "\n"


def ratio(benchmarks, entrants):
    """The lines of a table of the first entrant next to the second."""
    first, second = entrants[0], entrants[1]
    rows = []
    for b in benchmarks:
        ns = {t["in"]: t["median_ns"] for t in b["times"] if "median_ns" in t}
        if first["id"] in ns and second["id"] in ns:
            rows.append((ns[first["id"]] / ns[second["id"]], b["id"], ns[first["id"]], ns[second["id"]]))
    lines = [
        f"| benchmark | {first['name']} | {second['name']} | next to {second['name']} |",
        "| --- | ---: | ---: | --- |",
    ]
    for times, name, a, b in sorted(rows):
        how = f"{1 / times:.1f}x faster" if times < 1 else f"{times:.1f}x slower"
        lines.append(f"| `{name}` | {a / 1e6:.1f} ms | {b / 1e6:.1f} ms | {how} |")
    return lines


def written(text, page):
    """`text` with each of its tables written again. A link to bench/results
    is made relative to the page."""

    def one(m):
        body = table(m["spec"])
        if body is None:
            return m[0]
        if page.parent == HERE:
            body = body.replace("](bench/results/", "](results/")
        return m[1] + "\n" + body + "\n" + m[4]

    return SECTION.sub(one, text)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="fail if a table differs from its file")
    check = parser.parse_args().check
    stale = []
    for page in PAGES:
        text = page.read_text()
        now = written(text, page)
        if now != text:
            if check:
                stale.append(str(page.relative_to(ROOT)))
            else:
                page.write_text(now)
                print(f"wrote {page.relative_to(ROOT)}", file=sys.stderr)
    if stale:
        sys.exit(f"tables differ from bench/results in {', '.join(stale)}: run `python3 bench/readme.py`")


if __name__ == "__main__":
    main()
