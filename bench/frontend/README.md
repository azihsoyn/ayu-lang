# Frontend benchmark (an experiment)

The operations of [js-framework-benchmark](https://github.com/krausest/js-framework-benchmark)
(keyed), as one Ayu app built two ways, and by hand in plain JavaScript:

- `rows/`: the app as it is written today, a `$for` over the rows.
- `derived/`: the same source as `rows/`, built with the experimental feature `updates`:
  the compiler works out from `update` and `view` what each message changes.
- `vanilla/`: plain DOM operations, the floor.

```sh
for d in rows derived; do (cd bench/frontend/$d && ayu build rows.ayu --target web -o ../out/$d); done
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

## Solid and Svelte

`frameworks/` has both pages (`solid`, `svelte`: the operations above; `solid-dash`,
`svelte-dash`: the page of `dashops`) written with Solid 1.9 and Svelte 5 as their
documentation suggests: signals, memos and `<For>`; runes, `$derived` and a keyed
`{#each}`. The dashboards compute what `dashops`'s `view` does, the same way (filter,
count and sum, sort and take 100), so they compare code written plainly.

```sh
(cd bench/frontend/frameworks && npm install && npx vite build) && cp -R bench/frontend/frameworks/dist/* bench/frontend/out/
RUNS=10 node bench/frontend/bench.mjs http://127.0.0.1:8790 vanilla derived rows solid svelte
RUNS=5 node bench/frontend/dash.mjs http://127.0.0.1:8790 dashvanilla dashops solid-dash svelte-dash
```

Svelte 5 changes the page in a microtask after the event, so both scripts wait for one
before they read the layout.
