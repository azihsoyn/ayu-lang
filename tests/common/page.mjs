// A stand-in for the DOM, the window and the server, which answers when the
// test says so (tests/web_run.rs, tests/web_effects.rs).
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
class Node_ {
  constructor(tag, text) { this.tag = tag; this.data = text; this.childNodes = []; this.parentNode = null; this.listeners = {}; this.attrs = {}; }
  appendChild(c) { return this.insertBefore(c, null); }
  insertBefore(c, ref) {
    if (c.parentNode) c.parentNode.removeChild(c);
    const i = ref ? this.childNodes.indexOf(ref) : this.childNodes.length;
    this.childNodes.splice(i, 0, c);
    c.parentNode = this;
    return c;
  }
  removeChild(c) { this.childNodes.splice(this.childNodes.indexOf(c), 1); c.parentNode = null; return c; }
  replaceChild(c, old) { this.insertBefore(c, old); return this.removeChild(old); }
  replaceWith(c) { this.parentNode.replaceChild(c, this); }
  set textContent(t) { for (const c of [...this.childNodes]) this.removeChild(c); if (t) this.appendChild(new Node_(undefined, t)); }
  get localName() { return this.tag; }
  get tagName() { return this.tag?.toUpperCase(); }
  get firstChild() { return this.childNodes[0] ?? null; }
  get nextSibling() { const s = this.parentNode?.childNodes; return s ? s[s.indexOf(this) + 1] ?? null : null; }
  cloneNode(deep) {
    const c = new Node_(this.tag, this.data);
    c.attrs = { ...this.attrs };
    if (deep) for (const k of this.childNodes) c.appendChild(k.cloneNode(true));
    return c;
  }
  setAttribute(name, value) { this.attrs[name] = value; }
  removeAttribute(name) { delete this.attrs[name]; }
  addEventListener(kind, f) { (this.listeners[kind] ??= []).push(f); }
  fire(kind) {
    const e = { type: kind, target: this, preventDefault() {} };
    for (let n = this; n; n = n.parentNode) for (const f of n.listeners[kind] ?? []) f(e);
  }
}
globalThis.document = {
  createElement: (tag) => new Node_(tag),
  createElementNS: (_, tag) => new Node_(tag),
  createTextNode: (text) => new Node_(undefined, text),
  addEventListener: (kind, f) => { (heard[kind] ??= []).push(f); },
  removeEventListener: (kind, f) => { heard[kind] = heard[kind].filter((g) => g !== f); },
};
// What the page listens to on the document and the window, by its kind.
const heard = {};
// What the page had the browser do, in order.
const did = [];
globalThis.window = {
  location: { href: "http://localhost/", origin: "http://localhost" },
  history: {
    pushState(_, __, path) { did.push(`push ${path}`); window.location.href = "http://localhost" + path; },
    replaceState(_, __, path) { did.push(`replace ${path}`); window.location.href = "http://localhost" + path; },
  },
  addEventListener: (kind, f) => { (heard[kind] ??= []).push(f); },
  removeEventListener: (kind, f) => { heard[kind] = heard[kind].filter((g) => g !== f); },
  innerWidth: 800,
  innerHeight: 600,
};
// The connections to the server's events, open or closed.
const sources = [];
globalThis.EventSource = class {
  constructor(url) { this.url = url; this.open = true; sources.push(this); }
  close() { this.open = false; }
};
const press = (key) => { for (const f of heard.keydown ?? []) f({ key }); };
const resize = (w, h) => {
  window.innerWidth = w;
  window.innerHeight = h;
  for (const f of heard.resize ?? []) f({});
};
const back = (path) => {
  window.location.href = "http://localhost" + path;
  for (const f of heard.popstate ?? []) f({});
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const asked = [];
const fetch = (url, init) => {
  const body = init.body === undefined ? "" : typeof init.body === "string" ? init.body : new TextDecoder().decode(init.body);
  const r = { what: `${init.method} ${url} ${body}`.trim(), init };
  asked.push(r);
  return new Promise((resolve, reject) => {
    r.answer = (status, text, headers = { "content-type": "application/json" }) => resolve(new Response(text, { status, headers }));
    r.fail = () => reject(new TypeError("Failed to fetch"));
    init.signal?.addEventListener("abort", () => reject(new Error("aborted")));
  });
};
const text = (n) => n.tag === undefined ? n.data : n.childNodes.map(text).join("").replace(/ +/g, " ");
const byId = (n, id) => n.attrs?.id === id ? n : n.childNodes.map((c) => byId(c, id)).find((x) => x);
const type = (id, s) => { const i = byId(root, id); i.value = s; i.fire("input"); };
const click = (id) => byId(root, id).fire("click");
const root = new Node_("main");
const failures = [];
await start(readFileSync(new URL("./app.wasm", import.meta.url)), root, { fetch, onEmit: (x) => did.push(JSON.stringify(x)), onFailure: (e) => failures.push(String(e)) });
const paras = () => { const all = []; const go = (n) => { if (n.tag === "p") all.push(text(n)); n.childNodes.forEach(go); }; go(root); return all.join(" | "); };
const say = (what) => console.log(`${what}: ${paras()}`);
const slot = (id) => JSON.stringify({ id, url: `https://store.example/${id}?sig=x` });
await wait(5);
