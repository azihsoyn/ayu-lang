// node bench.mjs <base url> <impl>... : each operation of js-framework-benchmark,
// timed in the page from the click to the layout after it, the median of N runs.
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [base, ...impls] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 10);
const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const prof = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "bench-"));
const port = 9400 + Math.floor(Math.random() * 400);
const proc = spawn(chrome, ["--headless=new", "--disable-extensions", `--remote-debugging-port=${port}`, `--user-data-dir=${prof}`, "--no-first-run", "about:blank"], { stdio: "ignore" });
let targets;
for (let i = 0; i < 50; i++) {
  try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch { await new Promise(r => setTimeout(r, 200)); }
}
const ws = new WebSocket(targets.find(t => t.type === "page").webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener("open", r));
let id = 0; const waits = new Map();
ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.id && waits.has(m.id)) { waits.get(m.id)(m); waits.delete(m.id); } });
const send = (method, params = {}) => new Promise(r => { const i = ++id; waits.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expr) => { const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails)); return r.result?.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1200, height: 900, deviceScaleFactor: 1, mobile: false });
const click = (sel) => `document.querySelector(${JSON.stringify(sel)}).click()`;
const ops = [
  ["create 1,000 rows", [], "#run"],
  ["replace 1,000 rows", ["#run"], "#run"],
  ["update every 10th row", ["#run"], "#update"],
  ["select a row", ["#run"], "tbody tr:nth-child(2) td:nth-child(2) a"],
  ["swap rows", ["#run"], "#swaprows"],
  ["remove a row", ["#run"], "tbody tr:nth-child(4) td:nth-child(3) a"],
  ["create 10,000 rows", [], "#runlots"],
  ["append 1,000 rows", ["#run"], "#add"],
  ["clear 1,000 rows", ["#run"], "#clear"],
];
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };
const results = {};
for (const impl of impls) {
  results[impl] = {};
  for (const [name, setup, act] of ops) {
    const times = [];
    for (let run = 0; run < RUNS; run++) {
      const token = `t${Math.random()}`.slice(2);
      await send("Page.navigate", { url: `${base}/${impl}/index.html?r=${run}${Math.random()}&k=${token}` });
      for (let i = 0; i < 100; i++) { if (await ev(`location.search.includes("${token}") && document.readyState === "complete" && !!document.querySelector("#run")`).catch(() => false)) break; await sleep(50); }
      for (const s of setup) { await ev(click(s)); await sleep(50); }
      await sleep(100);
      const t = await ev(process.env.PAINT
        ? `new Promise((done) => { const t0 = performance.now(); ${click(act)}; requestAnimationFrame(() => setTimeout(() => done(performance.now() - t0))); })`
        : `(async () => { const t0 = performance.now(); ${click(act)}; await Promise.resolve(); document.body.offsetHeight; return performance.now() - t0; })()`);
      times.push(t);
    }
    results[impl][name] = median(times);
  }
}
const names = ops.map(o => o[0]);
console.log(["operation", ...impls, ...impls.slice(1).map(i => `${i}/${impls[0]}`)].join("\t"));
for (const n of names) {
  const row = impls.map(i => results[i][n].toFixed(1));
  const ratios = impls.slice(1).map(i => (results[i][n] / results[impls[0]][n]).toFixed(2));
  console.log([n, ...row, ...ratios].join("\t"));
}
const geo = impls.slice(1).map(i => Math.exp(names.reduce((s, n) => s + Math.log(results[i][n] / results[impls[0]][n]), 0) / names.length).toFixed(2));
console.log(["geometric mean of the ratios", ...impls.map(() => ""), ...geo].join("\t"));
proc.kill();
process.exit(0);
