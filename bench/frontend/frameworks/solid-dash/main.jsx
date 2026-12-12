import { createSignal, createMemo, For } from "solid-js";
import { render } from "solid-js/web";
import { load, byValue } from "../data.js";
function App() {
  const [rows, setRows] = createSignal([]);
  const [query, setQuery] = createSignal("");
  let edits = 0;
  const hits = createMemo(() => { const q = query(); return rows().filter((r) => r.name.includes(q)); });
  const sums = createMemo(() => {
    const count = new Array(10).fill(0), sum = new Array(10).fill(0);
    for (const r of hits()) { count[r.cat]++; sum[r.cat] += r.value; }
    return count.map((c, cat) => ({ cat, count: c, sum: sum[cat] }));
  });
  const best = createMemo(() => [...hits()].sort(byValue).slice(0, 100));
  const edit = () => { const r = rows(); if (!r.length) return; const i = (edits * 7919) % r.length; edits++; const a = r.slice(); a[i] = { ...r[i], value: (r[i].value + 5003) % 10000 }; setRows(a); };
  const add = () => { const n = rows().length; setRows([...rows(), { id: n, name: "added row " + n, cat: n % 10, value: (n * 37) % 10000 }]); };
  return <div>
    <button id="load" onClick={() => { edits = 0; setRows(load(100000)); }}>Load 100,000 rows</button>
    <input id="q" onInput={(e) => setQuery(e.target.value)} />
    <button id="edit" onClick={edit}>Edit a row</button>
    <button id="add" onClick={add}>Add a row</button>
    <p id="count">{hits().length} match</p>
    <table id="totals"><tbody>
      <For each={sums()}>{(t) => <tr><td>{t.cat}</td><td>{t.count}</td><td>{t.sum}</td></tr>}</For>
    </tbody></table>
    <table id="top"><tbody>
      <For each={best()}>{(r) => <tr><td>{r.id}</td><td>{r.name}</td><td>{r.value}</td></tr>}</For>
    </tbody></table>
  </div>;
}
render(App, document.getElementById("app"));
