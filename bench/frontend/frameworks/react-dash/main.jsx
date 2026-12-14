import { useState, useMemo, useRef } from "react";
import { createRoot } from "react-dom/client";
import { load, byValue } from "../data.js";
function App() {
  const [rows, setRows] = useState([]);
  const [query, setQuery] = useState("");
  const edits = useRef(0);
  const hits = useMemo(() => rows.filter((r) => r.name.includes(query)), [rows, query]);
  const sums = useMemo(() => {
    const count = new Array(10).fill(0), sum = new Array(10).fill(0);
    for (const r of hits) { count[r.cat]++; sum[r.cat] += r.value; }
    return count.map((c, cat) => ({ cat, count: c, sum: sum[cat] }));
  }, [hits]);
  const best = useMemo(() => [...hits].sort(byValue).slice(0, 100), [hits]);
  const edit = () => { if (!rows.length) return; const i = (edits.current * 7919) % rows.length; edits.current++; const a = rows.slice(); a[i] = { ...rows[i], value: (rows[i].value + 5003) % 10000 }; setRows(a); };
  const add = () => { const n = rows.length; setRows([...rows, { id: n, name: "added row " + n, cat: n % 10, value: (n * 37) % 10000 }]); };
  return <div>
    <button id="load" onClick={() => { edits.current = 0; setRows(load(100000)); }}>Load 100,000 rows</button>
    <input id="q" onInput={(e) => setQuery(e.target.value)} />
    <button id="edit" onClick={edit}>Edit a row</button>
    <button id="add" onClick={add}>Add a row</button>
    <p id="count">{hits.length} match</p>
    <table id="totals"><tbody>
      {sums.map((t) => <tr key={t.cat}><td>{t.cat}</td><td>{t.count}</td><td>{t.sum}</td></tr>)}
    </tbody></table>
    <table id="top"><tbody>
      {best.map((r) => <tr key={r.id}><td>{r.id}</td><td>{r.name}</td><td>{r.value}</td></tr>)}
    </tbody></table>
  </div>;
}
createRoot(document.getElementById("app")).render(<App />);
