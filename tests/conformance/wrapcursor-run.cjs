// Cursor keys, clicks and column selection on wrapped lines:
// scripted cases against Monaco, traces compared.
//
//   node tests/conformance/wrapcursor-run.cjs [filter]
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8798);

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

/** One side's trace, with the clicks made by the real mouse. */
async function runCase(page, side, name) {
  const steps = await page.evaluate(([s, n]) => window.startCase(s, n), [side, name]);
  const trace = [];
  for (let i = 0; i < steps; i++) {
    let answer = await page.evaluate((index) => window.stepCase(index), i);
    if (answer.click) {
      // Apart, so that no two clicks make a double click.
      await page.waitForTimeout(600);
      await page.mouse.click(...answer.click);
      answer = await page.evaluate((index) => window.recordCase(index), i);
    } else if (answer.drag) {
      const [from, to, keys] = answer.drag;
      await page.waitForTimeout(600);
      for (const key of keys) await page.keyboard.down(key);
      await page.mouse.move(...from);
      await page.mouse.down();
      await page.mouse.move(...to, { steps: 5 });
      await page.mouse.up();
      for (const key of keys) await page.keyboard.up(key);
      answer = await page.evaluate((index) => window.recordCase(index), i);
    }
    trace.push(answer);
  }
  return { trace, value: await page.evaluate(() => window.endCase()) };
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
    page.on('pageerror', (e) => console.log('pageerror:', e.message));
    await page.goto(`http://localhost:${PORT}/tests/conformance/wrapcursor-page.html`);
    await page.evaluate(() => window.ready);
    if (process.env.DUMP) {
      page.on('console', (m) => console.log('console:', m.text()));
      await page.evaluate(() => { window.debugHits = true; });
    }
    const names = await page.evaluate(() => window.caseNames);
    for (const name of names) {
      if (filter && !name.includes(filter)) continue;
      ran++;
      const monaco = await runCase(page, 'monaco', name);
      const ferroedit = await runCase(page, 'ferroedit', name);
      if (process.env.DUMP) {
        console.log(JSON.stringify(monaco[process.env.DUMP]));
        console.log(JSON.stringify(ferroedit[process.env.DUMP]));
      }
      const diffs = diff(monaco, ferroedit);
      if (diffs.length) {
        failures++;
        console.log(`FAIL ${name}`);
        console.log(`  ${diffs.length} differ`);
        for (const d of diffs.slice(0, Number(process.env.SHOW ?? 3))) console.log(' ', d.slice(0, 500));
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
