// node phases.mjs <url of an instrumented page>: per operation, the time in
// wasm (dispatch minus host calls), in host calls, applying ops, and counts.
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [page] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 7);
const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const prof = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "bench-"));
const port = 9400 + Math.floor(Math.random() * 400);
const proc = spawn(chrome, ["--headless=new", "--disable-extensions", `--remote-debugging-port=${port}`, `--user-data-dir=${prof}`, "--no-first-run", "about:blank"], { stdio: "ignore" });
let targets;
for (let i = 0; i < 50; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch { await new Promise(r => setTimeout(r, 200)); } }
const ws = new WebSocket(targets.find(t => t.type === "page").webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener("open", r));
let id = 0; const waits = new Map();
ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.id && waits.has(m.id)) { waits.get(m.id)(m); waits.delete(m.id); } });
const send = (method, params = {}) => new Promise(r => { const i = ++id; waits.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expr) => { const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails)); return r.result?.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
await send("Page.enable");
const click = (sel) => `document.querySelector(${JSON.stringify(sel)}).click()`;
const ops = [
  ["create 1,000 rows", [], "#run"], ["replace 1,000 rows", ["#run"], "#run"], ["update every 10th row", ["#run"], "#update"],
  ["select a row", ["#run"], "tbody tr:nth-child(2) td:nth-child(2) a"], ["swap rows", ["#run"], "#swaprows"],
  ["remove a row", ["#run"], "tbody tr:nth-child(4) td:nth-child(3) a"], ["create 10,000 rows", [], "#runlots"],
  ["append 1,000 rows", ["#run"], "#add"], ["clear 1,000 rows", ["#run"], "#clear"],
];
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };
console.log("operation\tscript\twasm\thost calls\tof which rows\t#calls\t#strings");
for (const [name, setup, act] of ops) {
  const rows = [];
  for (let run = 0; run < RUNS; run++) {
    const token = `t${Math.random()}`.slice(2);
    await send("Page.navigate", { url: `${page}?r=${run}${Math.random()}&k=${token}` });
    for (let i = 0; i < 100; i++) { if (await ev(`location.search.includes("${token}") && document.readyState === "complete" && !!document.querySelector("#run")`).catch(() => false)) break; await sleep(50); }
    for (const s of setup) { await ev(click(s)); await sleep(50); }
    await sleep(100);
    rows.push(await ev(`(() => { for (const k in __t) __t[k] = 0; const t0 = performance.now(); ${click(act)}; const s = performance.now() - t0; return [s, __t.dispatch - __t.host, __t.host, __t.row, __t.calls, __t.strs]; })()`));
  }
  const col = (i) => median(rows.map(r => r[i]));
  console.log([name, ...[0, 1, 2, 3].map(i => col(i).toFixed(2)), col(4), col(5)].join("\t"));
}
proc.kill();
process.exit(0);
