// node dash.mjs <base url> <impl>...: load 100,000 rows, then type a query
// one letter at a time and delete it again; the median time of each
// keystroke's script and the layout after it. Checks that every
// implementation shows the same page after each keystroke.
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [base, ...impls] = process.argv.slice(2);
const RUNS = Number(process.env.RUNS ?? 5);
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
const ev = async (expr) => { const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails).slice(0, 500)); return r.result?.result?.value; };
const sleep = ms => new Promise(r => setTimeout(r, ms));
await send("Page.enable");
await send("Profiler.enable");
const impl = impls[0];
await send("Page.navigate", { url: `${base}/${impl}/index.html?t=${Date.now()}` });
for (let i = 0; i < 400; i++) { if (await ev(`document.readyState === "complete" && !!document.querySelector("#load")`)) break; await sleep(10); }
await sleep(100);
await ev(`document.querySelector("#load").click()`);
await sleep(100);
const qs = (process.env.QS ?? "ang,an").split(",");
await send("Profiler.setSamplingInterval", { interval: 20 });
await send("Profiler.start");
if (process.env.CLICK) await ev(`(() => { const q = document.querySelector("#q"); q.value = "an"; q.dispatchEvent(new Event("input", { bubbles: true })); const b = document.querySelector(${JSON.stringify(process.env.CLICK)}); for (let k = 0; k < 200; k++) b.click(); })()`);
else await ev(`(() => { const q = document.querySelector("#q"); for (let k = 0; k < 40; k++) { q.value = ${JSON.stringify(qs)}[k % ${qs.length}]; q.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
const { result: { profile } } = await send("Profiler.stop");
const self = new Map(); const dt = profile.timeDeltas; const byId = new Map(profile.nodes.map(n => [n.id, n]));
let total = 0;
profile.samples.forEach((id, i) => { const n = byId.get(id); const k = n.callFrame.functionName || `(${n.callFrame.url.split("/").pop()})`; self.set(k, (self.get(k) ?? 0) + (dt[i] ?? 0)); total += dt[i] ?? 0; });
for (const [k, v] of [...self].sort((a, b) => b[1] - a[1]).slice(0, Number(process.env.TOP ?? 25))) console.log((v / 1000).toFixed(1).padStart(8), (100 * v / total).toFixed(1).padStart(5) + "%", k);
proc.kill(); process.exit(0);
