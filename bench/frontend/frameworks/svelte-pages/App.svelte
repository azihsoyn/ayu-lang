<script>
  import { label, byDay, fetchOrders } from "../data.js";
  let orders = $state.raw([]);
  let query = $state("");
  let status = $state(-1);
  let offset = $state(0);
  let ships = 0;
  const load = async (v) => { const o = await fetchOrders(v); ships = 0; orders = o; };
  const hits = $derived(orders.filter((o) => (status < 0 || o.status === status) && o.customer.includes(query)));
  const per = $derived.by(() => { const c = [0, 0, 0, 0]; for (const o of orders) c[o.status]++; return c; });
  const total = $derived(hits.reduce((a, o) => a + o.amount, 0));
  const sorted = $derived([...hits].sort(byDay));
  const latest = $derived(sorted.slice(offset, offset + 50));
  const ship = () => {
    if (!orders.length) return;
    const i = (ships * 7919) % orders.length; ships++;
    const a = orders.slice(); a[i] = { ...orders[i], status: 2 }; orders = a;
  };
</script>
<div>
  <button id="load" onclick={() => load(1)}>Load orders</button>
  <button id="refresh" onclick={() => load(2)}>Refresh</button>
  <input id="q" oninput={(e) => { query = e.target.value; offset = 0; }} />
  <button id="all" onclick={() => { status = -1; offset = 0; }}>All</button>
  <button id="s0" onclick={() => { status = 0; offset = 0; }}>New {per[0]}</button>
  <button id="s1" onclick={() => { status = 1; offset = 0; }}>Paid {per[1]}</button>
  <button id="s2" onclick={() => { status = 2; offset = 0; }}>Shipped {per[2]}</button>
  <button id="s3" onclick={() => { status = 3; offset = 0; }}>Cancelled {per[3]}</button>
  <button id="ship" onclick={ship}>Ship an order</button>
  <button id="prev" onclick={() => (offset = Math.max(0, offset - 50))}>Previous</button>
  <button id="next" onclick={() => (offset += 50)}>Next</button>
  <p id="count">{hits.length} orders, {total} in all</p>
  <table id="list"><tbody>
    {#each latest as o (o.id)}
      <tr><td>{o.id}</td><td>{o.customer}</td><td>{label(o.status)}</td><td>{o.amount}</td><td>{o.day}</td></tr>
    {/each}
  </tbody></table>
</div>
