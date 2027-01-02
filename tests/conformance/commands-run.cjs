// Cursor and editing commands through `editor.trigger`, and the word and
// page keys, against Monaco.
//
//   node tests/conformance/commands-run.cjs
const { spawn } = require('node:child_process');
const path = require('node:path');
const { chromium } = require('playwright-core');
const { serverReady } = require('./server.cjs');

const ROOT = path.join(__dirname, '..', '..');
const PORT = Number(process.env.PORT || 8799);
const TEXT = Array.from({ length: 60 }, (_, i) => `  alpha beta_gamma fooBar ${i}`).join('\n');
const KEYS = ['Control+ArrowLeft', 'Control+ArrowRight', 'Control+Shift+ArrowLeft', 'Control+Shift+ArrowRight',
  'PageUp', 'PageDown', 'Shift+PageUp', 'Shift+PageDown'];

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT)], { cwd: ROOT, stdio: 'ignore' });
  let cases = 0;
  const failures = [];
  try {
    await serverReady(PORT);
    const browser = await chromium.launch({ args: ['--no-sandbox', '--force-device-scale-factor=1'] });
    const page = await browser.newPage();
    page.on('pageerror', (e) => failures.push(`pageerror: ${e.message}`));
    await page.goto(`http://localhost:${PORT}/tests/conformance/target-page.html`);
    await page.evaluate(() => window.ready);
    // One editor of `side` with a cursor in the middle.
    await page.evaluate(async (text) => {
      const ferroedit = (await import('../../web/ferroedit.js')).monaco;
      const moves = ['Left', 'Right', 'Up', 'Down', 'Home', 'End', 'LineStart', 'LineEnd', 'Top', 'Bottom', 'PageUp', 'PageDown', 'WordLeft', 'WordRight', 'WordStartLeft', 'WordStartRight', 'WordEndLeft', 'WordEndRight', 'WordAccessibilityLeft', 'WordAccessibilityRight', 'WordPartLeft', 'WordPartRight', 'ColumnSelectLeft', 'ColumnSelectRight', 'ColumnSelectUp', 'ColumnSelectDown', 'ColumnSelectPageUp', 'ColumnSelectPageDown'];
      const ids = moves.flatMap((m) => m.startsWith('ColumnSelect') ? [`cursor${m}`] : [`cursor${m}`, `cursor${m}Select`]).concat(['cancelSelection', 'removeSecondaryCursors', 'expandLineSelection', 'editor.action.selectAll', 'lineBreakInsert', 'outdent', 'tab', 'deleteWordLeft', 'deleteWordRight', 'deleteAllLeft', 'deleteAllRight', 'scrollLineUp', 'scrollLineDown', 'scrollPageUp', 'scrollPageDown', 'revealLine', 'createCursor', 'cursorUndo', 'cursorRedo', 'setSelection']);
      window.ids = ids;
      window.open_ = (side) => {
        const api = side === 'monaco' ? window.monaco : ferroedit;
        for (const id of ['monaco', 'ferroedit']) document.getElementById(id).style.display = id === side ? '' : 'none';
        window.editor?.dispose();
        window.model?.dispose();
        window.model = api.editor.createModel(text, 'plaintext');
        window.editor = api.editor.create(document.getElementById(side), { model: window.model });
        window.editor.focus();
        window.editor.setPosition({ lineNumber: 20, column: 12 });
      };
      window.answer = () => window.editor.getSelections().map(String).join(' ')
        + (window.model.getValue() === text ? '' : ` edited ${window.model.getValue().length}`);
    }, TEXT);
    const compare = async (name, act) => {
      const answers = [];
      for (const side of ['monaco', 'ferroedit']) {
        await page.evaluate((s) => window.open_(s), side);
        await act();
        answers.push(await page.evaluate(() => window.answer()));
      }
      cases++;
      if (answers[0] !== answers[1]) failures.push(`${name}: monaco=${answers[0]} ferroedit=${answers[1]}`);
    };
    for (const id of await page.evaluate(() => window.ids)) {
      await compare(id, () => page.evaluate((c) => window.editor.trigger('keyboard', c, {}), id));
    }
    for (const key of KEYS) {
      await compare(key, () => page.keyboard.press(key));
    }
    await browser.close();
  } finally {
    server.kill();
  }
  for (const failure of failures) console.log(failure);
  console.log(`commands: ${cases - failures.length} of ${cases} cases match Monaco`);
  process.exit(failures.length ? 1 : 0);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
