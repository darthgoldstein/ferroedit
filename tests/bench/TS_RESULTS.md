# TypeScript service benchmark: the Rust worker vs Monaco 0.58.0's

Measured 2027-01-01 with `tests/bench/ts-bench-run.cjs`.

## Setup

- One TypeScript document of 5,000 lines (308,400 characters): 500 interfaces, generic classes,
  instances and functions. `target: ESNext`, `strict: true`.
- The same Ferroedit editor on both sides, in headless Chromium, with only the TypeScript worker
  swapped: the Rust one (`web/rust-ts.worker.js`) or Monaco 0.58.0's own `ts.worker.js`.
- Each repetition has a browser of its own, the two sides in alternating order; 5 repetitions,
  10 edits in each. An edit appends `storeN.` at the end of the document and asks for completions,
  then appends the rest of the line and asks for type errors and hover.
- Times are taken on the page, so they include the trip to the worker. Memory is what the
  browser's renderer processes gained from before the first request to after the last.
- Node v22.24.0, 4 CPUs, 16 GB RAM, a shared virtual machine.

## Results

| Median of the repetitions [min–max] | Rust worker | Monaco 0.58.0 | Monaco/Rust |
|---|---|---|---|
| first syntax errors (ms) | 325.1 [316.0–355.6] | 1413.0 [1385.8–1432.3] | 4.35× |
| first type errors (ms) | 1125.1 [1113.4–1166.6] | 1414.5 [1387.3–1433.8] | 1.26× |
| first completions (ms) | 12.5 [11.7–14.5] | 16.3 [15.3–18.0] | 1.30× |
| hover (ms) | 3.7 [3.6–3.8] | 3.0 [2.1–4.8] | 0.81× |
| completions after an edit (ms) | 89.7 [88.6–90.8] | 87.3 [85.8–94.2] | 0.97× |
| type errors after an edit (ms) | 353.3 [350.7–360.5] | 543.3 [527.4–543.9] | 1.54× |
| renderer memory added (MB) | 184 [184–185] | 467 [443–473] | 2.53× |

A ratio above 1× means the Rust worker took less.

## What the numbers do not show

- One generated document. Code with more imports or heavier types will give other figures.
- 5 repetitions on a shared machine: read ratios within about 10% of 1× as no clear difference.
  That covers completions after an edit; hover differs by under a millisecond.
- Only the worker differs between the sides. The editor's own speed against Monaco's is in
  `RESULTS.md`.
- Before requests stopped checking the whole file first (2027-01-01), completions after an edit
  took 318ms here.

## Rerun

```sh
bash scripts/build-wasm.sh
NODE_PATH=/path/to/node_modules-with-playwright node tests/bench/ts-bench-run.cjs --reps 5
```
