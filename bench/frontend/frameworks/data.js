const A = ["pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "important", "inexpensive", "cheap", "expensive", "fancy"];
const C = ["red", "yellow", "blue", "green", "pink", "brown", "purple", "brown", "white", "black", "orange"];
const N = ["table", "chair", "house", "bbq", "desk", "car", "pony", "cookie", "sandwich", "burger", "pizza", "mouse", "keyboard"];
let seed = 42, nextId = 1;
const pick = (n) => { seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff; return seed % n; };
export function labels(count) {
  const out = new Array(count);
  for (let i = 0; i < count; i++) out[i] = { id: nextId++, label: A[pick(A.length)] + " " + C[pick(C.length)] + " " + N[pick(N.length)] };
  return out;
}
// The dashboard's rows.
const words = ["pretty", "large", "big", "small", "tall", "short", "long", "handsome", "plain", "quaint", "clean", "elegant", "easy", "angry", "crazy", "helpful", "mushy", "odd", "unsightly", "adorable", "table", "chair", "house", "desk", "car", "pony", "cookie", "burger", "pizza", "mouse"];
const next = (s) => (Math.imul(s, 1103515245) + 12345) & 0x7fffffff;
export function load(count) {
  const rows = new Array(count);
  let s = 42;
  for (let id = 0; id < count; id++) {
    s = next(s); const a = words[s % words.length];
    s = next(s); const b = words[s % words.length];
    s = next(s);
    rows[id] = { id, name: a + " " + b + " " + id, cat: s % 10, value: Math.floor(s / 16) % 10000 };
  }
  return rows;
}
export const byValue = (a, b) => a.value !== b.value ? b.value - a.value : a.id - b.id;
// The orders pages' helpers (see ../orders/orders.ayu).
export const label = (s) => ["new", "paid", "shipped", "cancelled"][s];
export const byDay = (a, b) => (a.day !== b.day ? b.day - a.day : a.id - b.id);
export const fetchOrders = async (v) => (await fetch(`/data/orders-${v}.json`)).json();
