// Sources whose errors have quick fixes.
const strict = { strict: true, noUnusedLocals: true, noUnusedParameters: true, allowUnreachableCode: false, allowUnusedLabels: false };
const one = (name, source, options = strict, file = 'main.ts') => ({ name: `fix-${name}`, options, files: [[`file:///${file}`, source]] });
const many = (name, files, options = strict) => ({ name: `fix-${name}`, options, files: Object.entries(files).map(([f, s]) => [`file:///${f}`, s]) });

module.exports = () => [
  one('spelling', `
const counter = 1;
countr;
const o = { name: 'a', 'x-ray': 1 };
o.nmae;
o.xray;
let n: nubmer = 2;
namespace Space { export const value = 1; export type Kind = string; }
Space.valeu;
let k: Space.Knd;
class Base { render() {} total = 0 }
class Sub extends Base { override rendr() {} go() { this.totl; } }
class P { #secret = 1; static has(x: P) { return #secrt in x; } }
`),
  many('spelling-import', {
    'lib.ts': 'export const answer = 42;\nexport function helper() {}\n',
    'main.ts': "import { answr, helpr } from './lib';\nanswr; helpr;\n",
  }),
  one('spelling-jsx', `
declare namespace JSX { interface IntrinsicElements { label: { htmlFor?: string; className?: string }; div: { title?: string } } }
const a = <label for="x" class="y" />;
const b = <div titel="t" />;
`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('missing-const', `
x = 1;
for (y of [1, 2]) {}
for (z in {}) {}
[a, b] = [1, 2];
c = 1, d = 2;
`),
  one('this', `
class A { value = 1; static count = 0; #p = 2; get() { return value + count; } other() { return #p; } }
`),
  one('unused', `
import { unusedOne, unusedTwo } from './nowhere';
function f(a: number, b: number, c = 1) { return 1; }
const [x, y] = [1, 2];
const { p, q } = { p: 1, q: 2 };
let r = 1, s = 2;
r = 3;
let t = 0;
t++;
s;
function g<T, U>(v: number) { return v; }
function h<T, U>(v: T) { return v; }
class C { private z = 1; private m() {} constructor(private w: number) {} }
for (const u of [1]) {}
for (let i = 0; ; ) { break; }
try { } catch (e) { }
export function used(first: number, second: number) { return first; }
export const cb = [1].map((item, index) => 1);
type Unused<X> = string;
interface Alone {}
export type Infer<V> = V extends infer W ? 1 : 2;
`),
  many('unused-imports', {
    'lib.ts': 'export default 1;\nexport const a = 1, b = 2, c = 3;\n',
    'main.ts': "import def from './lib';\nimport other, { a } from './lib';\nimport { b, c } from './lib';\nimport * as ns from './lib';\nimport third, * as all from './lib';\nimport eq = require('./lib');\nexport const x = [a, c, third];\n",
  }),
  one('unused-params', `
export class K { run(used: number, extra: string) { return used; } }
export class L extends K { run(used: number) { return used; } constructor(n: number, m: number) { super(); } }
function cbk(e: number, f: number) { return e; }
[1].forEach(cbk);
export const fn = function (a: number, b: number) { return b; };
export function caller() { return helper(1, 2); }
function helper(q: number, r: number) { return q; }
`),
  one('unreachable', `
export function f(x: number) {
  if (x) { return 1; }
  return 2;
  const after = 1;
  after;
}
export function g() { while (false) { x(); } return; x(); }
declare function x(): void;
export function h(a: boolean) { if (false) x(); if (false) { x(); } else { x(); } if (true) x(); else x(); }
`),
  one('label', `
export function f() {
  unused: for (;;) { break; }
  other:
  while (true) { break; }
}
`),
  one('nan', `
export const f = (x: number) => [x === NaN, x !== NaN, NaN == x, x != NaN];
`),
  one('extends-interface', `
interface I { a: number }
interface J { b: number }
class K {}
export class A extends I { a = 1 }
export class B extends I implements J { a = 1; b = 2 }
`),
  one('property-assignment', `
export const v = 1;
export const o = { v = 2 };
`),
  one('call-parentheses', `
export class C { get ready() { return true; } check() { return false; } }
export function f(c: C) { if (c.check) { return 1; } c.ready(); return c.check ? 2 : 3; }
declare function g(): boolean;
export const h = g && 1;
if (g) {}
`),
  one('bigint', `
export const big = 9007199254740993;
`),
  one('await', `
declare const v: number;
export async function f() { await v; const a = (await v).toFixed(); const b = new (await Date)(); (await [v]).map(String); return [a, b]; }
`),
  one('missing-await', `
declare function load(): Promise<number>;
declare function list(): Promise<{ name: string; run(): void }>;
declare function factory(): Promise<() => void>;
declare function takes(n: number): void;
export async function a() {
  const x = load();
  x + 1;
  const y = load();
  takes(y);
  takes(load());
  const z = load(), w = load();
  z * w;
  const item = list();
  item.name;
  list().name
  list().run();
  factory()();
  const f = factory();
  f();
  new f();
  for (const v of load()) {}
  return load() - 1;
}
export const b = async () => { const q = load(); if (q) {} return q.toFixed(); };
`),
  one('await-in-sync', `
declare const p: Promise<number>;
export function a() { await p; }
export function b(): number { return await p; }
export const c = () => { await p; };
export const d = <T,>(x: T): Promise<T> => { await p; return x; };
export const e: () => string = () => { await p; return ''; };
export class K { m() { await p; } static s<T>(t: T): T { await p; return t; } }
export const g = function () { for await (const v of [p]) {} };
`),
  one('check-js', `
// @ts-check
/** @type {number} */
const n = 'one';
export function f(/** @type {string} */ s) { return s.toFixed() + n; }
const t = \`a \${n.foo} b\`;
  n.bar; /* n.baz */ n.qux;
`, { allowJs: true }, 'main.js'),
  one('check-js-option', `
/** @type {string} */
const s = 1;
export class C { m() {
    s.nothing;
} }
`, { allowJs: true, checkJs: true }, 'main.js'),
  one('convert-unknown', `
declare const n: number;
declare const s: string | number;
export const a = n as string;
export const b = <string>n;
export const c = (n + 1) as string;
`),
  one('declare-property', `
class Base { a: number = 1; b = 'x'; }
export class Sub extends Base { a: 1; readonly b: 'y'; }
`, { strict: true, useDefineForClassFields: true }),
  one('decorators', `
declare function dec(): (target: any) => void;
declare function other(x: number): any;
@dec
export class A {}
@other(1) + 1
export class B {}
`, { strict: true, experimentalDecorators: true }),
  one('nameless-params', `
export type F = (string, number?) => void;
export type G = (...number) => void;
export interface H { m(boolean): void }
`),
  one('indexed-access', `
interface Person { age: number }
export const a: Person.age = 1;
`),
  one('override', `
declare const d: any;
abstract class Base { a() {} static b() {} c = 1; abstract e(): void; d() {} }
export class Sub extends Base {
  a() {}
  static b() {}
  public c = 2;
  e() {}
  override zzz() {}
  @d d() {}
  constructor(public readonly a2: number) { super(); }
}
export class None { override f() {} public override g = 1; }
`, { strict: true, noImplicitOverride: true, experimentalDecorators: true }),
  one('index-signature', `
declare const o: { [k: string]: number };
declare const p: { [k: string]: { [k: string]: number } } | undefined;
o.foo; p?.bar.baz;
`, { strict: true, noPropertyAccessFromIndexSignature: true }),
  one('tuple', `
export type T = [a: number?, b: ...string[], c: (boolean)?];
`),
  one('comma', `
export const o = { a: 1; b: 2 };
export const l = [1; 2];
`),
  one('missing-new', `
class C { constructor(public x = 1) {} }
export const a = C();
export const b = C(2);
`),
  one('missing-typeof', `
export type M = import('./main');
`),
  one('class-initialization', `
class K {}
class N { constructor(x: number) {} }
export class A {
  s: string;
  n: number
  private readonly b: boolean;
  u: 'a' | 'b';
  t: true;
  k: K;
  nn: N;
  arr: number[];
  fn: () => void;
  o?: string;
  big: 10n;
  obj: { a: 1 };
}
`, { strict: true, target: 99 }),
  many('import-new', {
    'lib.ts': "export const alpha = 1;\nexport const beta = 2;\nexport const Gamma = 3;\nexport default function delta() {}\nexport class Thing {}\nexport interface Shape { a: number }\n",
    'main.ts': "alpha;\ndelta();\nconst t = new Thing();\nlet s: Shape;\n",
  }),
  many('import-existing', {
    'lib.ts': "export const alpha = 1;\nexport const beta = 2;\nexport const Gamma = 3;\nexport default function delta() {}\nexport class Thing {}\nexport interface Shape { a: number }\n",
    'other.ts': "export const omega = 1;\n",
    'main.ts': "import { beta } from './lib';\nimport { omega } from './other';\n\nalpha; Gamma; delta(); Thing; beta + omega;\n",
  }),
  many('import-multiline', {
    'lib.ts': "export const alpha = 1;\nexport const beta = 2;\nexport const Gamma = 3;\nexport default function delta() {}\nexport class Thing {}\nexport interface Shape { a: number }\n",
    'main.ts': "import {\n  beta,\n  Gamma\n} from \"./lib\";\nbeta; Gamma; alpha; Thing;\n",
  }),
  many('import-namespace', {
    'lib.ts': "export const alpha = 1;\nexport const beta = 2;\nexport const Gamma = 3;\nexport default function delta() {}\nexport class Thing {}\nexport interface Shape { a: number }\n",
    'main.ts': "import * as lib from './lib';\nalpha; lib.beta;\nlet s: Shape;\n",
  }),
  many('import-default-only', {
    'lib.ts': "export const alpha = 1;\nexport const beta = 2;\nexport const Gamma = 3;\nexport default function delta() {}\nexport class Thing {}\nexport interface Shape { a: number }\n",
    'main.ts': "import delta from './lib';\ndelta(); alpha;\n",
  }),
  many('import-nested', {
    'a/b/deep.ts': "export const deep = 1;\n",
    'a/index.ts': "export const top = 1;\nexport * from './b/deep';\n",
    'a/c/main.ts': "// A comment about the file.\n\ndeep; top;\n",
    'z.ts': "export const zed = 1;\n",
    'a/c/two.ts': "'use strict';\nzed;\n",
  }),
  many('import-ambient', {
    'globals.d.ts': "declare module 'pkg' { export function helper(): void; export const other: number; }\n",
    'main.ts': "/// <reference path=\"./globals.d.ts\" />\nhelper();\nimport { other } from 'pkg';\nother;\n",
  }),
  many('import-header', {
    'lib.ts': "export const alpha = 1;\n",
    'main.ts': "/**\n * A file.\n */\n\n// About x.\nconst x = alpha;\n",
  }),
  many('import-pinned', {
    'lib.ts': "export const alpha = 1;\n",
    'main.ts': "#!/usr/bin/env node\n/*! license */\nconst x = alpha;\n",
  }),
  many('import-twice', {
    'one.ts': "export const same = 1;\n",
    'deep/er/two.ts': "export const same = 2;\nexport type Kind = string;\n",
    'main.ts': "import { type Kind } from './deep/er/two';\nconst k: Kind = '';\nsame;\n",
  }),
  many('import-types', {
    'lib.ts': "export type A = 1;\nexport const b = 1;\n",
    'main.ts': "import type { A } from './lib';\nimport * as z from './lib';\nlet a: A; b;\n",
  }),
  many('import-unsorted', {
    'b.ts': "export const bee = 1;\n",
    'd.ts': "export const dee = 1;\nexport const Dot = 1;\n",
    'f.ts': "export const eff = 1;\n",
    'main.ts': "import { eff } from './f';\nimport { bee } from './b';\nimport {Dot} from './d';\ndee; bee; eff; Dot;\n",
  }),
  many('import-folder', {
    'util/index.ts': "export function format() {}\n",
    'main.ts': "format();\n",
    'x/y/z.ts': "format();\n",
  }),
  many('import-sorted', {
    'b.ts': "export const bee = 1;\n",
    'd.ts': "export const dee = 1;\n",
    'f.ts': "export const eff = 1;\n",
    'main.ts': "import { bee } from './b';\nimport { eff } from './f';\ndee; bee; eff;\n",
  }),
  one('infer-constructor', `class P { x; constructor(a, b) { this.x = a + b; } }\nnew P(1, 2);\nnew P(3, 4);\n`),
  one('infer-shapes', `function f(a, b, ...rest) { a.push(1); b.name.length; rest[0] + 1; }\nf([1], { name: "n" }, 2, 3);\nfunction g(cb, s) { cb(1, "x").then((v) => v); s.charAt(0); }\nlet total; total = 1; total++;\nconst items = []; items.push("a");\nfunction h(o) { o[0] = 1; o["k"]; return o in {}; }\nclass Q { value; set v(x) { this.value = x; } get w() { return 1; } m() { this.v = 2; this.value.toFixed(); } }\nconst arrow = x => x * 2; arrow(1);\n`),
  many('infer-js', {
    'main.js': "function f(a, b) { a.toFixed(); b.push(1); }\nf(1);\n\n  function g(x) { return x * 2; }\ng(2);\nconst h = v => v.length;\nh('a');\nlet n;\nn = 1;\nclass C {\n  constructor() { this.q = 1; }\n  get z() { return this.q; }\n  m(p) { p.name.trim(); }\n}\n",
  }),
  many('infer-js-indented', {
    'main.js': "class C {\n    m(p) { p.toFixed(); }\n}\nnew C().m(1);\n function g(x) { return x * 2; }\ng(2);\nfunction outer() {\n\tfunction inner(y) { y.push(1); }\n  inner([]);\n      let z;\n      z = 1;\n}\n",
  }),
  one('derived-super', `class A { constructor(a) {} }\nclass B extends A { x; constructor() { this.x = 1; } }\nclass C extends A { y; constructor() { this.y = 2; super(1); } }\nclass D extends Object { constructor() {} }\n`),
  one('implements', `interface Shape { area(): number; readonly name: string; kind?: "a" | "b"; resize<T>(by: T, ...rest: number[]): this; [key: string]: unknown; }\nclass Square implements Shape { }\nabstract class Base { abstract run(x: number): void; protected abstract count: number; abstract get size(): number; }\nclass Impl extends Base {}\n`),
  one('params', `function f(a: number) {}\nf(1, "two", true);\nfunction g(a: string, b: number) {}\ng("x");\nclass C { m() {} }\nnew C().m(1);\n`),
  one('small-fixes', `await 1;\nfunction r(): Promise<number> { return 1; }\nasync function s(): number { return 1; }\ninterface I<T extends string> {}\nfunction t<K>(k: I<K>) {}\ntype A = { a?: number };\nconst a: A = { a: undefined };\nnew Promise((resolve) => resolve());\nfunction u() { await 2; }\nlet v: number = null;\nlet w: Array.<number>;\nlet x: ?string;\nfor (i of [1]) {}\n`),
  many('module-fixes', {
    'lib.ts': "export default class D {}\nexport interface T { a: number }\nexport const v = 1;\n",
    'main.ts': "import D, { T } from './lib';\nimport * as lib from './lib';\nnew lib();\nexport { T };\nconst x = require('./lib');\n",
  }),
  many('jsdoc-js', {
    'main.js': "/** @typedef {{ a: number }} Foo */\n/**\n * @param {number} b\n */\nfunction f(a) { return a; }\n/** @type {number} */\nvar y;\nfunction Animal(name) { this.name = name; }\nAnimal.prototype.speak = function () {};\nconst fs = require('./lib');\nmodule.exports = { f };\n",
    'lib.js': "exports.a = 1;\n",
  }),
  one('jsdoc-ts', `/** @type {number} */\nlet a;\n/** @param {string} b\n * @returns {void} */\nfunction f(b) {}\n`),
  one('implements-more', `interface A { a: string; m(x?: number, ...y: string[]): void; o?: () => Promise<this>; [n: number]: string }\ninterface B<T> { get(): T; set(value: T): void; readonly list: T[]; }\nclass C implements A, B<number> {\n  constructor(public z: number) {}\n}\nclass D implements B<string> {\n  own = 1;\n}\ndeclare class E { static s: number; private p; protected q: string; r(): any }\nclass F implements E {}\nabstract class G<T> { protected abstract get v(): T; abstract set v(x: T); public abstract f<U extends T>(u: U): U; }\nclass H extends G<string> { }\nconst I = class extends G<number> {};\n`),
  one('params-more', `function add(a: number, b?: string) {}\nadd(1, "x", true, [1]);\nconst obj = { deep: { flag: false } };\nfunction one() {}\none(obj.deep.flag, obj["deep"], 2);\nfunction over(a: string): void;\nfunction over(a: any) {}\nover("a", 1);\nconst arrow = (x: number) => x;\narrow(1, "y");\n`),
  one('jsdoc-annotate', `/** @type {?number} */\nlet a;\n/**\n * @template T\n * @param {T} x\n * @param {...String} rest\n * @returns {Object<string, T>}\n */\nfunction f(x, ...rest) { return {}; }\n/** @param {function(number, *): void} cb @param {{ a: number, b: Array }} o */\nconst g = (cb, o) => {};\n/** @param {number=} n */\nconst h = n => n;\nclass C { /** @type {promise} */ p; /** @return {!Object} */ m() { return {}; } }\n`),
  many('require-ts', {
    'lib.ts': 'export const a = 1;\nexport const b = 2;\n',
    'main.ts': "const lib = require('./lib');\nconst { a, b: c } = require(\"./lib\");\nconst { b } = require(`./lib`)\nconst x = require('./lib'), y = 1;\nlet { a: d = 1 } = require('./lib');\n",
  }),
  one('typedef', `/** @typedef {{ a: number, b?: string }} Foo */\n/** @typedef {string | number} Id */\n/**\n * Some words.\n * @typedef {Object} Options\n * @property {string} name the name\n * @property {number=} count\n * @property {Object} nested\n * @property {boolean} nested.on\n */\n/**\n * @typedef {number} A\n * @typedef {Array<String>} B\n */\nclass C {\n  /** @typedef {(x: number) => void} Handler */\n  m() {}\n}\n`),
  one('typedef-literal', `function a() {}\n\n/**\n * @typedef {Object} Options\n * @property {string} name the name\n * @property {number} [count]\n * @property {Object} nested\n * @property {boolean} nested.on\n * @property {{ x: number; y: string }} point\n */\n`),
  one('typedef-text', `const v = 1;\n/**\n * Some words.\n * @typedef {{\n *   a: number,\n *   b: string\n * }} Shape\n */\n`),
  one('typedef-indented', `namespace N {\n  export const v = 1;\n  /** @typedef {(x: number) => void} Handler */\n}\n`),
  one('overloads', `interface A { m(x: string): void; m(x: number, y?: boolean): string; n(): 1; n(a: 2, ...b: 3[]): 4; }\nclass C implements A {}\nclass D implements A { other() {} }\n`),
  one('overloads-abstract', `abstract class B { abstract f(a: string): string; abstract f(b: number): number; protected abstract g<T>(t: T): T; protected abstract g(): void; }\nclass C extends B {}\nabstract class O { abstract h(a?: string): void; abstract h(): any; }\nclass D extends O {}\n`, { strict: true, noImplicitOverride: true }),
  one('overloads-declare', `interface A { m(x: string): void; m(x: number): void; s(): void; p: number }\ndeclare class C implements A {}\n`),
  many('overloads-ambient', {
    'lib.d.ts': 'interface L { m(a: string): string; m(a: string, b: number, ...c: any[]): number; q(x: 1, y: 2): void; q(x?: 3): void; o?(a: 1): void; o?(b: 2): void; }\ndeclare abstract class R { abstract z(a: string): void; abstract z(b: any): void; }\n',
    'main.ts': 'class C implements L {}\nclass D extends R {}\n',
  }),
  one('overloads-mixed', `interface A { m(a: string): void }\ninterface B extends A { m(a: number): void; m(a: any): void }\nclass C implements B {}\ntype U = { u: ((a: string) => void) | ((b: number) => void) };\nclass E implements U {}\nclass K { k(a: string): void; k(a: number): void; k(a: any) {} }\nclass F implements K {}\n`),
  one('jsdoc-literal', `/**\n * @param {Object} o\n * @param {string} o.a\n * @param {number=} o.b\n * @param {Object} [o.c]\n * @param {boolean} o.c.d\n * @param {?string} [o.e]\n */\nfunction f(o) {}\n/**\n * @param {Object[]} list\n * @param {string} list[].x\n */\nfunction g(list) {}\n/**\n * @param {Object=} p\n * @param {Object} p.q\n * @param {function(string): void} p.q.r\n * @returns {Object}\n */\nconst h = (p) => p;\n`),
  one('member-comments', `function create(context) {\n  context.report({\n    node: 1,\n    // Intentionally using loc instead\n    loc: 2, /* after */\n  });\n}\ninterface A { /** doc */ x: number; // trail\n  // lead\n  m(): void }\nclass C implements A {}\n`),
  one('member-comments-js', `function create(context) {\n  context.report({\n    node: null, // Intentionally using loc instead\n    loc: 2,\n    fix(fixer) { return fixer; },\n  });\n}\ncreate({ report() {} });\n`, { allowJs: true, checkJs: true, strict: false }, 'main.js'),
  one('es-module-lines', "const a = require('a');\nfunction f(x, y) {\n  if (x && // first\n    /*\n     * block\n     */\n\n\n    y) {}\n  if (x\n\n\n    || y) {}\n  return x // why\n    ? y\n\n\n    : a\n\n\n    .b\n    .c(x &&\n\n      // own\n      y, x && /* c */ y);\n}\nmodule.exports = f;\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('es-module-lines-object', "const x = require('x');\nmodule.exports = {\n  a: x\n\n    && x,\n  b: function () { return x // t\n    // u\n    + 1; },\n};\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('jsx-attributes', `declare namespace JSX { interface Element {} interface IntrinsicElements { div: { a: string; b: number; c?: boolean; d: boolean; e: string[]; 'f-g': "x" | "y"; h: null } } }\nconst one = <div />;\nconst two = <div a="1"></div>;\ndeclare const rest: { b: number };\nconst three = <div {...rest} />;\nfunction App(p: { on: (x: number) => void; o: { p: number; q: { r: string } } }) { return <div {...rest} a="" d e={[]} h={null} />; }\nconst four = <App />;\nconst five = <App\n  on={() => {}}\n/>;\n`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('jsx-layouts', `declare namespace JSX { interface Element {} interface IntrinsicElements { p: any } }\nenum Color { Red, Green }\nclass Plain {}\nclass Needs { constructor(a: number) {} }\ninterface Props { color: Color; made: Plain; other: Needs; pair: [number, string]; big: 10n; t: \`a\${string}\`; u?: string; v: undefined | number; w: () => void; k: { (): number }; x: Date; children?: any }\nfunction C(p: Props) { return <p />; }\nconst a = (\n  <C\n    u="1"\n    v={2}\n  />\n);\nfunction D(p: { a: number; b: string; on(x: string): void }) { return <p />; }\nconst b = <D></D>;\nconst c = <D\n  {...{ a: 1 }}\n  b="" />;\nconst d = <p>\n  <D a={1} />\n</p>;\n`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('value-kinds', `enum Color { Red, Green }\nenum Named { A = 'a' }\nclass Plain {}\nabstract class Base {}\ninterface Wanted { color: Color; named: Named; made: Plain; base: Base; pair: [number, string]; big: 10n; t: \`a\${string}\`; v: undefined | number; k: { (): number }; x: Date; n: null; 'a b': number; deep: { g: <T>(t: T, ...r: T[]) => T; h(this: Window, o?: number): asserts o } }\nconst w: Wanted = {};\nfunction f(): Wanted { return {}; }\nconst list: Wanted[] = [{ n: null }];\n`),
  one('missing-async', `interface F { (): Promise<number> }\nconst f: F = () => { return 1; };\nfunction g(h: () => Promise<void>) {}\ng(function () {});\nconst o: { m(): Promise<string> } = { m() { return "a"; } };\ng((): void => {});\n`),
  many('type-only', {
    'lib.ts': 'export interface T { a: number }\nexport type U = string;\nexport const v = 1;\nexport default class D {}\n',
    'main.ts': "import { T, v } from './lib';\nimport D, { U } from './lib';\nexport { T };\nexport { U, v };\nconst x: T = { a: v };\nlet y: U; new D();\n",
  }, { strict: true, isolatedModules: true, verbatimModuleSyntax: true, module: 99 }),
  many('type-only-decorated', {
    'lib.ts': 'export default class A {}\nexport interface I { a: number }\n',
    'main.ts': "import type D, { I } from './lib';\nimport type E, * as ns from './lib';\nlet x: D; let y: I; let z: E; let w: ns.I;\n",
  }, { strict: true, module: 99 }),
  one('literal-mapped', `type K = "a" | "b";\ninterface I { [key in K]: number; }\ntype J = { [K]: string; x: number };\nlet v: { [P in keyof I]: I[P] };\ninterface N { "a" | "b": number }\n`),
  one('implicit-this', `class C { n = 1; m() { [1].forEach(function (x) { this.n += x; }); function inner() { return this.n; } const q = function () { return this; }; } }\nfunction top() { this.x = 1; }\n`),
  many('not-exported', {
    'lib.ts': 'const a = 1;\nfunction b() {}\ninterface C {}\nexport const d = 1;\nexport {};\nclass E {}\n',
    'main.ts': "import { a, b, C, E } from './lib';\na; b; let c: C; new E();\n",
  }),
  one('return-value', `function a(): number { 1 + 2 }\nfunction b(): { x: number } { x: 1 }\nconst c: () => number = () => { 5 };\nfunction d(f: () => string) {}\nd(() => { "s" });\nconst e = (): number => ({ 1 });\n`),
  many('cannot-find-module', {
    'main.ts': "import a from 'nope';\nimport b from './nope';\nimport React from 'react';\nconst c = require('lodash');\n",
  }),
  one('super-first', `class A { constructor() {} m() {} }\nclass B extends A { x: number; constructor() { this.x = 1; this.m(); super(); } }\nclass C extends A { constructor() { super.m(); super(); } }\n`),
  one('jsx-chars', `declare namespace JSX { interface Element {} interface IntrinsicElements { p: any } }\nconst a = <p>a > b and } c</p>;\nconst b = <p>\n  x } y > z\n</p>;\n`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('jsx-fragment', `declare namespace JSX { interface Element {} interface IntrinsicElements { p: any; a: any } }\nconst x = <p></p><a></a>;\nfunction f() {\n  return (\n    <p>1</p>\n    <p>2</p>\n  );\n}\n`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('unmatched-parameter', `/**\n * @param {number} a\n * @param {string} c\n */\nfunction f(a, b) {}\n/**\n * @param x\n * @param y\n */\nfunction g(x) {}\n/** @param {number} zz */\nfunction h() {}\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('override-accessor', `class A { get x() { return 1; } y = 2; }\nclass B extends A { x = 3; get y() { return 1; } set y(v: number) {} }\n`, { strict: true, useDefineForClassFields: true, target: 99 }),
  many('import-syntax', {
    'lib.d.ts': 'declare function f(): void;\nexport = f;\n',
    'main.ts': "import * as f from './lib';\nimport g = require('./lib');\nf();\nnew g();\n",
  }, { strict: true, module: 1, esModuleInterop: true }),
  many('default-import', {
    'lib.ts': 'declare function f(): void;\nexport default f;\n',
    'main.ts': "import * as f from './lib';\nf();\nimport h = require('./lib');\nh();\n",
  }, { strict: true, module: 1, esModuleInterop: true }),
  one('decorator-metadata', `declare function d(a: any, b: any): void;\nimport { T } from './lib';\nclass C { @d x: T; @d m(y: T): T { return y; } }\n`, { strict: false, experimentalDecorators: true, emitDecoratorMetadata: true, isolatedModules: true, module: 99 }),
  many('resolution-mode', {
    'lib.d.mts': 'export interface T {}\n',
    'main.ts': "import type { T } from './lib.mjs';\nlet x: T;\n",
  }, { strict: true, module: 100 }),
  many('es-module', {
    'main.js': "const fs = require('fs');\nconst { a, b: c } = require('./lib');\nrequire('side');\nconst d = require('./lib').d;\nexports.x = function () {};\nmodule.exports.y = 2;\nexports.z = class {};\n",
  }, { allowJs: true, checkJs: true }),
  many('es-module-default', {
    'main.js': "var path = require(\"path\");\nfunction f() {}\nmodule.exports = { f, g: 1, h() {}, i: class {} };\n",
  }, { allowJs: true, checkJs: true }),
  one('es6-class', `function Animal(name) { this.name = name; }\n/** Speaks. */\nAnimal.prototype.speak = function (s) { return s; };\nAnimal.prototype.walk = () => 1;\nAnimal.create = function () { return new Animal(); };\nAnimal.count = 0;\nvar Dog = function () {};\nDog.prototype = { bark() {}, wag: function () {} };\n`, { allowJs: true, checkJs: true }, 'main.js'),
  one('to-async', `declare function get(): Promise<{ json(): Promise<number> }>;\nfunction a() { return get().then(r => r.json()).then(n => n + 1); }\nfunction b() { return get().then(r => { console.log(r); }).catch(e => { console.error(e); }).finally(() => {}); }\nconst c = () => { get().then(async (res) => await res.json()); };\nfunction d(): Promise<void> { return Promise.all([get(), get()]).then(([x, y]) => {}); }\n`),
  one('nested-values', `const a: { b: { c: number; d: string }; e: {}; f: number[] } = {};\nfunction g(x: { on: (n: number) => string; m(): void }) {}\ng({});\n`),
  one('optional-undefined', `interface P { a?: number; b?: string | boolean; c: { d?: P } }\nconst p: P = { c: {} };\nlet u: undefined;\np.a = undefined;\np.b = u;\nconst q: P = { a: undefined, c: {} };\nfunction f(x: P) {}\nf({ a: u, c: {} });\nclass K { z?: number }\nnew K().z = undefined;\n`, { strict: true, exactOptionalPropertyTypes: true }),
  one('const-let', `
export function f() { const count = 0, other = 1; count = 1; other++; return [count, other]; }
`),
];
