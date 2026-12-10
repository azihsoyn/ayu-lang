# Frontend benchmark (an experiment)

The operations of [js-framework-benchmark](https://github.com/krausest/js-framework-benchmark)
(keyed), as one Ayu app written two ways, and by hand in plain JavaScript:

- `rows/`: the app as it is written today, a `$for` over the rows.
- `memo/`: the same app with each row in `html.memo(key, render)`, the experiment of
  drawing again only the parts whose inputs changed.
- `derived/`: the same source as `rows/`, built with the experimental feature `updates`:
  the compiler works out from `update` and `view` what each message changes.
- `vanilla/`: plain DOM operations, the floor.

```sh
for d in rows memo derived; do (cd bench/frontend/$d && ayu build rows.ayu --target web -o ../out/$d); done
mkdir -p bench/frontend/out/vanilla && cp bench/frontend/vanilla/index.html bench/frontend/out/vanilla/
python3 -m http.server 8790 -d bench/frontend/out &
PAINT=1 RUNS=9 node bench/frontend/bench.mjs http://127.0.0.1:8790 vanilla rows memo derived
```

`bench.mjs` loads each page afresh in headless Chrome for every run, does the setup
clicks, and times the measured click to the next paint (`PAINT=1`) or to the layout
after it; it prints the medians and their ratios to the first implementation.
