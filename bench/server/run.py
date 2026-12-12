#!/usr/bin/env python3
"""Puts the same JSON API server in Ayu, Go and Rust under the same load, and
prints one table.

    python3 bench/server/run.py [--seconds 10] [--connections 64] [--cores 4]

Each server is built for speed (`ayu build --exe --release`, `go build`,
`cargo build --release`), started on a free port and given `--cores` threads
(`AYU_WORKERS`, `GOMAXPROCS`, `TOKIO_WORKER_THREADS`). Before any load, each
request of `CHECKS` must get the same status and body from all three, so they
do the same work. Then `oha` (https://github.com/hatoo/oha) sends each
workload for `--seconds` over `--connections` connections that are kept
alive, and the table has the requests a second, the median and 99th
percentile latency, and the most memory the server held (its resident set,
sampled every 50 ms). `oha` runs on the same machine, so it takes cores too.
"""

import argparse
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
AUTH = "Bearer bench-token"
ORDER = json.dumps(
    {
        "customer_id": 7,
        "items": [{"sku": f"SKU-{i}", "quantity": i % 3 + 1, "unit_price_cents": 1250 + i} for i in range(10)],
    }
)

# (name, method, path, body): the load.
WORKLOADS = [
    ("health", "GET", "/health", None),
    ("user", "GET", "/api/users/42", None),
    ("page", "GET", "/api/users?role=member&limit=20&offset=40", None),
    ("order", "POST", "/api/orders", ORDER),
]

# What every server must answer the same.
CHECKS = [w[1:] for w in WORKLOADS] + [
    ("GET", "/api/users?limit=3", None),
    ("GET", "/api/users?role=nobody", None),
    ("GET", "/api/users/0", None),
    ("GET", "/api/users/1001", None),
    ("POST", "/api/orders", '{"customer_id": 1, "items": []}'),
    ("POST", "/api/orders", '{"customer_id": 1, "items": [{"sku": "A", "quantity": 0, "unit_price_cents": 5}]}'),
]


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def build(work):
    """{name: command that starts the server, given its port last}"""
    ayu = work / "ayu-server"
    subprocess.run(
        ["cargo", "run", "--release", "--quiet", "--", "build", str(HERE / "main.ayu"), "--exe", "--release", "-o", str(ayu)],
        cwd=ROOT,
        check=True,
    )
    servers = {"ayu": [str(ayu)]}
    if shutil.which("go"):
        go = work / "go-server"
        subprocess.run(["go", "build", "-o", str(go), "."], cwd=HERE / "go", check=True)
        servers["go"] = [str(go)]
    else:
        print("go is not installed: left out", file=sys.stderr)
    target = work / "cargo"
    subprocess.run(
        ["cargo", "build", "--release", "--quiet", "--locked"],
        cwd=HERE / "rust",
        env={**os.environ, "CARGO_TARGET_DIR": str(target)},
        check=True,
    )
    servers["rust"] = [str(target / "release" / "ayu-bench-server")]
    return servers


def ask(port, method, path, body):
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}{path}",
        method=method,
        data=body.encode() if body else None,
        headers={"Authorization": AUTH, "Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=5) as res:
            return res.status, res.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


class Server:
    def __init__(self, cmd, cores):
        self.port = free_port()
        env = {**os.environ, "AYU_WORKERS": str(cores), "GOMAXPROCS": str(cores), "TOKIO_WORKER_THREADS": str(cores)}
        self.proc = subprocess.Popen(cmd + [str(self.port)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            try:
                ask(self.port, "GET", "/health", None)
                break
            except OSError:
                time.sleep(0.05)
        else:
            sys.exit(f"{cmd[0]} did not start")
        self.peak = 0
        self.sampling = False

    def rss_kb(self):
        out = subprocess.run(["ps", "-o", "rss=", "-p", str(self.proc.pid)], capture_output=True, text=True).stdout
        return int(out.strip() or 0)

    def sample(self):
        while self.sampling:
            self.peak = max(self.peak, self.rss_kb())
            time.sleep(0.05)

    def stop(self):
        self.proc.terminate()
        try:
            self.proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def load(port, method, path, body, seconds, connections):
    cmd = ["oha", "--no-tui", "--output-format", "json", "-z", f"{seconds}s", "-c", str(connections)]
    cmd += ["-m", method, "-H", f"Authorization: {AUTH}"]
    if body:
        cmd += ["-H", "Content-Type: application/json", "-d", body]
    out = json.loads(subprocess.run(cmd + [f"http://127.0.0.1:{port}{path}"], capture_output=True, text=True, check=True).stdout)
    codes = out["statusCodeDistribution"]
    # What was in flight when the time was up is cut, and counted as an error.
    errors = {k: v for k, v in out["errorDistribution"].items() if k != "aborted due to deadline"}
    if errors or len(codes) != 1:
        sys.exit(f"{path}: errors {errors}, statuses {codes}")
    p = out["latencyPercentiles"]
    return out["summary"]["requestsPerSec"], p["p50"] * 1000, p["p99"] * 1000


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seconds", type=int, default=10)
    ap.add_argument("--connections", type=int, default=64)
    ap.add_argument("--cores", type=int, default=4)
    args = ap.parse_args()
    if not shutil.which("oha"):
        sys.exit("oha is not installed (https://github.com/hatoo/oha)")
    with tempfile.TemporaryDirectory() as tmp:
        servers = build(pathlib.Path(tmp))
        # Each server answers every check as Ayu's does.
        answers = {}
        for name, cmd in servers.items():
            print(f"checking {name}", file=sys.stderr)
            s = Server(cmd, args.cores)
            try:
                answers[name] = [ask(s.port, *c) for c in CHECKS]
            finally:
                s.stop()
        failed = False
        for name, got in answers.items():
            for check, mine, ayus in zip(CHECKS, got, answers["ayu"]):
                if mine != ayus:
                    print(f"{name} {check[0]} {check[1]}: {mine}, Ayu {ayus}", file=sys.stderr)
                    failed = True
        if failed:
            sys.exit(1)
        rows = {}
        for name, cmd in servers.items():
            s = Server(cmd, args.cores)
            try:
                s.sampling = True
                sampler = threading.Thread(target=s.sample)
                sampler.start()
                for w in WORKLOADS:
                    print(f"{name}: {w[0]}", file=sys.stderr)
                    rows[(w[0], name)] = load(s.port, *w[1:], args.seconds, args.connections)
                s.sampling = False
                sampler.join()
                rows[("memory", name)] = s.peak
            finally:
                s.stop()
    names = list(servers)
    print(f"{args.cores} cores, {args.connections} connections, {args.seconds} s a workload:\n")
    print("| workload | " + " | ".join(names) + " |")
    print("| --- |" + " ---: |" * len(names))
    for w in WORKLOADS:
        cells = []
        for name in names:
            rps, p50, p99 = rows[(w[0], name)]
            cells.append(f"{rps / 1000:.1f}k/s, p50 {p50:.2f} ms, p99 {p99:.2f} ms")
        print(f"| `{w[0]}` | " + " | ".join(cells) + " |")
    print("| most memory | " + " | ".join(f"{rows[('memory', n)] / 1024:.0f} MB" for n in names) + " |")


if __name__ == "__main__":
    main()
