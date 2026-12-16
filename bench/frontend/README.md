# Frontend benchmark

The operations of [js-framework-benchmark](https://github.com/krausest/js-framework-benchmark)
(keyed), as one Ayu app built two ways, and by hand in plain JavaScript:

- `rows/`: the app built with `--vdom`: each message draws the page with `view` and
  compares it with the last, as React and Elm do.
- `derived/`: the same source as `rows/`, built as a page is by default: the compiler
  works out from `update` and `view` what each message changes (SPEC §10.4).
- `vanilla/`: plain DOM operations, the floor.

```sh
(cd bench/frontend/rows && ayu build rows.ayu --target web --vdom -o ../out/rows)
(cd bench/frontend/derived && ayu build rows.ayu --target web -o ../out/derived)
mkdir -p bench/frontend/out/vanilla && cp bench/frontend/vanilla/index.html bench/frontend/out/vanilla/
python3 -m http.server 8790 -d bench/frontend/out &
RUNS=15 node bench/frontend/bench.mjs http://127.0.0.1:8790 vanilla rows derived
```

Every script runs Chrome with `--disable-extensions`: an extension installed for every
profile (a password manager's) walked the DOM after each change, which cost Ayu's pages
15 ms a swap of 10,000 rows and vanilla's 4.

`bench.mjs` loads each page afresh in headless Chrome for every run, does the setup
clicks, and times the measured click to the next paint (`PAINT=1`) or to the layout
after it; it prints the medians and their ratios to the first implementation. Time to
the paint is rounded to frames, so it is noisy: compare to the layout.

## Solid, Svelte and React

`frameworks/` has these pages written with Solid 1.9, Svelte 5 and React 19 as their
documentation suggests: signals, memos and `<For>`; runes, `$derived` and a keyed
`{#each}`; `useState`, `useMemo` and keyed elements. `solid`, `svelte`: the operations
above; `solid-dash`, `svelte-dash`, `react-dash`: the page of `dashops`. The dashboards compute what `dashops`'s `view` does, the same way (filter,
count and sum, sort and take 100), so they compare code written plainly.

```sh
(cd bench/frontend/frameworks && npm install && npx vite build) && cp -R bench/frontend/frameworks/dist/* bench/frontend/out/
RUNS=10 node bench/frontend/bench.mjs http://127.0.0.1:8790 vanilla derived rows solid svelte
RUNS=5 node bench/frontend/dash.mjs http://127.0.0.1:8790 dashvanilla dashops solid-dash svelte-dash react-dash
```

Svelte 5 changes the page in a microtask after the event, so both scripts wait for one
before they read the layout.

## Orders: a page fed over HTTP

`orders/orders.ayu` is a page as a business app has them: 10,000 orders fetched as JSON,
searched by customer, filtered by status, with the count of each status, the total of
what matches and the 50 latest of it. `frameworks/{react,solid,svelte}-orders` and
`ordersvanilla/` (one pass for each change, by hand) are the same page. `orders.mjs`
loads the orders, types a query, filters, ships orders (one order's status changes),
and fetches them again a while later (`orders-2.json`: 20 with another status, 10 more);
a fetch is timed until the page shows what came, so it holds the request and reading
the JSON.

```sh
node bench/frontend/orders/data.mjs bench/frontend/out/data
(cd bench/frontend/orders && ayu build orders.ayu --target web -o ../out/orders)
mkdir -p bench/frontend/out/ordersvanilla && cp bench/frontend/ordersvanilla/index.html bench/frontend/out/ordersvanilla/
(cd bench/frontend/frameworks && npm install && npx vite build) && cp -R bench/frontend/frameworks/dist/* bench/frontend/out/
python3 -m http.server 8790 -d bench/frontend/out &
RUNS=5 node bench/frontend/orders.mjs http://127.0.0.1:8790 ordersvanilla orders react-orders solid-orders svelte-orders
```

## Pages: the orders 50 at a time

`pages/pages.ayu` is the orders page as a list in pages: the orders that match, latest
first, 50 at a time with Next and Previous (`hits.sort_by(by_day).window(m.offset, 50)`).
`frameworks/{react,solid,svelte}-pages` are the same page, as each is written: the
sorted list memoized, and the page a `slice` of it. A real app with this many orders
would ask the server for one page; this one keeps them all in the page to see whether
a step costs the rows it shows or the orders. So it runs at 10,000 orders, and again
with the data made for 100,000:

```sh
(cd bench/frontend/pages && ayu build pages.ayu --target web -o ../out/pages)
(cd bench/frontend/frameworks && npx vite build) && cp -R bench/frontend/frameworks/dist/* bench/frontend/out/
python3 -m http.server 8790 -d bench/frontend/out &
STEPS=pages RUNS=5 node bench/frontend/orders.mjs http://127.0.0.1:8790 pages react-pages solid-pages svelte-pages
node bench/frontend/orders/data.mjs bench/frontend/out/data 100000
STEPS=pages RUNS=5 node bench/frontend/orders.mjs http://127.0.0.1:8790 pages react-pages solid-pages svelte-pages
node bench/frontend/orders/data.mjs bench/frontend/out/data
```
