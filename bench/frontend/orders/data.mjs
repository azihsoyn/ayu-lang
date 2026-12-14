// node data.mjs <dir> [count]: writes the orders the `orders` pages fetch,
// `orders-1.json`, and `orders-2.json`, the same a while later: 20 of them
// with another status and 10 more at the end.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const [dir, n = "10000"] = process.argv.slice(2);
const count = Number(n);
const words = ["pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "table", "chair", "house", "desk", "car", "pony", "cookie", "burger", "pizza", "mouse"];
let s = 42;
const pick = (k) => { s = (Math.imul(s, 1103515245) + 12345) & 0x7fffffff; return Math.floor(s / 65536) % k; };
const order = (id) => ({ id, customer: words[pick(words.length)] + " " + words[pick(words.length)], status: pick(4), amount: 100 + pick(99900), day: pick(365) });
const first = Array.from({ length: count }, (_, id) => order(id));
const second = first.map((o) => ({ ...o }));
for (let k = 0; k < 20; k++) { const i = pick(count); second[i].status = (second[i].status + 1) % 4; }
for (let k = 0; k < 10; k++) second.push(order(count + k));
mkdirSync(dir, { recursive: true });
writeFileSync(join(dir, "orders-1.json"), JSON.stringify(first));
writeFileSync(join(dir, "orders-2.json"), JSON.stringify(second));
