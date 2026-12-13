// node prof.mjs <base url> <impl>... : for each operation, the median time of the
// click's script and of the layout after it; with PROFILE=impl, where that
// implementation's script time goes (CPU profile, self time by kind).
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [base, ...impls] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 9);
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
await send("Profiler.enable");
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
const kinds = {};
const kindOf = (f) => {
  const u = f.url || "";
  if (process.env.COARSE) {
    if (u.startsWith("wasm://")) return "wasm";
    if (u.endsWith("ayu.js")) return "ayu.js";
    if (u === "" && f.functionName && !f.functionName.startsWith("(")) return "DOM (native)";
    if (f.functionName.startsWith("(")) return f.functionName;
    if (process.env.DUMP && !u && !f.functionName) { globalThis.dumped ??= 0; if (globalThis.dumped++ < 3) console.error(JSON.stringify(f)); }
    return `other ${u.slice(-30)}`;
  }
  if (u.startsWith("wasm://") || /wasm-function/.test(f.functionName)) return "wasm";
  if (u.endsWith("ayu.js")) return `ayu.js:${f.functionName || "(anon)"}`;
  if (u === "" && f.functionName && !f.functionName.startsWith("(")) return `native:${f.functionName}`;
  if (u.includes("index.html")) return "page js";
  return f.functionName || "(other)";
};
const results = {};
for (const impl of impls) {
  results[impl] = {};
  for (const [name, setup, act] of ops) {
    const script = [], total = [];
    const profiling = process.env.PROFILE === impl;
    for (let run = 0; run < RUNS; run++) {
      const token = `t${Math.random()}`.slice(2);
      await send("Page.navigate", { url: `${base}/${impl}/index.html?r=${run}${Math.random()}&k=${token}` });
      for (let i = 0; i < 100; i++) { if (await ev(`location.search.includes("${token}") && document.readyState === "complete" && !!document.querySelector("#run")`).catch(() => false)) break; await sleep(50); }
      // Warm-up as js-framework-benchmark does: the operation five times first.
      const WARM = Number(process.env.WARM ?? 5);
      for (let w = 0; w < WARM; w++) {
        for (const s of setup) { await ev(click(s)); }
        await ev(click(act));
        await ev(click("#clear"));
      }
      await sleep(50);
      for (const s of setup) { await ev(click(s)); await sleep(50); }
      if (!(await ev(`!!document.querySelector(${JSON.stringify(act)})`))) { console.error("missing", impl, name, act, await ev("document.querySelectorAll('tbody tr').length")); }
      await sleep(100);
      if (profiling) { await send("Profiler.setSamplingInterval", { interval: 25 }); await send("Profiler.start"); }
      const [s, t] = await ev(profiling
        ? `(() => { const t0 = performance.now(); ${click(act)}; return [performance.now() - t0, 0]; })()`
        : `(() => { const t0 = performance.now(); ${click(act)}; const t1 = performance.now(); document.body.offsetHeight; return [t1 - t0, performance.now() - t0]; })()`);
      if (profiling) {
        const { result } = await send("Profiler.stop");
        const p = result.profile;
        const byId = new Map(p.nodes.map(n => [n.id, n]));
        const dt = p.timeDeltas;
        p.samples.forEach((sid, i) => {
          const node = byId.get(sid);
          let k = process.env.FN ? (node.callFrame.functionName || "(" + (node.callFrame.url || "").split("/").pop() + ")") : kindOf(node.callFrame);
          if (process.env.DUMP && k === "other " && globalThis.parents === undefined) { globalThis.parents = 1; let n = node; const chain = []; for (let d = 0; d < 6 && n; d++) { chain.push(n.callFrame.functionName + "@" + (n.callFrame.url||"").slice(-20)); n = p.nodes.find(m => m.children?.includes(n.id)); } console.error(chain.join(" <- ")); }
          (kinds[name] ??= {})[k] = ((kinds[name] ??= {})[k] ?? 0) + (dt[i + 1] ?? 0) / 1000;
        });
      }
      script.push(s); total.push(t);
    }
    results[impl][name] = [median(script), median(total)];
  }
}
console.log(["operation", ...impls.flatMap(i => [`${i} script`, `${i} total`])].join("\t"));
for (const [n] of ops) console.log([n, ...impls.flatMap(i => results[i][n].map(x => x.toFixed(2)))].join("\t"));
if (process.env.PROFILE) {
  for (const [n] of ops) {
    const k = kinds[n] ?? {};
    const all = Object.values(k).reduce((a, b) => a + b, 0);
    const top = Object.entries(k).sort((a, b) => b[1] - a[1]).slice(0, Number(process.env.TOP ?? 8)).map(([x, v]) => `${x} ${(100 * v / all).toFixed(0)}%`);
    console.log(`${n}: ${top.join(", ")}`);
  }
}
proc.kill();
process.exit(0);
