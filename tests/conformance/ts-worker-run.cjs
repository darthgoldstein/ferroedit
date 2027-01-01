// The Rust TypeScript worker against the pinned one, through Monaco's worker API, with each
// request's time.
//
//   node tests/conformance/ts-worker-run.cjs [filter]
const path = require('node:path');
const { spawn } = require('node:child_process');
const { chromium } = require('playwright');
const { serverReady } = require('./server.cjs');

const ROOT = path.resolve(__dirname, '../..');
const PORT = Number(process.env.PORT || 8797);
const FILTER = process.argv[2] || '';

const SHAPES = `/** A shape on the canvas. */
export interface Shape {
  readonly name: string;
  area(scale?: number): number;
}
export class Circle implements Shape {
  name = 'circle';
  constructor(private radius: number) {}
  area(scale = 1) { return Math.PI * (this.radius * scale) ** 2; }
}
/**
 * The largest of some shapes.
 * @param shapes - the shapes to compare
 */
export function largest<T extends Shape>(...shapes: T[]): T | undefined {
  return shapes.sort((a, b) => b.area() - a.area())[0];
}
`;

const cases = [
  {
    name: 'modules',
    language: 'typescript',
    files: {
      'shapes.ts': SHAPES,
      'main.ts': `import { Circle, largest, Shape } from './shapes';
const circles = [new Circle(1), new Circle(2)];
const big = largest(...circles);
big?.area(2).toFixed(1);
const names: string[] = circles.map((c) => c.name);
let total: number = 'none';
function sum(values: number[]) { return values.reduce((a, b) => a + b, 0); }
sum([1, 2, 3], 4);
document.querySelector('canvas')?.getContext('2d');
`,
    },
  },
  {
    name: 'options',
    language: 'typescript',
    options: { allowNonTsExtensions: true, target: 99, outFile: 'o.js', module: 1, checkJs: true, lib: ['es2020', 'nope'], paths: { 'a*b*': 'x' }, declaration: true },
    files: { 'main.ts': 'export const a: number = 1;\n' },
  },
  {
    // `noEmitOnError` answers with the errors in place of the output.
    name: 'emit-blocked',
    language: 'typescript',
    options: { allowNonTsExtensions: true, target: 99, noEmitOnError: true },
    files: { 'main.ts': 'interface I { a: string }\nconst a: number = "";\nconst i: I = {};\n', 'clean.ts': 'export const b = 1;\n' },
  },
  {
    name: 'javascript',
    language: 'javascript',
    options: { allowNonTsExtensions: true, checkJs: true, allowJs: true, target: 99 },
    files: {
      'main.js': `// @ts-check
/** @param {string} name */
function greet(name) { return 'hello ' + name.toUpperCase(); }
greet(3);
const counts = {};
counts.total = 1;
class Box { constructor() { this.items = []; } add(x) { this.items.push(x); } }
new Box().add(counts.total);
var promise = new Promise((resolve) => resolve(1));
promise.then((v) => v.toFixed());
`,
    },
  },
  {
    name: 'extra-libs',
    language: 'typescript',
    extraLibs: { 'file:///globals.d.ts': 'declare namespace app { function log(message: string): void; const version: number; }\n' },
    files: { 'main.ts': `app.log(app.version);\napp.lo\ninterface Options { verbose?: boolean }\nconst o: Options = { verbos: true };\n` },
  },
  {
    // About 600 lines, then ten edits at its end.
    name: 'typing',
    language: 'typescript',
    every: 1000,
    edits: 10,
    files: {
      'shapes.ts': SHAPES,
      'main.ts': "import { Circle, largest } from './shapes';\n" + Array.from({ length: 100 }, (_, i) => `export function step${i}(sizes: number[]): string {
  const circles = sizes.map((size) => new Circle(size + ${i}));
  const big = largest(...circles);
  return big ? big.area().toFixed(2) : 'none';
}
`).join(''),
    },
  },
  {
    name: 'quick-fixes',
    language: 'typescript',
    options: { allowNonTsExtensions: true, target: 99, strict: true, noUnusedLocals: true, noUnusedParameters: true },
    files: {
      'main.ts': `import { largest, Circle } from './nowhere';
const counter = 1;
countr;
x = 1;
class A { value = 1; get() { return value; } }
export function f(unused: number) { const count = 0; count = 1; return 2; dead(); }
declare function dead(): void;
export const big = 9007199254740993;
`,
    },
  },
  {
    // Nesting as deep as generated code has it, for the recursion of every request.
    name: 'deep',
    language: 'typescript',
    every: 400,
    files: {
      'main.ts': `const text = 'a'${" + 'a'".repeat(200)};
const calls = Promise.resolve(1)${'.then((x) => x + 1)'.repeat(100)};
const nested = ${'[{ a: '.repeat(60)}1${' }]'.repeat(60)};
const grouped = ${'('.repeat(200)}1${')'.repeat(200)};
function choose(n: number): string {
  ${Array.from({ length: 400 }, (_, i) => `if (n === ${i}) { return '${i}'; } else `).join('')}{ return ''; }
}
`,
    },
  },
  {
    name: 'syntax-errors',
    language: 'typescript',
    files: { 'main.ts': `const x = ;\nfunction f( {\n  return 1\n}\nclass C { m() { if (true) }\n` },
  },
];

// The quick fixes the port has, as ts-check-run.cjs lists them.
const PORTED = ['addMissingConst', 'fixNaNEquality', 'extendsInterfaceBecomesImplements', 'fixPropertyAssignment',
  'forgottenThisPropertyAccess', 'unusedIdentifier', 'fixUnreachableCode', 'fixUnusedLabel', 'fixMissingCallParentheses', 'spelling',
  'useBigintLiteral', 'removeAccidentalCallParentheses', 'removeUnnecessaryAwait', 'fixConvertConstToLet',
  'addMissingAwait', 'addMissingAwaitToInitializer', 'fixAwaitInSyncFunction', 'disableJsDiagnostics',
  'addConvertToUnknownForNonOverlappingTypes', 'addMissingDeclareProperty', 'addMissingInvocationForDecorator', 'wrapDecoratorInParentheses',
  'addNameToNamelessParameter', 'correctQualifiedNameToIndexedAccessType', 'fixOverrideModifier', 'fixNoPropertyAccessFromIndexSignature',
  'fixIncorrectNamedTupleSyntax', 'addMissingNewOperator', 'fixAddModuleReferTypeMissingTypeof', 'fixExpectedComma', 'strictClassInitialization', 'import', 'fixMissingMember', 'fixMissingFunctionDeclaration',
  'fixMissingProperties', 'inferFromUsage', 'addEmptyExportDeclaration',
  'constructorForDerivedNeedSuperCall', 'fixReturnTypeInAsyncFunction', 'addVoidToPromise', 'jdocTypes', 'addMissingConstraint',
  'fixClassIncorrectlyImplementsInterface', 'fixClassDoesntImplementInheritedAbstractMember',
  'addMissingParam', 'addOptionalParam', 'annotateWithTypeFromJSDoc',
  'requireInTs', 'convertTypedefToType', 'addOptionalPropertyUndefined',
  'fixMissingAttributes', 'useDefaultImport', 'wrapJsxInFragment', 'fixInvalidJsxCharacters_htmlEntity', 'fixInvalidJsxCharacters_expression', 'convertToTypeOnlyExport', 'convertToTypeOnlyImport', 'splitTypeOnlyImport', 'fixImportNonExportedMember'];
for (const c of cases) c.ported = PORTED;

async function main() {
  const server = spawn('python3', ['-m', 'http.server', String(PORT), '--directory', ROOT], { stdio: 'ignore' });
  await serverReady(PORT);
  const browser = await chromium.launch({ args: ['--no-sandbox'] });
  let failed = 0;
  let compared = 0;
  const times = {};
  try {
    const sides = {};
    for (const side of ['pinned', 'rust']) {
      const context = await browser.newContext();
      const page = await context.newPage();
      page.on('pageerror', (e) => console.error(`${side} page error:`, e.message));
      page.on('console', (m) => { if (m.type() === 'error') console.error(`${side} console:`, m.text().slice(0, 300)); });
      page.on('worker', (w) => w.on('console', (m) => { if (m.type() === 'error') console.error(`${side} worker:`, m.text().slice(0, 600)); }));
      await page.goto(`http://localhost:${PORT}/tests/conformance/ts-worker-page.html?side=${side}`);
      await page.waitForFunction(() => window.ready, null, { timeout: 30000 });
      sides[side] = [];
      for (const c of cases.filter((c) => c.name.includes(FILTER))) {
        const { out, timings } = await page.evaluate((c) => window.run(c), c);
        sides[side].push([c.name, out]);
        for (const [label, ms] of timings) ((times[label] ??= {})[side] ??= []).push(ms);
      }
      await context.close();
    }
    sides.pinned.forEach(([name, expected], i) => {
      const actual = sides.rust[i][1];
      let shown = 0;
      expected.forEach(([label, value], j) => {
        compared++;
        const got = actual[j]?.[1];
        if (JSON.stringify(got) !== JSON.stringify(value)) {
          failed++;
          if (shown++ < 6) {
            console.log(`FAIL ${name}: ${label}`);
            console.log('  pinned: ' + JSON.stringify(value)?.slice(0, 600));
            console.log('  rust:   ' + JSON.stringify(got)?.slice(0, 600));
          }
        }
      });
      console.log(`${name}: ${shown ? `${shown} differ` : 'all answers match'}`);
    });
    console.log(`ts-worker: ${compared - failed} of ${compared} answers match the pinned worker`);
    const median = (a) => { const s = [...a].sort((x, y) => x - y); return s.length ? s[Math.floor(s.length / 2)] : 0; };
    console.log('time per request, median and max (ms):');
    for (const [label, by] of Object.entries(times)) {
      console.log(`  ${label.padEnd(12)} pinned ${median(by.pinned).toFixed(1)} / ${Math.max(...by.pinned).toFixed(0)}   rust ${median(by.rust).toFixed(1)} / ${Math.max(...by.rust).toFixed(0)}`);
    }
  } finally {
    await browser.close();
    server.kill();
  }
  process.exit(failed ? 1 : 0);
}
main().catch((e) => {
  console.error(e);
  process.exit(1);
});
