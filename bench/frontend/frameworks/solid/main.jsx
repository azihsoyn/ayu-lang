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
  return <div class="container">
    <div class="jumbotron"><div class="row">
      <div class="col-md-6"><h1>Solid</h1></div>
      <div class="col-md-6"><div class="row">
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="run" onClick={run}>Create 1,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="runlots" onClick={runLots}>Create 10,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="add" onClick={add}>Append 1,000 rows</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="update" onClick={update}>Update every 10th row</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="clear" onClick={clear}>Clear</button></div>
          <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="swaprows" onClick={swap}>Swap Rows</button></div>
      </div></div>
    </div></div>
    <table class="table table-hover table-striped test-data"><tbody>
      <For each={rows()}>{(row) => {
        const id = row.id;
        return <tr class={isSelected(id) ? "danger" : ""}>
          <td class="col-md-1">{id}</td>
          <td class="col-md-4"><a onClick={() => setSelected(id)}>{row.label()}</a></td>
          <td class="col-md-1"><a onClick={() => remove(id)}><span class="glyphicon glyphicon-remove" aria-hidden="true"></span></a></td>
          <td class="col-md-6"></td>
        </tr>;
      }}</For>
    </tbody></table>
    <span class="preloadicon glyphicon glyphicon-remove" aria-hidden="true"></span>
  </div>;
}
render(App, document.getElementById("app"));
