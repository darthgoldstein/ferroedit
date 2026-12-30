// Conformance of the Rust port of TypeScript's printer (crates/ferroedit-ts-emit) with the pinned
// typescriptServices.js that Monaco's TypeScript worker runs: what `printer.printFile` writes for
// each parsed file must be equal.
//
//   node tests/conformance/ts-emit-run.cjs                  # report, exit 1 on any mismatch
//   node tests/conformance/ts-emit-run.cjs --filter=mutation --show=5
//
// Requires: cargo, and the npm devDependency monaco-editor.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const readline = require('node:readline');
const { spawn, execFileSync } = require('node:child_process');
const { load } = require('../../scripts/ts-pinned.cjs');
const { libFiles, monacoFiles, compilerSource, snippets, mutations, hangsTypeScript } = require('./ts-parse-cases.cjs');

const ROOT = path.resolve(__dirname, '../..');
const option = (name, fallback) => {
  const arg = process.argv.find((a) => a.startsWith(`--${name}=`));
  return arg ? arg.slice(name.length + 3) : fallback;
};
const FILTER = option('filter', null);
const SHOW = Number(option('show', 10));
const MUTATIONS = Number(option('mutations', 6000));
const SEED = Number(option('seed', 20261226));

function expectedText(ts, file) {
  const source = ts.createSourceFile(file.fileName, file.source, 99, true);
  return ts.createPrinter({ newLine: ts.NewLineKind.LineFeed }).printFile(source);
}

// The first line where the two texts differ, with a little before it.
function firstDifference(expected, actual) {
  const a = expected.split('\n');
  const b = actual.split('\n');
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  const show = (lines) => lines.slice(Math.max(0, i - 2), i + 2).map((l) => JSON.stringify(l.slice(0, 120))).join(' ');
  return `line ${i + 1}\n    ts:   ${show(a)}\n    rust: ${show(b)}`;
}

async function main() {
  execFileSync('cargo', ['build', '--release', '-q', '-p', 'ferroedit-ts-emit', '--bin', 'ts-emit-dump'], { cwd: ROOT, stdio: 'inherit' });
  const binary = path.join(process.env.CARGO_TARGET_DIR || path.join(ROOT, 'target'), 'release/ts-emit-dump');
  const ts = await load();

  const libs = libFiles();
  const monaco = monacoFiles();
  const hand = snippets();
  const samples = [...hand, ...hand, ...libs.slice(0, 20), ...monaco.slice(0, 2), ...monaco.filter((_, i) => i % 40 === 3)];
  let cases = [...hand, ...libs, ...monaco, ...compilerSource(), ...mutations(samples, SEED, MUTATIONS)];
  if (FILTER) cases = cases.filter((c) => c.name.includes(FILTER));
  cases = cases.filter((c) => !hangsTypeScript(c.source));

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ts-emit-'));
  const lines = cases.map((c, i) => {
    const file = path.join(dir, `${i}`);
    fs.writeFileSync(file, Buffer.from(c.source, 'utf16le'));
    return `${c.fileName}\t${file}\n`;
  });

  let matched = 0;
  let skipped = 0;
  const failures = [];
  let next = 0;
  while (next < cases.length) {
    const manifest = path.join(dir, 'manifest');
    fs.writeFileSync(manifest, lines.slice(next).join(''));
    const child = spawn(binary, [manifest], { stdio: ['ignore', 'pipe', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', (d) => (stderr = (stderr + d).slice(-2000)));
    const exit = new Promise((resolve) => child.on('close', (code, signal) => resolve(signal ?? code)));
    for await (const line of readline.createInterface({ input: child.stdout, crlfDelay: Infinity })) {
      const file = cases[next++];
      let expected;
      try {
        expected = expectedText(ts, file);
      } catch {
        // The pinned printer itself throws on some broken trees.
        skipped++;
        continue;
      }
      const actual = JSON.parse(line);
      if (expected === actual) matched++;
      else failures.push({ file, difference: firstDifference(expected, actual) });
    }
    const status = await exit;
    if (status !== 0 && next < cases.length) {
      failures.push({ file: cases[next], difference: `ts-emit-dump stopped (${status}): ${stderr.trim().split('\n').slice(0, 3).join(' | ')}` });
      next++;
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });

  for (const { file, difference } of failures.slice(0, SHOW)) {
    console.log(`MISMATCH ${file.name}\n  ${difference}`);
    if (file.source.length < 300) console.log(`  source: ${JSON.stringify(file.source)}`);
  }
  if (failures.length > SHOW) console.log(`... and ${failures.length - SHOW} more`);
  console.log(`${matched} of ${cases.length - skipped} printed files match TypeScript${skipped ? ` (${skipped} skipped: TypeScript itself throws)` : ''}`);
  process.exit(failures.length ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
