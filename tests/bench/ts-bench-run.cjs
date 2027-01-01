// TypeScript service benchmark: the Rust worker against Monaco 0.58.0's, each behind the same
// Ferroedit editor in headless Chromium.
//
//   node tests/bench/ts-bench-run.cjs [--reps 5] [--blocks 500] [--edits 10]
//
// On one large TypeScript document it times, from the page, the first requests of a fresh
// worker (syntax errors, type errors, completions, hover) and the same requests after an
// edit, and reads the renderer process's resident memory before and after. Each repetition
// has a browser of its own, the two sides in alternating order. Prints a Markdown table.
const { chromium } = require('playwright');
const { spawn, execSync } = require('node:child_process');
const path = require('node:path');
const { serverReady } = require('../conformance/server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8796);
const argv = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, all) => {
    if (a.startsWith('--')) acc.push([a.slice(2), all[i + 1]]);
    return acc;
  }, []),
);
const REPS = Number(argv.reps ?? 5);
const BLOCKS = Number(argv.blocks ?? 500);
const EDITS = Number(argv.edits ?? 10);

const SOURCE = Array.from({ length: BLOCKS }, (_, i) => `export interface Item${i} { id: number; name: string; tags?: readonly string[] }
export class Store${i}<T extends Item${i}> {
  private items = new Map<number, T>();
  add(item: T): this { this.items.set(item.id, item); return this; }
  find(name: string): T | undefined { return [...this.items.values()].find((x) => x.name === name); }
  names(): string[] { return Array.from(this.items.values(), (x) => x.name.toUpperCase()); }
}
export const store${i} = new Store${i}<Item${i}>().add({ id: ${i}, name: 'item ${i}' });
export function total${i}(sizes: number[]): number { return sizes.reduce((sum, n) => sum + n * ${i}, 0); }
`).join('\n') + '\n';

function rendererMemory(browserPid) {
  // The renderer processes below this browser: the page and its workers.
  const rows = execSync('ps -eo pid=,ppid=,rss=,args=').toString().split('\n')
    .map((line) => line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+(.*)$/)).filter(Boolean)
    .map(([, pid, ppid, rss, args]) => ({ pid: +pid, ppid: +ppid, rss: +rss, args }));
  const below = new Set([browserPid]);
  for (let grown = true; grown;) {
    grown = false;
    for (const row of rows) {
      if (below.has(row.ppid) && !below.has(row.pid)) { below.add(row.pid); grown = true; }
    }
  }
  return rows.filter((row) => below.has(row.pid) && row.args.includes('--type=renderer'))
    .reduce((sum, row) => sum + row.rss, 0) / 1024;
}

async function measure(side) {
  const server = await chromium.launchServer({ args: ['--no-sandbox'] });
  const browser = await chromium.connect(server.wsEndpoint());
  try {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.error(`${side} page error:`, e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/ts-worker-page.html?side=${side}`);
    await page.waitForFunction(() => window.ready, null, { timeout: 30000 });
    const before = rendererMemory(server.process().pid);
    const times = await page.evaluate(async ({ source, edits }) => {
      const ferroedit = await import('../../web/ferroedit.js');
      const api = ferroedit.monaco;
      const defaults = api.languages.typescript.typescriptDefaults;
      defaults.setCompilerOptions({ allowNonTsExtensions: true, target: 99, strict: true });
      defaults.setEagerModelSync(true);
      const times = {};
      const note = (label, value) => (times[label] ??= []).push(value);
      const timed = async (label, promise, from = performance.now()) => {
        const value = await promise;
        note(label, performance.now() - from);
        return value;
      };
      const start = performance.now();
      const model = api.editor.createModel(source, 'typescript', api.Uri.parse('file:///bench/main.ts'));
      const file = model.uri.toString();
      const get = await api.languages.typescript.getTypeScriptWorker();
      const worker = await get(model.uri);
      await timed('first syntax errors', worker.getSyntacticDiagnostics(file), start);
      await timed('first type errors', worker.getSemanticDiagnostics(file), start);
      const dot = source.lastIndexOf('.reduce') + 1;
      await timed('first completions', worker.getCompletionsAtPosition(file, dot));
      await timed('hover', worker.getQuickInfoAtPosition(file, source.lastIndexOf('total')));
      for (let i = 0; i < edits; i++) {
        const end = () => model.getFullModelRange().getEndPosition();
        model.applyEdits([{ range: api.Range.fromPositions(end()), text: `store${i}.` }]);
        await timed('completions after an edit', worker.getCompletionsAtPosition(file, model.getValueLength()));
        model.applyEdits([{ range: api.Range.fromPositions(end()), text: 'names().length;\n' }]);
        await timed('type errors after an edit', worker.getSemanticDiagnostics(file));
        await timed('hover', worker.getQuickInfoAtPosition(file, model.getValue().lastIndexOf('names')));
      }
      return times;
    }, { source: SOURCE, edits: EDITS });
    const after = rendererMemory(server.process().pid);
    return { times, memory: after - before };
  } finally {
    await browser.close();
    await server.close();
  }
}

const median = (a) => { const s = [...a].sort((x, y) => x - y); return s[Math.floor(s.length / 2)]; };

async function main() {
  const http = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const results = { rust: [], pinned: [] };
  try {
    for (let rep = 0; rep < REPS; rep++) {
      for (const side of rep % 2 ? ['pinned', 'rust'] : ['rust', 'pinned']) {
        results[side].push(await measure(side));
        console.error(`rep ${rep + 1} ${side} done`);
      }
    }
  } finally {
    http.kill();
  }
  const row = (label, of, digits) => {
    const cell = (side) => {
      const values = results[side].map(of);
      return `${median(values).toFixed(digits)} [${Math.min(...values).toFixed(digits)}–${Math.max(...values).toFixed(digits)}]`;
    };
    const ratio = median(results.pinned.map(of)) / median(results.rust.map(of));
    console.log(`| ${label} | ${cell('rust')} | ${cell('pinned')} | ${ratio.toFixed(2)}× |`);
  };
  console.log(`Document: ${SOURCE.split('\n').length - 1} lines, ${SOURCE.length} characters; ${REPS} repetitions, ${EDITS} edits each.\n`);
  console.log('| Median of the repetitions [min–max] | Rust worker | Monaco 0.58.0 | Monaco/Rust |');
  console.log('|---|---|---|---|');
  for (const label of Object.keys(results.rust[0].times)) row(`${label} (ms)`, (r) => median(r.times[label]), 1);
  row('renderer memory added (MB)', (r) => r.memory, 0);
}
main().catch((e) => {
  console.error(e);
  process.exit(1);
});
