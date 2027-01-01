// Vendors pinned Monaco 0.58.0 ESM dependency closures into web/pinned/vs/.
//
// Milestone 8 ruling: pinned components (marked, DOMPurify, language
// workers, the diff engine) run unchanged, not reimplemented. Their ESM
// files use relative imports, so copying the transitive closure with the
// same layout under web/pinned/vs/ lets the browser load them exactly as
// shipped. Every copied file is byte-identical to the installed
// monaco-editor package; web/pinned/MANIFEST.json records sha256 per file.
//
// Usage: node scripts/vendor-pinned.cjs <entry> [<entry>...]
//   entries are paths under esm/vs, e.g. base/browser/markdownRenderer.js
// Existing vendored files are kept; the manifest is rewritten to cover the
// union of the requested closures and whatever is already vendored.
//
// The TypeScript worker is not vendored: web/rust-ts.worker.js stands in for it (milestone 11),
// and the tests read Monaco's from node_modules.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..');
const VS = path.join(ROOT, 'node_modules/monaco-editor/esm/vs');
const OUT = path.join(ROOT, 'web/pinned');
const entries = process.argv.slice(2);
if (!entries.length) {
  console.error('usage: node scripts/vendor-pinned.cjs <entry under esm/vs> [...]');
  process.exit(1);
}

const closure = new Set();
const stack = [...entries];
while (stack.length) {
  const rel = stack.pop();
  if (closure.has(rel)) continue;
  const full = path.join(VS, rel);
  if (!fs.existsSync(full)) {
    console.error(`missing pinned file: ${rel}`);
    process.exit(1);
  }
  closure.add(rel);
  if (!rel.endsWith('.js')) continue;
  const text = fs.readFileSync(full, 'utf8');
  for (const match of text.matchAll(/(?:from\s+|import\s+)['"](\.[^'"]+)['"]/g)) {
    stack.push(path.posix.normalize(path.posix.join(path.posix.dirname(rel), match[1])));
  }
}

let copied = 0;
for (const rel of closure) {
  const src = path.join(VS, rel);
  const dst = path.join(OUT, 'vs', rel);
  const bytes = fs.readFileSync(src);
  if (fs.existsSync(dst) && fs.readFileSync(dst).equals(bytes)) continue;
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.writeFileSync(dst, bytes);
  copied++;
}

// Manifest over everything vendored so far.
const files = {};
let totalBytes = 0;
function walk(dir, prefix) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const full = path.join(dir, entry.name);
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) walk(full, rel);
    else {
      const bytes = fs.readFileSync(full);
      files[rel] = {
        bytes: bytes.length,
        sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
      };
      totalBytes += bytes.length;
    }
  }
}
walk(path.join(OUT, 'vs'), 'vs');
// The diff engine (`@vscode/diff`) lives outside esm/vs, at
// esm/external/...; its closure lands in web/pinned/external/ by the
// same relative layout.
if (fs.existsSync(path.join(OUT, 'external'))) walk(path.join(OUT, 'external'), 'external');
const license = fs.readFileSync(path.join(ROOT, 'node_modules/monaco-editor/LICENSE'), 'utf8');
fs.writeFileSync(path.join(OUT, 'LICENSE.monaco'), license);
fs.writeFileSync(path.join(OUT, 'MANIFEST.json'), JSON.stringify({
  version: '0.58.0',
  source: 'node_modules/monaco-editor/esm/vs (pinned monaco-editor package)',
  fileCount: Object.keys(files).length,
  totalBytes,
  files,
}, null, 2) + '\n');
console.log(`vendored ${closure.size} files in closure (${copied} copied/updated); ${Object.keys(files).length} files total, ${totalBytes} bytes`);
