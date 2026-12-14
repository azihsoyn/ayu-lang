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
const word = "angry";
// Each step: typing a query, or a click (`#edit`, `#add`), with the query "an".
const steps = [...[...word].map((_, i) => word.slice(0, i + 1)), ...[...word].map((_, i) => word.slice(0, word.length - 1 - i)), "an", ...Array(5).fill("#edit"), ...Array(5).fill("#add")];
const loads = {};
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[s.length >> 1]; };
const results = {}; const pages = {};
for (const impl of impls) {
  results[impl] = steps.map(() => ({ script: [], total: [] }));
  for (let k = 0; k < RUNS; k++) {
    await send("Page.navigate", { url: `${base}/${impl}/index.html?t=${Date.now()}` });
    for (let i = 0; i < 400; i++) { if (await ev(`document.readyState === "complete" && !!document.querySelector("#load")`)) break; await sleep(10); }
    await sleep(100);
    // (After a microtask, where Svelte applies what changed, as for the other steps.)
    const loadMs = await ev(`(async () => { const t = performance.now(); document.querySelector("#load").click(); await Promise.resolve(); document.body.offsetHeight; return performance.now() - t; })()`);
    (loads[impl] ??= []).push(loadMs);
    if (k === RUNS - 1) console.error(`${impl}: load ${median(loads[impl]).toFixed(1)} ms (median of ${RUNS}; ${Math.min(...loads[impl]).toFixed(1)}-${Math.max(...loads[impl]).toFixed(1)})`);
    await sleep(50);
    for (let s = 0; s < steps.length; s++) {
      const [script, total, shown] = await ev(`(async () => {
        const step = ${JSON.stringify(steps[s])};
        const q = document.querySelector("#q");
        let t0, t1;
        if (step.startsWith("#")) {
          const b = document.querySelector(step);
          t0 = performance.now(); b.click(); t1 = performance.now();
        } else {
          q.value = step;
          t0 = performance.now();
          q.dispatchEvent(new Event("input", { bubbles: true }));
          t1 = performance.now();
        }
        await Promise.resolve();
        t1 = performance.now();
        document.body.offsetHeight;
        const t2 = performance.now();
        return [t1 - t0, t2 - t0, document.querySelector("#count").textContent + "|" + [...document.querySelectorAll("#totals td, #top tr:nth-child(-n+3) td, #top tr:last-child td")].map(x => x.textContent).join(",") + "|" + document.querySelectorAll("#top tr").length];
      })()`);
      results[impl][s].script.push(script); results[impl][s].total.push(total);
      if (k === 0) (pages[s] ??= {})[impl] = shown;
      await sleep(20);
    }
  }
}
for (const s of Object.keys(pages)) {
  const vs = Object.values(pages[s]);
  if (vs.some(v => v !== vs[0])) console.error(`step ${steps[s]}: pages differ\n${Object.entries(pages[s]).map(([k, v]) => `${k}: ${v.slice(0, 300)}`).join("\n")}`);
}
console.log(["query", ...impls.flatMap(i => [`${i} script`, `${i} total`])].join("\t"));
for (let s = 0; s < steps.length; s++) console.log([JSON.stringify(steps[s]), ...impls.flatMap(i => [median(results[i][s].script).toFixed(1), median(results[i][s].total).toFixed(1)])].join("\t"));
proc.kill(); process.exit(0);
