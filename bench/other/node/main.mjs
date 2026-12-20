// The json benchmarks in JavaScript, with JSON.parse and JSON.stringify: the
// same orders and results as ../../programs/json_read.ayu and
// json_write.ayu, and the files of ../../data read and counted as
// ../../programs/json_value.ayu does (a file not fetched is left out).
// Prints `name result ms` for each, the median of the runs.
//
//	node main.mjs [--runs N] [name...]
import { readFileSync } from "node:fs";

const words = ["pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "table", "chair", "house", "desk", "car", "pony", "cookie", "burger", "pizza", "mouse"];

function orders(n) {
  const out = [];
  let x = 42;
  for (let i = 0; i < n; i++) {
    // (x * 1103515245 + 12345) % 2^31, exactly: its low 31 bits.
    x = (Math.imul(x, 1103515245) + 12345) & 0x7fffffff;
    out.push({ id: i, customer: words[x % 30] + " " + words[Math.floor(x / 30) % 30], status: x % 4, amount: 100 + (x % 99900), day: x % 365 });
  }
  return out;
}

function json_read() {
  const text = JSON.stringify(orders(10000));
  let total = 0;
  for (let r = 0; r < 10; r++) {
    for (const o of JSON.parse(text)) {
      total += o.amount + o.day + o.customer.length;
    }
  }
  return total;
}

function json_write() {
  const all = orders(10000);
  let total = 0;
  for (let r = 0; r < 10; r++) {
    total += JSON.stringify(all).length;
  }
  return total;
}

// The tree walked, and the lengths added up as JavaScript has them.
function count(v) {
  if (typeof v === "string") return 1 + v.length;
  if (Array.isArray(v)) {
    let n = 1;
    for (const x of v) n += count(x);
    return n;
  }
  if (v !== null && typeof v === "object") {
    let n = 1;
    for (const k in v) n += k.length + count(v[k]);
    return n;
  }
  return 1;
}

// The same in bytes of UTF-8, as the other languages count. Asking each
// string for its bytes took up to half of a run, so this only checks the
// result, once and outside the time.
function countBytes(v) {
  if (typeof v === "string") return 1 + Buffer.byteLength(v, "utf8");
  if (Array.isArray(v)) return v.reduce((n, x) => n + countBytes(x), 1);
  if (v !== null && typeof v === "object") {
    return Object.entries(v).reduce((n, [k, x]) => n + Buffer.byteLength(k, "utf8") + countBytes(x), 1);
  }
  return 1;
}

const rounds = (text) => Math.floor(20000000 / Buffer.byteLength(text, "utf8")) + 1;

function json_value(text, n) {
  let total = 0;
  for (let r = 0; r < n; r++) total += count(JSON.parse(text));
  return total;
}

const benches = { json_read, json_write };
// What the other languages' result is, where it is not what `benches` returns.
const results = {};
const files = {
  json_twitter: "twitter.json",
  json_citm: "citm_catalog.json",
  json_canada: "canada.json",
  json_github: "github_events.json",
  json_gsoc: "gsoc-2018.json",
  json_marine: "marine_ik.json",
  json_instruments: "instruments.json",
  json_random: "random.json",
  json_fhir: "synthea_fhir.json",
  json_gosource: "golang_source.json",
  json_unicode: "string_unicode.json",
};
for (const [name, file] of Object.entries(files)) {
  let text;
  try {
    text = readFileSync(new URL(`../../data/${file}`, import.meta.url), "utf8");
  } catch {
    continue;
  }
  const n = rounds(text);
  benches[name] = () => json_value(text, n);
  results[name] = () => n * countBytes(JSON.parse(text));
}
let runs = 5;
const only = [];
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--runs" && i + 1 < args.length) runs = Number(args[++i]);
  else only.push(args[i]);
}
for (const [name, run] of Object.entries(benches)) {
  if (only.length > 0 && !only.includes(name)) continue;
  const times = [];
  let result = 0;
  for (let i = 0; i < Math.max(runs, 1); i++) {
    const start = process.hrtime.bigint();
    result = run();
    times.push(Number(process.hrtime.bigint() - start) / 1e6);
  }
  if (results[name]) result = results[name]();
  times.sort((a, b) => a - b);
  console.log(`${name} ${result} ${times[Math.floor(times.length / 2)].toFixed(3)}`);
}
