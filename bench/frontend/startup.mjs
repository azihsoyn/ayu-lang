// node startup.mjs <base url> <impl>... : what js-framework-benchmark's
// startup and memory tables measure, roughly: bytes sent (compressed), time
// from navigation to the page drawn and its buttons working, JS heap and
// Wasm memory after load, after 1,000 rows, and after creating and clearing
// 1,000 rows five times.
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [base, ...impls] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 7);
const chrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const prof = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "bench-"));
const port = 9400 + Math.floor(Math.random() * 400);
const proc = spawn(chrome, ["--headless=new", "--disable-extensions", `--remote-debugging-port=${port}`, `--user-data-dir=${prof}`, "--no-first-run", "--js-flags=--expose-gc", "about:blank"], { stdio: "ignore" });
let targets;
for (let i = 0; i < 50; i++) {
  try { targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json(); break; } catch { await new Promise(r => setTimeout(r, 200)); }
}
const ws = new WebSocket(targets.find(t => t.type === "page").webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener("open", r));
let id = 0; const waits = new Map(); const events = [];
ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.id && waits.has(m.id)) { waits.get(m.id)(m); waits.delete(m.id); } else if (m.method) events.push(m); });
const send = (method, params = {}) => new Promise(r => { const i = ++id; waits.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
const ev = async (expr) => { const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); return r.result?.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
await send("Page.enable"); await send("Network.enable"); await send("Performance.enable");
await send("Network.setCacheDisabled", { cacheDisabled: true });
// Wasm memory: every instance's memory, found as it is made.
await send("Page.addScriptToEvaluateOnNewDocument", { source: `
  window.__mems = [];
  for (const k of ["instantiate", "instantiateStreaming"]) {
    const f = WebAssembly[k];
    WebAssembly[k] = async (...a) => { const r = await f.apply(WebAssembly, a); const i = r.instance ?? r; for (const v of Object.values(i.exports)) if (v instanceof WebAssembly.Memory) __mems.push(v); return r; };
  }
  window.__t0 = performance.timeOrigin;` });
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[s.length >> 1]; };
const heap = async () => {
  await ev("gc(), gc(), 0");
  const m = (await send("Performance.getMetrics")).result.metrics;
  const js = m.find(x => x.name === "JSHeapUsedSize").value;
  const wasm = await ev("__mems.reduce((s, m) => s + m.buffer.byteLength, 0)");
  return [js / 1048576, wasm / 1048576];
};
const rows = [];
for (const impl of impls) {
  const r = { bytes: [], ready: [], js0: [], w0: [], js1: [], w1: [], js5: [], w5: [] };
  for (let k = 0; k < RUNS; k++) {
    events.length = 0;
    const t = Date.now();
    await send("Page.navigate", { url: `${base}/${impl}/index.html?t=${t}${k}` });
    // Ready: the run button works (a click makes rows).
    for (let i = 0; i < 400; i++) { if (await ev(`document.readyState === "complete" && !!document.querySelector("#run")`)) break; await sleep(5); }
    const ready = await ev(`new Promise(res => { const go = () => { document.querySelector("#run").click(); if (document.querySelector("tbody tr")) res(performance.now()); else setTimeout(go, 1); }; go(); })`);
    r.ready.push(ready);
    await ev(`document.querySelector("#clear").click(), 0`); await sleep(50);
    let bytes = 0;
    const urls = new Map();
    for (const e of events) if (e.method === "Network.responseReceived") urls.set(e.params.requestId, e.params.response.url);
    for (const e of events) if (e.method === "Network.loadingFinished") { bytes += e.params.encodedDataLength; if (process.env.URLS && k === 0) console.error(impl, (urls.get(e.params.requestId) ?? "?").replace(/\?.*/, ""), e.params.encodedDataLength); }
    r.bytes.push(bytes / 1024);
    const [j0, w0] = await heap(); r.js0.push(j0); r.w0.push(w0);
    await ev(`document.querySelector("#run").click(), 0`); await sleep(100);
    const [j1, w1] = await heap(); r.js1.push(j1); r.w1.push(w1);
    for (let i = 0; i < 5; i++) { await ev(`document.querySelector("#run").click(), 0`); await sleep(30); await ev(`document.querySelector("#clear").click(), 0`); await sleep(30); }
    const [j5, w5] = await heap(); r.js5.push(j5); r.w5.push(w5);
  }
  rows.push([impl, r]);
}
const f = x => median(x).toFixed(1);
console.log("impl\tsent KB\tready ms\tJS MB load\tWasm MB load\tJS MB 1k rows\tWasm MB 1k\tJS MB 5x\tWasm MB 5x");
for (const [impl, r] of rows) console.log([impl, f(r.bytes), f(r.ready), f(r.js0), f(r.w0), f(r.js1), f(r.w1), f(r.js5), f(r.w5)].join("\t"));
proc.kill();
process.exit(0);
