"""The measurements kept in bench/results: one file each, and index.json, which
lists them newest first, for the site to draw."""

import json
import pathlib
import sys

RESULTS = pathlib.Path(__file__).resolve().parent / "results"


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
