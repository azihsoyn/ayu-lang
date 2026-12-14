// node trace.mjs <base> <impl> <setup selector|-> <act selector>: one run, Chrome's trace of the
// click, the time by event (self time of top-level renderer main-thread events).
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [base, impl, setupSel, act] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 5);
const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const prof = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "bench-"));
const port = 9400 + Math.floor(Math.random() * 400);
const proc = spawn(chrome, ["--headless=new", "--disable-extensions", `--remote-debugging-port=${port}`, `--user-data-dir=${prof}`, "--no-first-run", "about:blank"], { stdio: "ignore" });
let targets;
for (let i = 0; i < 50; i++) { try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch { await new Promise(r => setTimeout(r, 200)); } }
const ws = new WebSocket(targets.find(t => t.type === "page").webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener("open", r));
let id = 0; const waits = new Map(); let events = []; let done = null;
ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.id && waits.has(m.id)) { waits.get(m.id)(m); waits.delete(m.id); } if (m.method === "Tracing.dataCollected") events.push(...m.params.value); if (m.method === "Tracing.tracingComplete") done?.(); });
const send = (method, params = {}) => new Promise(r => { const i = ++id; waits.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expr) => { const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); return r.result?.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
await send("Page.enable");
const totals = {};
for (let run = 0; run < RUNS; run++) {
  const token = `t${Math.random()}`.slice(2);
  await send("Page.navigate", { url: `${base}/${impl}/index.html?k=${token}` });
  for (let i = 0; i < 100; i++) { if (await ev(`location.search.includes("${token}") && document.readyState === "complete" && !!document.querySelector("#run")`)) break; await sleep(50); }
  if (setupSel !== "-") { await ev(`document.querySelector(${JSON.stringify(setupSel)}).click()`); await sleep(100); }
  await sleep(200);
  events = [];
  await send("Tracing.start", { traceConfig: { includedCategories: ["devtools.timeline", "v8", "blink", "disabled-by-default-devtools.timeline"] }, transferMode: "ReportEvents" });
  await sleep(100);
  await ev(`(() => { window.__mark = performance.now(); document.querySelector(${JSON.stringify(act)}).click(); document.body.offsetHeight; })()`);
  await sleep(100);
  const fin = new Promise(r => done = r);
  await send("Tracing.end");
  await fin;
  // The main thread of the page's renderer: the thread with the most "Layout" events.
  const byThread = {};
  for (const e of events) if (e.name === "Layout") byThread[`${e.pid}:${e.tid}`] = (byThread[`${e.pid}:${e.tid}`] ?? 0) + 1;
  const main = Object.entries(byThread).sort((a, b) => b[1] - a[1])[0]?.[0];
  const names = ["Layout", "UpdateLayoutTree", "MinorGC", "MajorGC", "V8.GC_SCAVENGER", "V8.GCScavenger", "MinorMS", "PrePaint", "Paint", "FunctionCall", "EventDispatch", "ParseHTML", "v8.compile", "wasm.CompileLazy"];
  for (const e of events) {
    if (`${e.pid}:${e.tid}` !== main || e.ph !== "X") continue;
    if (names.includes(e.name) || /GC/.test(e.name)) totals[e.name] = (totals[e.name] ?? []).concat([e.dur / 1000]);
  }
}
const sum = xs => xs.reduce((a, b) => a + b, 0);
for (const [k, v] of Object.entries(totals).sort((a, b) => sum(b[1]) - sum(a[1]))) console.log(`${k}\t${(sum(v) / RUNS).toFixed(2)} ms per run\t(${v.length} events)`);
proc.kill(); process.exit(0);
