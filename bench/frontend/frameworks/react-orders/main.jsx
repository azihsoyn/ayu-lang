import { useState, useMemo } from "react";
import { createRoot } from "react-dom/client";
import { label, byDay, fetchOrders } from "../data.js";
function App() {
  const [orders, setOrders] = useState([]);
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState(-1);
  const [ships, setShips] = useState(0);
  const load = async (v) => { const o = await fetchOrders(v); setOrders(o); setShips(0); };
  const hits = useMemo(() => orders.filter((o) => (status < 0 || o.status === status) && o.customer.includes(query)), [orders, query, status]);
  const per = useMemo(() => { const c = [0, 0, 0, 0]; for (const o of orders) c[o.status]++; return c; }, [orders]);
  const total = useMemo(() => hits.reduce((a, o) => a + o.amount, 0), [hits]);
  const latest = useMemo(() => [...hits].sort(byDay).slice(0, 50), [hits]);
  const ship = () => {
    if (!orders.length) return;
    const i = (ships * 7919) % orders.length;
    const a = orders.slice(); a[i] = { ...orders[i], status: 2 };
    setOrders(a); setShips(ships + 1);
  };
  return <div>
    <button id="load" onClick={() => load(1)}>Load orders</button>
    <button id="refresh" onClick={() => load(2)}>Refresh</button>
    <input id="q" onInput={(e) => setQuery(e.target.value)} />
    <button id="all" onClick={() => setStatus(-1)}>All</button>
    <button id="s0" onClick={() => setStatus(0)}>New {per[0]}</button>
    <button id="s1" onClick={() => setStatus(1)}>Paid {per[1]}</button>
    <button id="s2" onClick={() => setStatus(2)}>Shipped {per[2]}</button>
    <button id="s3" onClick={() => setStatus(3)}>Cancelled {per[3]}</button>
    <button id="ship" onClick={ship}>Ship an order</button>
    <p id="count">{hits.length} orders, {total} in all</p>
    <table id="list"><tbody>
      {latest.map((o) => <tr key={o.id}><td>{o.id}</td><td>{o.customer}</td><td>{label(o.status)}</td><td>{o.amount}</td><td>{o.day}</td></tr>)}
    </tbody></table>
  </div>;
}
createRoot(document.getElementById("app")).render(<App />);
