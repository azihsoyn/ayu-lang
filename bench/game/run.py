#!/usr/bin/env python3
"""Runs The Computer Language Benchmarks Game's problems that Ayu has a
program for, against its own programs in Rust, Go and C.

    python3 bench/game/run.py [--runs N] [--small] [name...]

`fetch.sh` gets the Benchmarks Game's programs first. Each is built as its
page says (`rustc -C opt-level=3 -C codegen-units=1`, `go build`, `gcc -O3`),
for this machine's CPU in place of its `ivybridge`, and the Rust and Go ones
for Wasm too (wasm32-wasip1, GOOS=wasip1), run by the `wasmtime` command.
Ayu's is `bench/game/<name>.ayu`, built with `ayu build --exe --release`.

Every program is first run at the size the Benchmarks Game checks its output
at (`<n>_out` in its archive), and one whose output differs is left out and
said so: one that does not build, or needs a crate or a library, too. Then
each is run at the size the Benchmarks Game measures (`--small` takes the
checking size), `--runs` times, and the median of the time it took and of
the CPU time it used is printed.

The Benchmarks Game measures on a machine of 4 cores, and many of its
programs start 4 threads whatever the machine has. So every program is given
`--cores` (4 by default): Ayu's greent as `AYU_WORKERS`, Go as `GOMAXPROCS`,
Rust's rayon as `RAYON_NUM_THREADS` (a program that sets its own number, such
as fannkuchredux.go-2, takes it). A
program that starts more threads than that still runs them all: macOS has no
way to keep a process to some of the cores. The CPU time is in the table for
that reason.
"""

import argparse
import os
import re
import pathlib
import resource
import shutil
import statistics
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TARGET = HERE / "target"
SRC = TARGET / "src"

# The size each problem is measured at, from its programs' pages
# ("COMMAND LINE"), and the size its output is checked at.
SIZES = {
    "nbody": (50_000_000, 1000),
    "spectralnorm": (5500, 100),
    "mandelbrot": (16000, 200),
    "fannkuchredux": (12, 7),
    "binarytrees": (21, 10),
    "fasta": (25_000_000, 1000),
}

# How each language's programs are built: the file's language name, the
# command (with {src} and {out}) and the extension the compiler wants.
NATIVE = {
    "rust": (["rustc", "-C", "opt-level=3", "-C", "target-cpu=native", "-C", "codegen-units=1", "{src}", "-o", "{out}"], ".rs"),
    "go": (["go", "build", "-o", "{out}", "{src}"], ".go"),
    "gcc": (["cc", "-pipe", "-O3", "-fomit-frame-pointer", "-march=native", "{src}", "-o", "{out}", "-lm"], ".c"),
}
WASM = {
    "rust": (["rustc", "--target", "wasm32-wasip1", "-C", "opt-level=3", "-C", "codegen-units=1", "{src}", "-o", "{out}"], ".rs"),
    "go": (["go", "build", "-o", "{out}", "{src}"], ".go"),
}


def programs(name):
    """The Benchmarks Game's programs for `name`: (label, language, path)."""
    found = []
    for path in sorted((SRC / name).iterdir()):
        stem, _, lang = path.name.rpartition(".")
        if lang not in NATIVE:
            continue
        number = stem.rpartition("-")[2] if "-" in stem else "1"
        found.append((f"{lang}-{number}", lang, path))
    return found


# The crates the Rust programs use, at the newest version of the major one
# they were written for: the Benchmarks Game builds them against crates it
# keeps (`-L /opt/src/rust-libs`) and does not say which versions.
CRATES = {
    "rayon": "1",
    "typed_arena": "2",
    "num_cpus": "1",
    "itertools": "0.10",
    "indexmap": "1",
    "hashbrown": "0.14",
    "regex": "1",
    "num_traits": "0.2",
    "num": "0.4",
    "generic_array": "0.14",
    "numeric_array": "0.5",
    "libc": "0.2",
    "toolshed": "0.8",
    "spin": "0.9",
    "scoped_threadpool": "0.1",
    "crossbeam_utils": "0.8",
    "memchr": "2",
    "arrayvec": "0.7",
}


def crates(path):
    """The crates of CRATES that the Rust program at `path` names."""
    text = path.read_text(errors="replace")
    return sorted(c for c in CRATES if re.search(rf"\b(extern crate|use) {c}\b|\b{c}::", text))


def cargo_build(path, out, wasm):
    """Builds the Rust program at `path`, which uses crates, with cargo, into
    `out`. One target directory for them all, so each crate is built once."""
    used = crates(path)
    project = out.parent / (out.name + ".cargo")
    (project / "src").mkdir(parents=True, exist_ok=True)
    deps = "\n".join(f'{c.replace("_", "-")} = "{CRATES[c]}"' for c in used)
    (project / "Cargo.toml").write_text(
        f'[package]\nname = "game"\nversion = "0.0.0"\nedition = "2018"\n\n'
        f"[dependencies]\n{deps}\n\n[profile.release]\nopt-level = 3\ncodegen-units = 1\n\n[workspace]\n"
    )
    shutil.copy(path, project / "src" / "main.rs")
    cmd = ["cargo", "build", "--release", "--quiet"]
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET / "cargo"))
    if wasm:
        cmd += ["--target", "wasm32-wasip1"]
        built = TARGET / "cargo" / "wasm32-wasip1" / "release" / "game.wasm"
    else:
        env["RUSTFLAGS"] = "-C target-cpu=native"
        built = TARGET / "cargo" / "release" / "game"
    built.unlink(missing_ok=True)
    done = subprocess.run(cmd, cwd=project, capture_output=True, env=env)
    if done.returncode != 0 or not built.exists():
        return False
    shutil.copy(built, out)
    return True


def build(cmd, ext, path, out, env=None):
    """Builds `path` with `cmd` into `out`. False if it does not build."""
    if ext == ".rs" and crates(path):
        return cargo_build(path, out, "wasm32-wasip1" in cmd)
    work = out.parent / (out.name + ".build")
    work.mkdir(parents=True, exist_ok=True)
    src = work / ("main" + ext)
    shutil.copy(path, src)
    args = [a.format(src=src, out=out) for a in cmd]
    done = subprocess.run(args, cwd=work, capture_output=True, text=True, env=env)
    return done.returncode == 0 and out.exists()


CORES = {}


def run(cmd, n):
    """Runs `cmd n`: what it printed, the time it took and the CPU time it
    used, in seconds."""
    env = dict(os.environ, **CORES)
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    start = time.perf_counter()
    done = subprocess.run([*cmd, str(n)], capture_output=True, env=env)
    wall = time.perf_counter() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    if done.returncode != 0:
        return None, wall, cpu
    return done.stdout, wall, cpu


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--small", action="store_true")
    ap.add_argument("--cores", type=int, default=4)
    ap.add_argument("names", nargs="*")
    args = ap.parse_args()
    CORES.update(AYU_WORKERS=str(args.cores), GOMAXPROCS=str(args.cores), RAYON_NUM_THREADS=str(args.cores))
    if not SRC.exists():
        subprocess.run(["sh", str(HERE / "fetch.sh")], check=True)
    ayu = ROOT / "target" / "release" / "ayu"
    if not ayu.exists():
        sys.exit("run.py: build ayu first: cargo build --release")
    names = args.names or [p.stem for p in sorted(HERE.glob("*.ayu"))]
    wasmtime = shutil.which("wasmtime")
    left_out = []
    for name in names:
        big, small = SIZES[name]
        n = small if args.small else big
        want = (SRC / name / f"{small}_out").read_bytes()
        out = TARGET / "bin" / name
        out.mkdir(parents=True, exist_ok=True)
        rows = []  # (label, how, command)
        exe = out / "ayu"
        subprocess.run([str(ayu), "build", str(HERE / f"{name}.ayu"), "--exe", "--release", "-o", str(exe)], check=True, capture_output=True)
        rows.append(("ayu", "wasm", [str(exe)]))
        for label, lang, path in programs(name):
            if shutil.which(NATIVE[lang][0][0]):
                cmd, ext = NATIVE[lang]
                exe = out / f"{label}"
                if build(cmd, ext, path, exe):
                    rows.append((label, "native", [str(exe)]))
                else:
                    left_out.append(f"{name} {label} native: does not build here")
            if wasmtime and lang in WASM and shutil.which(WASM[lang][0][0]):
                cmd, ext = WASM[lang]
                module = out / f"{label}.wasm"
                env = dict(os.environ, GOOS="wasip1", GOARCH="wasm") if lang == "go" else None
                if build(cmd, ext, path, module, env):
                    compiled = out / f"{label}.cwasm"
                    subprocess.run([wasmtime, "compile", str(module), "-o", str(compiled)], check=True)
                    rows.append((label, "wasm", [wasmtime, "run", "--allow-precompiled", str(compiled)]))
                else:
                    left_out.append(f"{name} {label} wasm: does not build here")
        # Only the programs whose output is the Benchmarks Game's.
        checked = []
        for label, how, cmd in rows:
            got, _, _ = run(cmd, small)
            if got == want:
                checked.append((label, how, cmd))
            else:
                left_out.append(f"{name} {label} {how}: " + ("fails" if got is None else "prints other output"))
        if not any(label == "ayu" for label, _, _ in checked):
            sys.exit(f"run.py: Ayu's {name} does not print the Benchmarks Game's output")
        times = []
        for label, how, cmd in checked:
            walls, cpus = [], []
            for _ in range(args.runs):
                _, wall, cpu = run(cmd, n)
                walls.append(wall)
                cpus.append(cpu)
            times.append((label, how, statistics.median(walls), statistics.median(cpus)))
        ayu_wall = next(w for label, _, w, _ in times if label == "ayu")
        print(f"\n{name} {n}, {args.cores} cores, {args.runs} runs, the median:\n")
        print("| program | runs on | time | cpu | next to ayu |")
        print("| --- | --- | ---: | ---: | --- |")
        for label, how, wall, cpu in sorted(times, key=lambda t: t[2]):
            ratio = wall / ayu_wall
            rel = "" if label == "ayu" else (f"{ratio:.2f}x the time" if ratio >= 1 else f"{1 / ratio:.2f}x faster")
            print(f"| {label} | {how} | {wall:.2f} s | {cpu:.2f} s | {rel} |")
    if left_out:
        print("\nLeft out:\n")
        for line in left_out:
            print(f"- {line}")


if __name__ == "__main__":
    main()
