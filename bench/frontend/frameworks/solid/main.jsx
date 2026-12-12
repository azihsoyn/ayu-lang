import { createSignal, createSelector, batch, For } from "solid-js";
import { render } from "solid-js/web";
import { labels } from "../data.js";
const make = (n) => labels(n).map(({ id, label }) => { const [get, set] = createSignal(label); return { id, label: get, setLabel: set }; });
function App() {
  const [rows, setRows] = createSignal([]);
  const [selected, setSelected] = createSignal(null);
  const isSelected = createSelector(selected);
  const run = () => setRows(make(1000));
  const runLots = () => setRows(make(10000));
  const add = () => setRows((r) => [...r, ...make(1000)]);
  const update = () => batch(() => { const r = rows(); for (let i = 0; i < r.length; i += 10) r[i].setLabel((l) => l + " !!!"); });
  const clear = () => setRows([]);
  const swap = () => { const r = rows().slice(); if (r.length > 998) { const t = r[1]; r[1] = r[998]; r[998] = t; setRows(r); } };
  const remove = (id) => setRows((r) => { const i = r.findIndex((x) => x.id === id); return [...r.slice(0, i), ...r.slice(i + 1)]; });
  return <div>
    <button id="run" onClick={run}>Create 1,000 rows</button>
    <button id="runlots" onClick={runLots}>Create 10,000 rows</button>
    <button id="add" onClick={add}>Append 1,000 rows</button>
    <button id="update" onClick={update}>Update every 10th row</button>
    <button id="clear" onClick={clear}>Clear</button>
    <button id="swaprows" onClick={swap}>Swap rows</button>
    <table><tbody>
      <For each={rows()}>{(row) => {
        const id = row.id;
        return <tr class={isSelected(id) ? "danger" : ""}>
          <td>{id}</td>
          <td><a href="#" onClick={(e) => { e.preventDefault(); setSelected(id); }}>{row.label()}</a></td>
          <td><a href="#" onClick={(e) => { e.preventDefault(); remove(id); }}>x</a></td>
        </tr>;
      }}</For>
    </tbody></table>
  </div>;
}
render(App, document.getElementById("app"));
