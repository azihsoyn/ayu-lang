// The json benchmarks in JavaScript, with JSON.parse and JSON.stringify: the
// same orders and results as ../../programs/json_read.ayu and
// json_write.ayu. Prints `name result ms` for each, the median of the runs.
//
//	node main.mjs [--runs N] [name...]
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

const benches = { json_read, json_write };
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
  times.sort((a, b) => a - b);
  console.log(`${name} ${result} ${times[Math.floor(times.length / 2)].toFixed(3)}`);
}
