import { createSignal, createMemo, For } from "solid-js";
import { render } from "solid-js/web";
import { label, byDay, fetchOrders } from "../data.js";
function App() {
  const [orders, setOrders] = createSignal([]);
  const [query, setQuery] = createSignal("");
  const [status, setStatus] = createSignal(-1);
  const [offset, setOffset] = createSignal(0);
  let ships = 0;
  const load = async (v) => { const o = await fetchOrders(v); ships = 0; setOrders(o); };
  const hits = createMemo(() => { const q = query(), s = status(); return orders().filter((o) => (s < 0 || o.status === s) && o.customer.includes(q)); });
  const per = createMemo(() => { const c = [0, 0, 0, 0]; for (const o of orders()) c[o.status]++; return c; });
  const total = createMemo(() => hits().reduce((a, o) => a + o.amount, 0));
  const sorted = createMemo(() => [...hits()].sort(byDay));
  const latest = createMemo(() => sorted().slice(offset(), offset() + 50));
  const ship = () => {
    const r = orders(); if (!r.length) return;
    const i = (ships * 7919) % r.length; ships++;
    const a = r.slice(); a[i] = { ...r[i], status: 2 }; setOrders(a);
  };
  return <div>
    <button id="load" onClick={() => load(1)}>Load orders</button>
    <button id="refresh" onClick={() => load(2)}>Refresh</button>
    <input id="q" onInput={(e) => { setQuery(e.target.value); setOffset(0); }} />
    <button id="all" onClick={() => { setStatus(-1); setOffset(0); }}>All</button>
    <button id="s0" onClick={() => { setStatus(0); setOffset(0); }}>New {per()[0]}</button>
    <button id="s1" onClick={() => { setStatus(1); setOffset(0); }}>Paid {per()[1]}</button>
    <button id="s2" onClick={() => { setStatus(2); setOffset(0); }}>Shipped {per()[2]}</button>
    <button id="s3" onClick={() => { setStatus(3); setOffset(0); }}>Cancelled {per()[3]}</button>
    <button id="ship" onClick={ship}>Ship an order</button>
    <button id="prev" onClick={() => setOffset(Math.max(0, offset() - 50))}>Previous</button>
    <button id="next" onClick={() => setOffset(offset() + 50)}>Next</button>
    <p id="count">{hits().length} orders, {total()} in all</p>
    <table id="list"><tbody>
      <For each={latest()}>{(o) => <tr><td>{o.id}</td><td>{o.customer}</td><td>{label(o.status)}</td><td>{o.amount}</td><td>{o.day}</td></tr>}</For>
    </tbody></table>
  </div>;
}
render(App, document.getElementById("app"));
