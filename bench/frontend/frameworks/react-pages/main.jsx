import { useState, useMemo } from "react";
import { createRoot } from "react-dom/client";
import { label, byDay, fetchOrders } from "../data.js";
function App() {
  const [orders, setOrders] = useState([]);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState(-1);
  const [ships, setShips] = useState(0);
  const [offset, setOffset] = useState(0);
  const load = async (v) => { const o = await fetchOrders(v); setOrders(o); setShips(0); };
  const hits = useMemo(() => orders.filter((o) => (status < 0 || o.status === status) && o.customer.includes(query)), [orders, query, status]);
  const per = useMemo(() => { const c = [0, 0, 0, 0]; for (const o of orders) c[o.status]++; return c; }, [orders]);
  const total = useMemo(() => hits.reduce((a, o) => a + o.amount, 0), [hits]);
  const sorted = useMemo(() => [...hits].sort(byDay), [hits]);
  const latest = sorted.slice(offset, offset + 50);
  const ship = () => {
    if (!orders.length) return;
    const i = (ships * 7919) % orders.length;
    const a = orders.slice(); a[i] = { ...orders[i], status: 2 };
    setOrders(a); setShips(ships + 1);
  };
  return <div>
    <button id="load" onClick={() => load(1)}>Load orders</button>
    <button id="refresh" onClick={() => load(2)}>Refresh</button>
    <input id="q" onInput={(e) => { setQuery(e.target.value); setOffset(0); }} />
    <button id="all" onClick={() => { setStatus(-1); setOffset(0); }}>All</button>
    <button id="s0" onClick={() => { setStatus(0); setOffset(0); }}>New {per[0]}</button>
    <button id="s1" onClick={() => { setStatus(1); setOffset(0); }}>Paid {per[1]}</button>
    <button id="s2" onClick={() => { setStatus(2); setOffset(0); }}>Shipped {per[2]}</button>
    <button id="s3" onClick={() => { setStatus(3); setOffset(0); }}>Cancelled {per[3]}</button>
    <button id="ship" onClick={ship}>Ship an order</button>
    <button id="prev" onClick={() => setOffset(Math.max(0, offset - 50))}>Previous</button>
    <button id="next" onClick={() => setOffset(offset + 50)}>Next</button>
    <p id="count">{hits.length} orders, {total} in all</p>
    <table id="list"><tbody>
      {latest.map((o) => <tr key={o.id}><td>{o.id}</td><td>{o.customer}</td><td>{label(o.status)}</td><td>{o.amount}</td><td>{o.day}</td></tr>)}
    </tbody></table>
  </div>;
}
createRoot(document.getElementById("app")).render(<App />);
