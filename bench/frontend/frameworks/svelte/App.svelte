<script>
  import { labels } from "../data.js";
  let rows = $state.raw([]);
  let selected = $state(null);
  const make = (n) => labels(n).map((r) => { let label = $state(r.label); return { id: r.id, get label() { return label; }, set label(v) { label = v; } }; });
  const run = () => { rows = make(1000); };
  const runLots = () => { rows = make(10000); };
  const add = () => { rows = [...rows, ...make(1000)]; };
  const update = () => { for (let i = 0; i < rows.length; i += 10) rows[i].label += " !!!"; };
  const clear = () => { rows = []; };
  const swap = () => { if (rows.length > 998) { const r = rows.slice(); const t = r[1]; r[1] = r[998]; r[998] = t; rows = r; } };
  const remove = (id) => { const i = rows.findIndex((x) => x.id === id); rows = [...rows.slice(0, i), ...rows.slice(i + 1)]; };
</script>
<div>
  <button id="run" onclick={run}>Create 1,000 rows</button>
  <button id="runlots" onclick={runLots}>Create 10,000 rows</button>
  <button id="add" onclick={add}>Append 1,000 rows</button>
  <button id="update" onclick={update}>Update every 10th row</button>
  <button id="clear" onclick={clear}>Clear</button>
  <button id="swaprows" onclick={swap}>Swap rows</button>
  <table><tbody>
    {#each rows as row (row.id)}
      <tr class={selected === row.id ? "danger" : ""}>
        <td>{row.id}</td>
        <td><a href="#" onclick={(e) => { e.preventDefault(); selected = row.id; }}>{row.label}</a></td>
        <td><a href="#" onclick={(e) => { e.preventDefault(); remove(row.id); }}>x</a></td>
      </tr>
    {/each}
  </tbody></table>
</div>
