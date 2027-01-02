// Mouse target conformance:
// scripted cases against Monaco, traces compared.
//
//   node tests/conformance/target-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8799);

function diff(a, b, at = '') {
  const out = [];
  if (JSON.stringify(a) === JSON.stringify(b)) return out;
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      out.push(...diff(a[key], b[key], at ? `${at}.${key}` : key));
    }
    return out;
  }
  out.push(`${at}: monaco=${JSON.stringify(a)} ferroedit=${JSON.stringify(b)}`);
  return out;
}

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], {
    cwd: ROOT, stdio: 'ignore',
  });
  const filter = process.argv[2] ?? '';
  let failures = 0;
  let ran = 0;
  try {
    await serverReady(PORT);
    const browser = await chromium.launch({
      args: ['--no-sandbox', '--force-device-scale-factor=1'],
    });
    const page = await browser.newPage();
    // An error of the Ferroedit side fails its case.
    let side = '';
    let errors = [];
    page.on('pageerror', (e) => {
      if (side === 'ferroedit') errors.push(e.message);
    });
    await page.goto(`http://localhost:${PORT}/tests/conformance/target-page.html`);
    // Keep the pointer off the editors, so their scrollbars are not hovered.
    await page.mouse.move(1000, 700);
    await page.evaluate(() => window.ready);
    const names = await page.evaluate(() => window.caseNames);
    for (const name of names) {
      if (filter && !name.includes(filter)) continue;
      ran++;
      side = 'monaco';
      const monaco = await page.evaluate((n) => window.runCase('monaco', n), name);
      side = 'ferroedit';
      errors = [];
      const ferroedit = await page.evaluate((n) => window.runCase('ferroedit', n), name);
      const diffs = [];
      for (let i = 0; i < monaco.length; i++) {
        if (monaco[i] !== ferroedit[i]) diffs.push(`monaco=${monaco[i]}\n   ferroedit=${ferroedit[i]}`);
      }
      for (const error of errors) diffs.push(`error: ${error}`);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${name}`);
        console.log(`  ${diffs.length} points differ`);
        for (const d of diffs.slice(0, Number(process.env.SHOW ?? 5))) console.log(' ', d.slice(0, 700));
      } else {
        console.log(`ok ${name}`);
      }
    }
    await browser.close();
  } finally {
    server.kill();
  }
  console.log(`${ran} cases, ${failures} failing`);
  process.exit(failures ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
