// node orders.mjs <base url> <impl>...: the orders page (orders/orders.ayu),
// fed over HTTP: load 10,000 orders, type a query, filter by status, ship
// orders, and fetch them again a while later (20 changed, 10 more). The
// median time of each step from the event to the layout after the page
// changed: for a fetch, until the page shows what came. Checks that every
// implementation shows the same page after each step.
import { spawn } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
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
// Each step: a click (`#id`), a fetch (`fetch #id`), or typing a query.
// With STEPS=pages, those of the pages in pages (../pages): turning pages,
// with ships, filters and a fetch between them.
const steps = process.env.STEPS === "pages"
  ? ["fetch #load", "#next", "#next", "#next", "#prev", ...Array(5).fill("#ship"), "#s2", "#next", "#next", "an", "#next", "", "#all", "#next", "fetch #refresh", "#next", ...Array(3).fill("#ship"), "#prev"]
  : ["fetch #load", "a", "an", "ang", "an", "a", "", "#s0", "#s1", "#s2", "#s3", "#all", "an", ...Array(5).fill("#ship"), "", "fetch #refresh", ...Array(3).fill("#ship")];
const median = xs => { const s = [...xs].sort((a, b) => a - b); return s[s.length >> 1]; };
const results = {}; const pages = {};
for (const impl of impls) {
  results[impl] = steps.map(() => []);
  for (let k = 0; k < RUNS; k++) {
    await send("Page.navigate", { url: `${base}/${impl}/index.html?t=${Date.now()}` });
    for (let i = 0; i < 400; i++) { if (await ev(`document.readyState === "complete" && !!document.querySelector("#load")`)) break; await sleep(10); }
    await sleep(100);
    // With PROFILE=<file>, a CPU profile of the fetches of the first
    // implementation's last run, with the browser's code cache warm.
    const profiled = process.env.PROFILE && impl === impls[0] && k === RUNS - 1;
    if (profiled) {
      await send("Profiler.enable");
      await send("Profiler.setSamplingInterval", { interval: 50 });
    }
    for (let s = 0; s < steps.length; s++) {
      const fetching = profiled && steps[s].startsWith("fetch ");
      if (fetching) await send("Profiler.start");
      const [total, shown] = await ev(`(async () => {
        const step = ${JSON.stringify(steps[s])};
        const count = document.querySelector("#count");
        const before = count.textContent;
        let t0;
        if (step.startsWith("fetch ")) {
          // Until the page shows what came: the count changes.
          const changed = new Promise((r) => { const o = new MutationObserver(() => { if (count.textContent !== before) { o.disconnect(); r(); } }); o.observe(document.body, { subtree: true, childList: true, characterData: true }); });
          t0 = performance.now();
          document.querySelector(step.slice(6)).click();
          await Promise.race([changed, new Promise((r) => setTimeout(r, 10000))]);
        } else if (step.startsWith("#")) {
          t0 = performance.now();
          document.querySelector(step).click();
        } else {
          const q = document.querySelector("#q");
          q.value = step;
          t0 = performance.now();
          q.dispatchEvent(new Event("input", { bubbles: true }));
        }
        // (After a microtask, where Svelte and React apply what changed.)
        await Promise.resolve();
        document.body.offsetHeight;
        const t2 = performance.now();
        return [t2 - t0, [...document.querySelectorAll("#s0, #s1, #s2, #s3, #count, #list tr:nth-child(-n+3) td, #list tr:last-child td")].map(x => x.textContent).join(",") + "|" + document.querySelectorAll("#list tr").length];
      })()`);
      if (fetching) {
        const { result } = await send("Profiler.stop");
        writeFileSync(`${process.env.PROFILE}.${s}.cpuprofile`, JSON.stringify(result.profile));
      }
      results[impl][s].push(total);
      if (k === 0) (pages[s] ??= {})[impl] = shown;
      await sleep(20);
    }
  }
  console.error(`${impl}: done`);
}
for (const s of Object.keys(pages)) {
  const vs = Object.values(pages[s]);
  if (vs.some(v => v !== vs[0])) console.error(`step ${steps[s]}: pages differ\n${Object.entries(pages[s]).map(([k, v]) => `${k}: ${v.slice(0, 300)}`).join("\n")}`);
}
console.log(["step", ...impls].join("\t"));
for (let s = 0; s < steps.length; s++) console.log([JSON.stringify(steps[s]), ...impls.map(i => median(results[i][s]).toFixed(1))].join("\t"));
// With EACH=1, each run's time of the fetches too, in the order they ran:
// whether a later visit is faster (the browser's cache of compiled code).
if (process.env.EACH) {
  for (let s = 0; s < steps.length; s++) {
    if (steps[s].startsWith("fetch ")) for (const i of impls) console.log([JSON.stringify(steps[s]), i, ...results[i][s].map(t => t.toFixed(1))].join("\t"));
  }
}
proc.kill(); process.exit(0);
