<script>
  import { load, byValue } from "../data.js";
  let rows = $state.raw([]);
  let query = $state("");
  let edits = 0;
  const hits = $derived(rows.filter((r) => r.name.includes(query)));
  const sums = $derived.by(() => {
    const count = new Array(10).fill(0), sum = new Array(10).fill(0);
    for (const r of hits) { count[r.cat]++; sum[r.cat] += r.value; }
    return count.map((c, cat) => ({ cat, count: c, sum: sum[cat] }));
  });
  const best = $derived([...hits].sort(byValue).slice(0, 100));
  const edit = () => { if (!rows.length) return; const i = (edits * 7919) % rows.length; edits++; const a = rows.slice(); a[i] = { ...rows[i], value: (rows[i].value + 5003) % 10000 }; rows = a; };
  const add = () => { const n = rows.length; rows = [...rows, { id: n, name: "added row " + n, cat: n % 10, value: (n * 37) % 10000 }]; };
</script>
<div>
  <button id="load" onclick={() => { edits = 0; rows = load(100000); }}>Load 100,000 rows</button>
  <input id="q" oninput={(e) => { query = e.target.value; }} />
  <button id="edit" onclick={edit}>Edit a row</button>
  <button id="add" onclick={add}>Add a row</button>
  <p id="count">{hits.length} match</p>
  <table id="totals"><tbody>
    {#each sums as t (t.cat)}<tr><td>{t.cat}</td><td>{t.count}</td><td>{t.sum}</td></tr>{/each}
  </tbody></table>
  <table id="top"><tbody>
    {#each best as r (r.id)}<tr><td>{r.id}</td><td>{r.name}</td><td>{r.value}</td></tr>{/each}
  </tbody></table>
</div>
