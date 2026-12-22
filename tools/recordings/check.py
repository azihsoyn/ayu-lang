#!/usr/bin/env python3
"""That the recordings in recordings/ hold test data only.

    python3 tools/recordings/check.py

This repository is public, and a recording holds what its run was given
(SPEC §12.8, "Secrets" and "Regression replay"). So a recording here may
answer only these calls, from data committed beside it:

- `fs.read` and `fs.exists` of a relative path inside its directory, and
  `fs.read`'s answer must be that file as committed, byte for byte;
- the clock (`clock.now`, `clock.monotonic`, `clock.unique`) and
  `random.bits`.

Any other call (the environment, the network, a database, `random.secure`,
...), a line this does not know, program arguments, or bytes kept beside
the recording (`<name>.blobs/`) are refused: such a recording is not
committed. Exits with 1 and says why, or with 0.
"""

import json
import sys
from pathlib import Path

ROOT = Path("recordings")
FILES = {"fs.read", "fs.exists"}
OTHERS = {"clock.now", "clock.monotonic", "clock.unique", "random.bits"}
HEADER = {"entry", "module", "mode", "hash-seed"}
EVENTS = {"N", "O", "O2", "L", "C", "E"}


def unhex(s):
    return b"" if s == "-" else bytes.fromhex(s)


def problems(rec):
    """What is wrong with the recording `rec`, one line each."""
    lines = rec.read_text(errors="replace").splitlines()
    if not lines or lines[0] != "ayu-recording 2":
        return ["not an `ayu-recording 2`"]
    found = []
    here = rec.parent.resolve()
    for n, line in enumerate(lines[1:], start=2):
        f = line.split(" ")
        tag = f[0]
        where = f"line {n}"
        if tag == "":
            continue
        if tag not in HEADER and tag not in EVENTS:
            found.append(f"{where}: `{tag}` is not a line this check knows")
            continue
        if tag == "entry" and any(a for a in f[2:]):
            found.append(f"{where}: the run was given arguments")
        if tag != "N":
            continue
        # N <task> <call> <ret> <bytes> <error> [<asked> [<payload>]]
        if len(f) < 6:
            found.append(f"{where}: a call with fields missing")
            continue
        call, data = f[2], f[4]
        if call not in FILES and call not in OTHERS:
            found.append(f"{where}: `{call}` answers from outside the repository")
            continue
        if data.startswith(("@", "#")):
            found.append(f"{where}: `{call}` keeps bytes beside the recording")
            continue
        if len(f) > 7:
            found.append(f"{where}: `{call}` has a payload")
            continue
        if call not in FILES:
            continue
        try:
            path = json.loads(unhex(f[6]).decode()) if len(f) > 6 else None
        except (ValueError, UnicodeDecodeError):
            path = None
        if not isinstance(path, str):
            found.append(f"{where}: `{call}` of no path")
            continue
        p = Path(path)
        target = (here / p).resolve()
        if p.is_absolute() or ".." in p.parts or here not in target.parents:
            found.append(f"{where}: `{call}` of {path!r}, outside its directory")
            continue
        if call == "fs.read" and f[5] == "-":
            try:
                committed = target.read_bytes()
            except OSError:
                found.append(f"{where}: `fs.read` of {path!r}, which is not committed")
                continue
            if unhex(data) != committed:
                found.append(f"{where}: `fs.read` of {path!r} answered other bytes than the file")
    return found


def main():
    bad = 0
    recs = sorted(ROOT.glob("**/*.ayurec"))
    for blobs in sorted(ROOT.glob("**/*.blobs")):
        print(f"{blobs}: bytes kept beside a recording")
        bad += 1
    for rec in recs:
        for p in problems(rec):
            print(f"{rec}: {p}")
            bad += 1
    if bad:
        print(f"{bad} problem(s): recordings here hold test data only (tools/recordings/check.py)")
        return 1
    print(f"{len(recs)} recording(s) hold test data only")
    return 0


if __name__ == "__main__":
    sys.exit(main())
