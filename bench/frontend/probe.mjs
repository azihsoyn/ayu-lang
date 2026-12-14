import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [url, ...exprs] = process.argv.slice(2);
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
await send("Page.enable"); await send("Runtime.enable");
ws.addEventListener("message", e => { const m = JSON.parse(e.data); if (m.method === "Runtime.exceptionThrown") console.log("EXC", JSON.stringify(m.params.exceptionDetails).slice(0, 300)); if (m.method === "Runtime.consoleAPICalled") console.log("LOG", JSON.stringify(m.params.args).slice(0, 200)); });
await send("Page.navigate", { url });
await new Promise(r => setTimeout(r, 1500));
for (const x of exprs) { const r = await send("Runtime.evaluate", { expression: x, awaitPromise: true, returnByValue: true }); console.log(x.slice(0, 60), "=>", JSON.stringify(r.result?.result?.value ?? r.result?.exceptionDetails?.text)); await new Promise(r => setTimeout(r, 300)); }
proc.kill(); process.exit(0);
