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
<div class="container">
  <div class="jumbotron"><div class="row">
    <div class="col-md-6"><h1>Svelte</h1></div>
    <div class="col-md-6"><div class="row">
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="run" onclick={run}>Create 1,000 rows</button></div>
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="runlots" onclick={runLots}>Create 10,000 rows</button></div>
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="add" onclick={add}>Append 1,000 rows</button></div>
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="update" onclick={update}>Update every 10th row</button></div>
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="clear" onclick={clear}>Clear</button></div>
        <div class="col-sm-6 smallpad"><button type="button" class="btn btn-primary btn-block" id="swaprows" onclick={swap}>Swap Rows</button></div>
    </div></div>
  </div></div>
  <table class="table table-hover table-striped test-data"><tbody>
    {#each rows as row (row.id)}
      <tr class={selected === row.id ? "danger" : ""}>
        <td class="col-md-1">{row.id}</td>
        <td class="col-md-4"><a onclick={() => { selected = row.id; }}>{row.label}</a></td>
        <td class="col-md-1"><a onclick={() => remove(row.id)}><span class="glyphicon glyphicon-remove" aria-hidden="true"></span></a></td>
        <td class="col-md-6"></td>
      </tr>
    {/each}
  </tbody></table>
  <span class="preloadicon glyphicon glyphicon-remove" aria-hidden="true"></span>
</div>
