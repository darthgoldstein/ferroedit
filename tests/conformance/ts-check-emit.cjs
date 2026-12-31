// Cases of the JavaScript a file is written as: the constructs that are more than removed types,
// and the programs of the other checks under the options that change what is written.
const one = (name, source, options, ext = 'ts') => ({ name, files: [[`file:///main.${ext}`, source]], options });

const written = {
  'types': 'interface I { a: string }\ntype T = I | null;\nlet v: T = null;\nfunction f<U>(this: I, a?: U, b: number = 1, ...c: any[]): asserts a is U {}\nconst x = <any>v as unknown satisfies object;\nconst y = v!!.a!;\nconst z = (v as any).a, w = (<I>v).a;\nabstract class A<T> extends Array<T> implements I { private a!: string; protected b?: number; public readonly c = 1; declare d: string; abstract e(): void; static override f(): void; }\nexport type { T };\ndeclare const q: number;\ndeclare function g(): void;\ndeclare class H {}\ndeclare enum K { a }\ndeclare namespace L { const m: number }\ndeclare module "n" {}\nexport as namespace Lib;\n',
  'overloads': 'function f(a: string): void;\nfunction f(a: any) {}\nclass C {\n  constructor(a: string);\n  constructor(a: any) {}\n  m(a: string): void;\n  m(a: any) {}\n  get g(): string { return ""; }\n}\n',
  'comments': '// leading\n/** doc */\ninterface I {} // trailing\n\n// before let\nlet a: number /* inner */ = 1; // after\n\n/* before type */\ntype T = string;\n\nfunction f(/* p */ a: string /* q */) {\n  // only a comment\n}\n',
  'enum': 'enum E { a, b = 5, c, "d e" = -1, f = "x", g = f, h = a << 2, i = "a" + "b", j = Math.random(), k }\nexport enum F { x }\nenum E { more = 100 }\nfunction f() { enum G { y = `z` } return G.y; }\nconst enum H { a = 1, b }\nlet v = [H.a, H.b, H["b"], E.b];\ndeclare let q: any;\n',
  'const-enum-comments': 'const enum C { a = -1, b = "s" }\nconst x = C.a + C["b"];\nC.a.toString();\n',
  'enum-references': 'enum E { a, b = a + 1, c = E.b * 2, d = c }\n',
  'namespace': 'namespace N {\n  export const a = 1, b = a;\n  export let c: number;\n  export function f() { return a + b; }\n  export class C { m() { return f(); } }\n  const hidden = 2;\n  export const o = { a, hidden };\n  export namespace M { export const d = a; }\n  export enum E { x }\n  interface I {}\n}\nnamespace N { export const e = a; }\nnamespace Outer.Inner.Deep { export var v = 1; }\nnamespace Types { interface I {} export type T = I; }\nexport namespace X { export import Y = N.M; import Z = N.E; export const y = [Y.d, Z.x]; }\n',
  'namespace-merge': 'class C {}\nnamespace C { export const a = 1; }\nfunction f() {}\nnamespace f { export const b = 2; }\nnamespace A { export const A = 1; export const x = A; }\n',
  'parameter-properties': 'class B {}\nclass C extends B {\n  p = 1;\n  constructor(private a: string, public b = 2, readonly c?: boolean) {\n    "use strict";\n    super();\n    this.p = b;\n  }\n}\nclass D { constructor(protected a: number) {} }\nclass E { constructor(private a: number) { console.log(a); } }\nclass F extends B { constructor(private a: number) { try { super(); } catch {} } }\nconst G = class { constructor(override x: number) {} };\n',
  'imports': 'import def, { T, v, type U } from "./m";\nimport * as ns from "./m";\nimport type X from "./m";\nimport "./m";\nimport { T as T2 } from "./m";\nimport unused from "./m";\nlet a: T = v;\nlet b: ns.T;\nlet c: typeof def;\nexport { v, T2 };\nexport type { U };\nexport * from "./m";\nexport * as all from "./m";\nexport { x, type y } from "./m";\n',
  'import-equals': 'namespace N { export namespace M { export const a = 1; } export interface I {} }\nimport A = N.M;\nimport B = N.M;\nimport I = N.I;\nexport import C = N.M;\nlet v: I = A.a;\n',
  'export-equals': 'const a = 1;\nexport = a;\n',
  'export-default': 'interface I {}\nexport default I;\n',
  'export-default-value': 'const a = 1;\nexport default a;\nexport {};\n',
  'only-types': 'import { T } from "./m";\nexport interface I { t: T }\n',
  'strict': 'var a = 1;\n',
  'strict-prologue': '"use strict";\nvar a = 1;\n',
};

module.exports = () => {
  const dependency = ['file:///m.ts', 'export default function def() {}\nexport interface T {}\nexport interface U {}\nexport const v: T = {};\nexport const x = 1;\nexport type y = string;\n'];
  const cases = [];
  for (const [name, source] of Object.entries(written)) {
    const files = source.includes('"./m"') ? [[`file:///main.ts`, source], dependency] : [[`file:///main.ts`, source]];
    for (const [suffix, options] of [['', {}], ['-strict', { alwaysStrict: true }], ['-preserve', { preserveConstEnums: true }], ['-isolated', { isolatedModules: true }],
      ['-verbatim', { verbatimModuleSyntax: true }], ['-nocomments', { removeComments: true }], ['-crlf', { newLine: 0 }], ['-system', { module: 4 }]]) {
      cases.push({ name: `${name}${suffix}`, files, options });
    }
  }
  const decorated = {
    'class': 'declare function d(x: any): any;\n@d class A {}\n@d export class B {}\n@d export default class C {}\n',
    'members': 'declare function d(...x: any[]): any;\nconst k = "k";\nexport class A {\n  @d p?: string;\n  @d static s = 1;\n  @d get g() { return 1; }\n  set g(v) {}\n  @d m(@d a: number, @d b?: string) {}\n  @d [k]() {}\n  @d [1 + 1]: number;\n  @d "lit" = 1;\n  @d 5() {}\n}\n',
    'self-reference': 'declare function d(x: any): any;\n@d class A {\n  static make() { return new A(); }\n  next?: A;\n}\nnew A();\n',
    'in-namespace': 'declare function d(x: any): any;\nnamespace N {\n  @d export class A {}\n  export class B { @d m() {} }\n}\n',
    'parameter-property': 'declare function d(...x: any[]): any;\nclass A { constructor(@d private a: number, @d() b = 1) {} }\n',
    'comments': 'declare function d(x: any, y?: any): any;\n// on the class\n@d // after\nclass A {\n  // on the member\n  @d\n  m() {} // trailing\n}\n',
  };
  for (const [name, source] of Object.entries(decorated)) {
    cases.push(one(`decorators-${name}`, source, { experimentalDecorators: true }));
    cases.push(one(`decorators-off-${name}`, source, {}));
  }
  const jsx = 'declare const React: any;\ndeclare namespace JSX { interface IntrinsicElements { [n: string]: any } }\nexport const C = (p: any) => (\n  <div className="a" data-x=\'b\' {...p} key="k">\n    text &amp; more &nbsp;&#65;\n    {p.x} {...p.y}\n    <span />\n    <>\n      <C a={<b/>} b />\n    </>\n    {/* comment */}\n  </div>\n);\n';
  for (const [name, options] of [['classic', { jsx: 2 }], ['automatic', { jsx: 4 }], ['dev', { jsx: 5 }], ['source', { jsx: 4, jsxImportSource: 'preact' }], ['factory', { jsx: 2, jsxFactory: 'h.make', jsxFragmentFactory: 'Frag' }], ['preserve', { jsx: 1 }]]) {
    cases.push(one(`jsx-${name}`, jsx, options, 'tsx'));
  }
  const commonjs = {
    'imports': 'import d, { a, b as c } from "./m";\nimport * as ns from "./m";\nimport "./side";\nimport x = require("./m");\nimport e, * as all from "./m";\nd(a, c, ns.a, ns, x, e, all);\nd();\nns.a();\nc`t`;\nconst o = { a, c, d };\n',
    'exports': 'export const a = 1, b = [a];\nexport let c: number;\nexport var f = () => f();\nexport function g() { return a + g(); }\nexport class H { m() { return new H(); } }\nconst i = 2, j = 3;\nexport { i, j as k, j as "l m" };\nfunction n() {}\nclass O {}\nexport { n, O as P };\nc = 1; c++; ++c; const q = c++ + --c;\n',
    'default-expression': 'const a = 1;\nexport default a + 1;\n',
    'default-function': 'export default function () {}\n',
    'default-class': 'export default class {}\n',
    'default-named': 'export default function f() {}\nf();\n',
    'assigned': 'let n = 0;\nexport { n, n as m };\nn = 1;\nn += 2;\nn++;\nfor (let i = 0; i < 3; i++) n = i;\n',
    'reexports': 'export * from "./m";\nexport { x, v as w, default as z } from "./m";\nexport * as all from "./m";\nexport { y as default } from "./m";\n',
    'reexport-imported': 'import { x, v } from "./m";\nimport d from "./m";\nimport * as ns from "./m";\nexport { x, v as w, d, ns };\n',
    'export-equals': 'import m = require("./m");\nconst a = m;\nexport = a;\n',
    'enum-namespace': 'export enum E { a }\nexport namespace N { export const x = E.a; }\nenum F { b }\nexport { F };\nF.b; E.a; N.x;\n',
    'dynamic': 'export const load = () => import("./m");\n',
    'dynamic-computed': 'declare const name: string, names: string[];\nexport const a = () => import(name);\nexport const b = () => import("./" + name);\nexport const c = import(names[0]);\n',
    'destructured': 'declare const o: any, f: () => any, arr: any[];\nexport const { a, b: c } = o;\nexport const [d, , e, ...g] = arr;\nexport const { h } = f(), i = 1;\nexport const { j = 2, k: { l = f() } = {} } = o;\nexport const [m = "x", [n] = arr] = f();\nexport const { "p q": q, 0: r } = o;\nexport let {} = o;\n',
    'destructured-reexported': 'declare const o: any;\nconst { s, t: [u] } = o;\nexport const { v } = o;\nexport { s as w, u, v as x };\n',
    'destructured-assigned': 'export let a: any, b: any;\nlet c: any, d: any;\nexport { c, c as e };\ndeclare const o: any;\n({ a, b = 1 } = o);\n[a, , ...b] = o;\n({ x: c, ...d } = o);\n[c] = [d];\nfunction f() { ({ a } = o); return [b] = o; }\nconst v = ({ y: a, z: { w: b } } = o);\n({ k: a = 2 } = o);\n[c.p, o.q] = o;\n',
    'destructured-rest': 'declare const o: any, k: string, f: () => string;\nexport const { a, ...b } = o;\nexport const [{ [k]: c, ...d }] = o;\nexport const { [f()]: e = 1, "x y": g, ...h } = o;\n',
    'hoisting': 'export let a = 1, b: number;\nlet c = 2;\nfor (var i = 0, j; i < 3; i++) { var k = i; let l = i; }\nfor (var p in {}) p;\nfor (const q of [a]) var r = q;\nif (a) { var s = 1; let t = 2; } else var u = 3;\nwhile (a) var w = 4;\ndo var x = 5; while (!a);\nlabel: var y = 6;\nswitch (a) { case 1: var z = 7; break; default: let aa = 8; }\ntry { var bb = 9 } catch (e) { var cc = 10 } finally { var dd }\nif (a) var ee;\nlet ff;\nexport { c as C, i, k, s, u, w, x, y, z, bb, cc, ff };\nff = 1;\n',
    'exported-writes': 'export let n = 0;\nlet m = 0;\nexport { m as mm, m as "m m" };\nexport function f() { return n++ + m++ + ++n; }\nexport function g() { n += 2; m = n = 3; n ||= 4; m ??= 5; n **= 2; }\nfor (n = 0; n < 3; n++) m--;\nconst v = [n++, --m];\nn++, m++;\n(n++);\nvoid n++;\nexport class C { static s = ++n; [n++]() {} }\nexport enum E { a }\nE = 1 as any;\n',
    'import-uses': 'import d, { a, b as c } from "./m";\nimport * as ns from "./m";\nimport m = require("./m");\nexport import n = require("./m");\nexport { d, a, c as e, ns, m };\nexport const o = { a, c, d, ns, m, n };\nexport function f() { return new (a as any)(c, d, ns, m.x, n); }\nimport.meta.url;\n',
    'export-star-only': 'export * from "./m";\nexport * from "./side";\n',
    'export-star-names': 'export * from "./m";\nexport const a = 1;\nexport default function f() {}\nfunction g() {}\nfunction h() {}\nexport { g as gg, h as default2 };\nexport class K {}\n',
    'export-star-clause': 'export * from "./m";\nexport { x } from "./m";\n',
    'top-await': 'export const a = await 1;\nfor await (const b of []) b;\n',
    'async': 'export async function f() { await import("./m"); }\nexport const g = async () => { for await (const x of []) x; };\n',
    'spread': 'declare const o: any;\nexport const { a, ...rest } = o;\nconst [b, ...c] = o;\nexport { c };\n',
    'jsdoc': '/** one */\nexport const a = 1;\n\n// two\nexport default a; // three\n/* four */\nexport class B {} // five\n/** six */\nexport function c() {} // seven\n// eight\nimport "./side"; // nine\nlet d = 1; /* ten */\n// eleven\n',
    'exported-positions': 'export const a: any = 1, k = "k";\nexport default a;\nexport const o = { ...a, [a]: a, a, b: [...a] };\nexport class C extends (a as any) { [k] = a; [a]() { return a; } }\nexport const t = `${a} ${a.b?.[a]}`;\nif (a in o) {}\nexport const x = [typeof a, delete (o as any)[a], new (a as any)(a), a ?? a, !a, +a, a ? a : a, a!, a as any, (a, a), a < a, void a];\nfor (const v in a) {}\nfor (const w of a) {}\nswitch (a) { case a: break; }\nwhile (a) {}\ndo {} while (a);\nif (a) throw a;\nk += a;\n',
    'nested-exports': 'declare const o: any;\nfor (var i = 0; i < 1; i++) {}\nfor (var j in o) j;\nfor (var l of o) { l; }\nfor (var { m } of o);\nif (o) var n = 1;\ntry { var p = 2 } finally {}\nswitch (o) { default: var q = 3 }\nlabel: for (var r = 0; ; ) break label;\n{ var s = 4; class T {} }\nwith (o) var u = 5;\nexport { i, j, l, m, n, p, q, r, s, u };\n',
    'nested-temporaries': 'export let a = 0;\nexport function f() { return a++; }\nfunction g() { return a++; }\nexport const h = () => a++;\nexport class C { m() { return a++; } static s = a++; }\nif (a) { function q() { return a++; } }\nnamespace N { export function r() { return a++; } }\n',
    'dynamic-script': 'const p = import("./m");\n',
    'script': 'var a = 1;\nfunction f() { return a; }\n',
    'nested': 'export const a = 1;\nif (a) { const b = a; function f() { return a; } f(); }\nfor (const k of [a]) { k; a; }\n',
    'shadow': 'export const a = 1;\nfunction f(a: number) { return a; }\n{ const a = 2; a; }\nconst o = { a: a, [a]: a };\no.a;\n',
    'prologue-comments': '// head\n"use client";\n/** about a */\nexport const a = 1; // tail\n\n// about f\nexport function f() {}\n',
  };
  for (const [name, source] of Object.entries(commonjs)) {
    const files = [[`file:///main.ts`, source], dependency, ['file:///side.ts', 'export {};\n']];
    for (const [suffix, options] of [['', { module: 1 }], ['-interop', { module: 1, esModuleInterop: true }]]) {
      cases.push({ name: `commonjs-${name}${suffix}`, files, options });
    }
    for (const [kind, module] of [['amd', 2], ['umd', 3], ['system', 4]]) {
      cases.push({ name: `${kind}-${name}`, files, options: { module } });
      cases.push({ name: `${kind}-${name}-interop`, files, options: { module, esModuleInterop: true } });
    }
  }
  for (const [name, module] of [['commonjs', 1], ['amd', 2], ['umd', 3], ['system', 4]]) {
    cases.push({ name: `quotes-${name}`, files: [['file:///main.ts', "import { x } from './m';\nimport \"./side\";\nexport * from './m';\nexport const y = x;\nexport const z = () => import('./m');\n"], dependency, ['file:///side.ts', 'export {};\n']], options: { module, sourceMap: true } });
  }
  // The Node formats write a file by its extension; `preserve` keeps `require` as written.
  const formats = {
    'imports': 'import a from "./m";\nimport * as ns from "./m";\nimport { x } from "./m";\nexport const y = [a, ns, x, import("./m")];\n',
    'import-equals': '"use strict";\nimport r = require("./m");\nexport import s = require("./m");\nimport t = require("./m");\nexport const y = [r, s];\n',
    'export-equals': 'import r = require("./m");\nexport = r;\n',
    'comments': '// one\nimport r = require("./m"); // two\n\n/** three */\nexport import s = require(\'./m\'); /* four */\nexport const y = [r, s];\n// five\nexport = r; // six\n',
    'reexports': 'export * from "./m";\nexport * as ns from "./m";\nexport { x, default as d } from "./m";\n',
    'taken-names': 'declare const _createRequire: any, __require: any;\nimport r = require("./m");\nexport const y = [r, _createRequire, __require];\n',
    'script': 'const a = import("./m");\nimport.meta;\n',
  };
  for (const [name, source] of Object.entries(formats)) {
    for (const [kind, module] of [['node16', 100], ['nodenext', 199], ['preserve', 200], ['commonjs', 1], ['esnext', 99]]) {
      for (const ext of ['ts', 'mts', 'cts']) {
        cases.push({ ...one(`format-${name}-${kind}-${ext}`, source, { module }, ext), ...{ files: [[`file:///main.${ext}`, source], dependency] } });
      }
    }
  }
  // Where the output goes: `outDir`, `rootDir`, `mapRoot` and `sourceRoot`.
  const tree = [
    ['file:///src/app/main.ts', 'import { b } from "../lib/b";\nexport const a: number = b;\n'],
    ['file:///src/lib/b.ts', 'export const b = 1;\n'],
  ];
  const places = {
    'out-relative': { outDir: 'dist' }, 'out-dot': { outDir: './dist/' }, 'out-url': { outDir: 'file:///dist' }, 'out-path': { outDir: '/out' },
    'out-back': { outDir: '../dist' }, 'root': { outDir: 'file:///dist', rootDir: 'file:///' }, 'root-src': { outDir: 'file:///dist', rootDir: 'file:///src' },
    'root-outside': { outDir: 'file:///dist', rootDir: 'file:///src/lib' }, 'root-relative': { outDir: 'dist', rootDir: 'src' },
    'root-alone': { rootDir: 'file:///src' }, 'same': { outDir: 'file:///src' },
  };
  const maps = {
    'plain': {}, 'map': { sourceMap: true }, 'inline': { inlineSourceMap: true }, 'map-root': { sourceMap: true, mapRoot: 'file:///maps' },
    'map-root-relative': { sourceMap: true, mapRoot: 'maps' }, 'map-root-inline': { inlineSourceMap: true, mapRoot: 'maps' },
    'source-root': { sourceMap: true, sourceRoot: 'file:///sources' }, 'both-roots': { sourceMap: true, sourceRoot: '/sources', mapRoot: '/maps' },
  };
  for (const [place, to] of [['beside', {}], ...Object.entries(places)]) {
    for (const [map, mapping] of Object.entries(maps)) {
      cases.push({ name: `place-${place}-${map}`, files: tree, options: { ...to, ...mapping } });
    }
  }
  const beside = [['file:///main.ts', 'export const a = 1;\n'], ['file:///main.tsx', 'export const b = 2;\n']];
  cases.push({ name: 'place-twice', files: beside, options: {} });
  cases.push({ name: 'place-twice-preserve', files: beside, options: { jsx: 1 } });
  for (const [name, options] of [['beside', { allowJs: true }], ['out', { allowJs: true, outDir: 'file:///dist' }]]) {
    cases.push({ name: `place-javascript-${name}`, files: [['file:///main.js', 'import { x } from "./m";\nimport y from "./m";\n/** @type {number} */\nexport const a = x;\n'], ['file:///other.ts', 'export const c = 1;\n'], dependency], options });
  }
  // Other options of what is written.
  const helped = 'declare const a: any;\nexport async function f(o: any) { return { ...o, p: await a }; }\nimport x from "./m";\nexport const y = x;\n';
  cases.push({ ...one('no-helpers', helped, { target: 3, module: 1, esModuleInterop: true, noEmitHelpers: true }), files: [['file:///main.ts', helped], dependency] });
  for (const [name, source] of [['clean', 'export const a: number = 1;\n'], ['type-error', 'export const a: number = "";\n'], ['syntax-error', 'export const a = (;\n']]) {
    cases.push(one(`no-emit-on-error-${name}`, source, { noEmitOnError: true }));
  }
  cases.push(one('no-emit-on-error-options', 'export const a = 1;\n', { noEmitOnError: true, mapRoot: 'maps' }));
  cases.push(one('declaration-only', 'export const a = 1;\n', { emitDeclarationOnly: true }));
  // `emitDecoratorMetadata`: the `design:` types of what is decorated.
  const typed = `declare function d(...x: any[]): any;
import { C, I, Alias } from "./types";
import type { T } from "./types";
import * as ns from "./types";
class Local {}
interface Face {}
type Text = "a" | "b";
enum Num { a }
enum Str { a = "a" }
declare class Box<X> {}
declare namespace Deep { namespace Er { class K {} } interface Only {} }
`;
  const types = ['string', 'number', 'boolean', 'bigint', 'symbol', 'object', 'any', 'unknown', 'never', 'void', 'undefined', 'null', '() => void', 'new () => Local',
    'string[]', '[number, string]', 'readonly number[]', 'Array<string>', 'ReadonlyArray<string>', 'Promise<number>', 'Function', 'Object', 'Date', 'RegExp', 'Symbol', 'BigInt', 'String',
    'Local', 'Face', 'Text', 'Num', 'Str', 'Box<string>', 'Deep.Er.K', 'Deep.Only', 'Missing', 'Missing.Deeper.Still', 'C', 'I', 'Alias', 'T', 'ns.C', 'ns.I', 'ns.Nope',
    '"x"', '1', '-1', '1n', 'true', '`a${string}`', 'string | null', 'string | undefined', 'string | number', 'C | null', 'C | Local', 'Local | Local', 'string & { a: 1 }', 'never | C', 'unknown | C', 'any | C',
    'C extends I ? string : number', 'C extends I ? string : "s"', 'typeof Local', 'keyof C', 'C["p"]', '{ a: 1 }', '{ [K in Text]: K }', 'this', 'import("./types").C', 'asserts this', 'this is C'];
  const members = types.map((t, i) => (t.startsWith('asserts') || t.startsWith('this is') ? `  @d m${i}(): ${t} {}\n` : `  @d p${i}: ${t};\n`)).join('');
  const typesFile = ['file:///types.ts', 'export class C { p = 1 }\nexport interface I { a: string }\nexport type Alias = C;\nexport interface T {}\n'];
  const metadata = {
    'types': `${typed}export class A {\n${members}}\n`,
    'methods': `${typed}@d export class A<X> {
  constructor(a: C, b: string, ...c: number[]) {}
  @d m(this: A<X>, a: X, b?: I, ...rest: C[]): Promise<void> { return null!; }
  @d async n(a, b = 1) {}
  @d *g(...rest: Array<Local>) {}
  @d get x(): C { return null!; }
  set x(v: Local) {}
  get y() { return 1; }
  @d set y(v: ns.C) {}
  @d static get z(): Deep.Er.K { return null!; }
  o(@d p: C, q: I) {}
  @d [Symbol.iterator](...a) {}
}\n`,
    'parameters-only': `${typed}export default class A { constructor(@d a: C, @d() private b?: Alias, c?) {} }\n`,
    'undecorated-constructor': `${typed}@d class A { p: C; }\n@d class B extends A { m(a: I) {} }\n`,
  };
  for (const [name, source] of Object.entries(metadata)) {
    for (const [suffix, options] of [['', {}], ['-loose', { strict: false }], ['-strict', { strict: true }], ['-commonjs', { module: 1 }], ['-old', { target: 2, module: 1 }], ['-isolated', { isolatedModules: true }]]) {
      cases.push({ name: `metadata-${name}${suffix}`, files: [['file:///main.ts', source], typesFile], options: { experimentalDecorators: true, emitDecoratorMetadata: true, ...options } });
    }
  }
  // The export of a decorated class is mapped to its name.
  for (const [name, source] of [['method', '@d export class A { @d m() {} }\n'], ['constructor', '@d export class A<X> { constructor() {} }\n'], ['default', '@d export default class A {}\n']]) {
    for (const [suffix, options] of [['', {}], ['-commonjs', { module: 1 }], ['-system-like', { module: 2 }]]) {
      cases.push(one(`decorated-export-${name}${suffix}`, `declare function d(...x: any[]): any;\n${source}`, { experimentalDecorators: true, sourceMap: true, ...options }));
    }
  }
  // importHelpers: the helpers come from `tslib`, imported as the module format imports.
  for (const [name, source] of [
    ['decorators', 'declare function d(...x: any[]): any;\n@d export class A { @d m(@d p: string) {} }\n'],
    ['star', 'import * as ns from "./m";\nimport def, { a } from "./m";\nexport * from "./m";\nexport * as all from "./m";\nexport { default as other } from "./m";\nns; def; a;\n'],
    ['plain', 'import * as ns from "./m";\nns;\n'],
    ['dynamic', 'export const load = () => import("./m");\n'],
    ['async', 'export async function f() { await 1; }\n'],
    ['taken', 'declare function d(...x: any[]): any;\nexport const __decorate = 1, tslib_1 = 2;\n@d export class A {}\n'],
    ['script', 'declare function d(...x: any[]): any;\n@d class A {}\n'],
    ['none', 'export const x = 1;\n'],
    ['prologue', '"use strict";\nimport x = require("./m");\ndeclare function d(...x: any[]): any;\n@d export class A { p = x; }\n'],
  ]) {
    for (const [suffix, options] of [['', {}], ['-commonjs', { module: 1 }], ['-amd', { module: 2 }], ['-umd', { module: 3 }], ['-interop', { module: 1, esModuleInterop: true }], ['-es2016', { target: 3, module: 1, esModuleInterop: true }], ['-es2016-esm', { target: 3 }], ['-isolated', { isolatedModules: true }]]) {
      cases.push(one(`import-helpers-${name}${suffix}`, source, { importHelpers: true, experimentalDecorators: true, ...options }));
    }
  }
  // Fields of a class expression before ES2022.
  for (const [name, source] of [
    ['instance', 'export const A = class { p = 1; q; "r" = this.p; };\n'],
    ['constructor', 'export const A = class B extends Object { p = 1; constructor(public x = 2) { super(); this.p++; } };\n'],
    ['derived', 'class Base {}\nexport const A = class extends Base { p = 1; };\n'],
    ['defined', 'export class A { p = 1; q; static s = 2; }\n'],
    ['parameters', 'class Base {}\nexport class A extends Base {\n  // first\n  p = 1;\n  q?: number;\n  declare d: string;\n  static t: number;\n  "s t"; 3 = 4;\n  constructor(private x = 2, readonly y?: string) { super(); this.x++; }\n}\nexport class B { constructor(public z: number) {} }\nexport class C { constructor(public z: number) { "use strict"; z++; } m() {} }\n'],
  ]) {
    for (const [suffix, options] of [['-es2016', { target: 3 }], ['-es2021', { target: 8, sourceMap: true }], ['-define', { target: 8, useDefineForClassFields: true }], ['-define-mapped', { target: 3, module: 1, useDefineForClassFields: true, sourceMap: true }]]) {
      cases.push(one(`class-fields-${name}${suffix}`, source, options));
    }
  }
  // Static members before ES2022.
  for (const [name, source] of [
    ['expression', 'export const A = class { static s = 1; static t = [A]; };\n'],
    ['named', 'export const A = class B { static s = 1; m() { return B; } };\nexport let c = class { static s = 2; };\n'],
    ['positions', 'export const o = { k: class { static s = 1; }, "l m": class { static s = 1; } };\nexport let v; v = class { static s = 1; };\nexport default class {}\nfoo(class { static s = 1; });\nexport const p = (class { static s = 1; });\nexport function f() { return class { static s = 1; }; }\n'],
    ['blocks', 'export class A {\n  static s = 1;\n  static {\n    const x = A.s; // trailing\n    A.s = x + 1;\n  }\n  // second\n  static { }\n  static t = 2;\n}\nexport const B = class { static { let y = 1; y ??= 2; } };\n'],
    ['this', 'export class A {\n  static s = 1;\n  static t = this.s + 1;\n  static f = () => this.t;\n  static g = function () { return this; };\n  static { this.s = 3; }\n}\nexport const B = class { static s = 1; static t = this.s; };\n'],
    ['decorated', 'declare function d(x: any): any;\n@d export class A { static s = 1; static t = 2; }\n@d class B { static { } }\nexport default @d class C { static s = 3; }\n'],
    ['instance', 'export const A = class { p = 1; static s = 2; constructor() {} };\n'],
  ]) {
    for (const [suffix, options] of [['-es2016', { target: 3 }], ['-es2021', { target: 8, sourceMap: true }], ['-commonjs', { target: 8, module: 1 }], ['-define', { target: 8, useDefineForClassFields: true }], ['-es2022-assigned', { target: 9, useDefineForClassFields: false, sourceMap: true }]]) {
      cases.push(one(`class-statics-${name}${suffix}`, source, { experimentalDecorators: true, ...options }));
    }
  }
  // Private names, computed field names, `accessor` and `super` in static members.
  for (const [name, source] of [
    ['fields', 'export class C {\n  #a = 1; #b; static #s = 2; static #t;\n  get(o: C) { return o.#a + C.#s; }\n  set(v: number) { this.#a = v; this.#b += v; this.#a ||= 2; this.#b **= 2; C.#s -= v; }\n  inc(o: C) { this.#a++; ++this.#a; const x = o.#a--; let y; y = ++C.#s; for (this.#a = 0; this.#a < 3; this.#a++) {} return [x, y, (this.#a++, 1)]; }\n  chain(o?: C) { return o?.#a; }\n  has(o: any) { return #a in o && #s in o; }\n}\n'],
    ['methods', 'export class M {\n  #n = 0;\n  #m(x) { return x + this.#n; }\n  get #g() { return this.#n; }\n  set #g(v) { this.#n = v; }\n  static #sm() { return 1; }\n  static get #sg() { return 2; }\n  async #am(a = 1) { await a; }\n  *#gen() { yield 1; }\n  run(o: M) { this.#m(1); o.#m.call(null, 2); this.#g += 1; this.#g++; M.#sm(); return M.#sg + this.#m`x`; }\n  write() { this.#m = null; [this.#g] = [1]; ({ a: this.#n, ...this.#g } = {}); }\n}\n'],
    ['only-methods', 'export class A { #x() { return 1; } y() { return this.#x(); } }\nclass B extends A { constructor() { super(); } #z() {} }\nclass E extends A { #w() {} q = 1; }\n'],
    ['destructuring', 'export class D {\n  #a; #b = []; static #c;\n  f(o: any) { [this.#a, ...this.#b] = o; ({ x: this.#a, y: D.#c = 1 } = o); [o.#a] = o; for ([this.#a] of o) {} }\n}\n'],
    ['expression', 'export const E = class { #a = 1; static #b = 2; static s = E; };\nexport const F = class G { #c() {} static d = G; };\nfoo(class { #d = 1; });\nexport default class { #e = 1; m() { return this.#e; } }\n'],
    ['statics', 'export class S {\n  static #count = 0;\n  static #inc() { this.#count++; return S.#count; }\n  static make() { return S.#inc(); }\n  static total = S.#inc();\n  static { this.#count = 10; }\n}\n'],
    ['computed', 'declare const k: string, l: unique symbol;\nexport class A {\n  [k] = 1;\n  static [l] = 2;\n  ["lit"] = 3;\n  [1 + 1]: number;\n  [k + "x"]() {}\n  [k + "y"] = 4;\n  z = 5;\n}\nexport const B = class { [k] = 1; static [k + k] = 2; };\nexport class C { static [k + 1] = 1; get [k + 2]() { return 1; } }\n'],
    ['accessor', 'declare const k: string;\nexport class A {\n  accessor x = 1;\n  static accessor y: number;\n  private accessor z = this.x;\n  accessor #w = 2;\n  static accessor #v = 3;\n  accessor [k + 1] = 4;\n  accessor "q r" = 5;\n  m() { return this.#w + A.#v; }\n}\nexport const B = class { static accessor s = 1; };\n'],
    ['super', 'declare class Base { static x: number; static m(a?: any): number; static p: any; }\nexport class A extends Base {\n  static a = super.x;\n  static b = super.m(1) + super["x"];\n  static { super.x = 1; super.x += 2; super.x++; ++super["p"]; const y = super.m``; [super.x] = [1]; ({ a: super.x } = { a: 2 }); }\n  static c = () => super.m();\n}\nexport const B = class extends Base { static d = super.x++; };\n'],
    ['named-eval', 'export const o = { k: class { static #a; }, "l m": class { static { } } };\nexport let v; v ||= class { static s = 1; }; v = class { #p; static q = 1 };\ndeclare const key: string;\nexport const c = { [key]: class { static s = 1; } };\nexport function f(a = class { static t = 1; }) { const { b = class { static u = 1; } } = {} as any; return a; }\nexport default (class { static #z = 1; });\n'],
    ['references', 'export class R {\n  #a = R; static #b = () => R;\n  static c = R.name;\n  m() { return new R(); }\n}\nexport class T { #q() { return T; } }\n'],
    ['loops', 'declare const fns: any[], a: any, k: string;\nfor (let i = 0; i < 3; i++) { class C { #x = i; static y = () => i; m() { return this.#x; } } fns.push(() => new C()); }\nwhile (a) { const D = class { static s = 1; }; const E = class { [k] = 1; }; const G = class { #p; #q() {} static #r = 2; }; }\nfor (const x of [1]) { class F { [k + x] = 1; #y() {} } const H = class { [k + x] = 1; #z = 2; accessor w = 3; static [k] = 4; }; }\ndo fns.push(class { #d; }); while (a);\nfunction g() { do { class H { static t = this; } } while (a); }\n'],
    ['temps', 'declare const a: any, f: any;\nexport class P {\n  #v = a?.b ?? 1;\n  #w() { f().p.q ??= this.#v; return f()?.r; }\n  n(o: any) { o.x.#v += 1; f().#v++; f().#v = a?.c; }\n}\n'],
  ]) {
    for (const [suffix, options] of [['-es2015', { target: 2 }], ['-es2017', { target: 4 }], ['-es2021', { target: 8, sourceMap: true }], ['-es2021-define', { target: 8, useDefineForClassFields: true }], ['-es2022', { target: 9 }], ['-es2022-assigned', { target: 9, useDefineForClassFields: false }], ['-commonjs', { target: 3, module: 1 }], ['-next', { target: 99, useDefineForClassFields: false }]]) {
      cases.push(one(`private-${name}${suffix}`, source, options));
    }
  }
  // The same with `experimentalDecorators`, and parameter defaults that declare temporaries.
  for (const [name, source] of [
    ['fields', 'declare function d(...a: any[]): any; declare const k: string;\nexport class A { @d x = 1; @d static y = 2; @d [k] = 3; @d static [k + "s"] = 4; @d accessor z = 5; @d m() {} }\n'],
    ['statics', 'declare function d(...a: any[]): any;\n@d export class B { #p = 1; static #q = this.name; static r = B.name; @d s: number = this.#p; static t = () => this; }\n'],
    ['super', 'declare function d(...a: any[]): any; class Base { static v = 1 }\n@d export class C extends Base { static w = super.v; static u = this; #m() { return C; } }\nexport default @d class { static s = 1; #x }\n'],
    ['accessor', 'declare function d(...a: any[]): any;\nexport const E = class { #a = 1; accessor [Symbol.iterator] = 2; };\n@d export class F { constructor(@d public p = 1) {} static accessor q = 3; }\n'],
    ['parameters', 'export class G { #a; constructor(a = this.constructor?.name, { b } = a as any) { this.#a = b; } m(x = this.#a?.y) { return x; } }\n'],
  ]) {
    for (const [suffix, options] of [['-es2015', { target: 2 }], ['-es2021', { target: 8, sourceMap: true }], ['-es2022', { target: 9 }], ['-define', { target: 8, useDefineForClassFields: true, module: 1 }]]) {
      cases.push(one(`private-decorated-${name}${suffix}`, source, { experimentalDecorators: true, ...options }));
    }
  }
  // `using` and `await using`, where the target has neither.
  const using = {
    'blocks': 'declare const r: any, s: any;\n{ using a = r; a.b(); }\nfunction f() { using a = r, b = null; return a; }\nasync function g() { await using a = r; using b = s; await b; }\nif (r) { using c = r; { using d = s; } }\n',
    'loops': 'declare const r: any[];\nfor (using a of r) a.b();\nfor (using a = r[0]; r; ) { a; }\nasync function f() { for (await using x of r) { x; } }\nswitch (r.length) { case 0: using y = r; y; break; default: break; }\n',
    'top-level': 'declare const r: any;\nconst before = 1;\nusing a = r;\nconst b = a, { c, d: [e = 2] } = r;\nlet f;\nvar g = 3;\nfunction h() { return b; }\nclass I { m() { return I; } }\nb;\n',
    'exported': 'declare const r: any;\nexport const before = 1;\nusing a = r;\nexport const b = a, c = 2;\nexport let d;\nd = 4;\nexport class E {}\nexport enum F { x }\nexport default r.value;\n',
    'mixed': 'import { x, y } from "./m";\ndeclare const r: any, o: any;\n"later";\nif (x) { y; }\nusing a = r;\nexport { x };\nexport * from "./m";\nimport z from "./m";\nexport function f() { using q = z; return () => { using w = q; return w; }; }\nexport const { m, n: [p] } = o;\nexport let s = 1, t;\nt = s++;\nclass C { static m() { using c = r; } accessor v = 1; #p = 2; }\nexport default class D {}\n',
    'comments': '// head\ndeclare const r: any;\n/** a */\nusing a = r; // one\n// two\nconst b = 1; // three\n{\n  // four\n  using c = r; // five\n  c; // six\n}\n/* seven */\n',
    'script': 'declare const r: any;\nusing a = r;\nvar b = a;\nfunction f() { return b; }\n',
    'export-equals': 'declare const r: any;\nusing a = r;\nexport = a;\n',
  };
  for (const [name, source] of Object.entries(using)) {
    for (const [suffix, options] of [['es2015', { target: 2 }], ['es2017', { target: 4 }], ['es2022', { target: 9 }], ['next', { target: 99 }], ['commonjs', { target: 9, module: 1 }], ['system', { target: 9, module: 4 }], ['helpers', { target: 9, module: 1, importHelpers: true }]]) {
      cases.push({ name: `using-${name}-${suffix}`, files: [['file:///main.ts', source]], options });
    }
  }
  // Standard decorators, where the target has none.
  const standard = {
    'methods': 'declare const d: any;\nexport class C { @d m() {} @d static s() {} @d get g() { return 1; } @d set g(v) {} @d "q r"() {} @d 5() {} }\n',
    'fields': 'declare const d: any;\nclass C { @d x = 1; @d static y = 2; @d z; z2 = 3; static w = this.name; }\n',
    'class': 'declare const d: any;\n@d class A {}\n@d export class B { m() { return new B(); } }\n@d export default class C {}\n',
    'anonymous': 'declare const d: any;\nexport default @d class {}\nconst E = class { @d f = () => {}; };\nexport const F = @d class {};\nlet g; g = @d class {}; const o = { h: @d class {}, ["i" + 1]: class { @d x } };\nfunction f(a = @d class {}) { return a; }\n',
    'members-only': 'declare const d: any;\nexport default class { @d m() {} }\nexport class N { p = class { @d q() {} }; }\n',
    'computed': 'declare const d: any, k: string;\nclass C { @d [k]() {} [k + "a"]() {} @d [k + "b"] = 1; [k + "c"] = 2; @d ["lit"]() {} @d [Symbol.iterator]() {} }\n',
    'extends': 'declare const d: any; class Base { static v = 1; static m() {} }\n@d class C extends Base { static w = super.v; static { super.m(); super.v++; super["v"] += 2; this.v = super.v; } m() { return super.constructor; } }\n@d class E extends (class {}) {}\nclass F extends Base { @d x = 1; constructor() { super(); this.x = 2; } }\n@d class G extends Base { @d m() {} }\n',
    'constructors': 'declare const d: any; class Base {}\nclass C { @d m() {} constructor(public a = 1) { "x"; a; } }\nclass D extends Base { @d m() {} constructor() { try { super(); } finally {} } }\nclass E extends Base { @d m() {} }\nclass F { @d x = 1; @d y = 2; constructor() {} }\n',
    'factories': 'declare const d: any; declare const a: any;\nclass C { @d() m() {} @a.b.c n() {} @a["x"] o() {} @(a.y) p() {} @d @a.z q() {} }\n',
    'private': 'declare const d: any;\nclass C { @d #m() {} @d #x = 1; @d get #g() { return 1; } @d accessor #a = 2; #plain = 3; @d m() { return this.#plain; } }\n',
    'accessors': 'declare const d: any;\nclass C { @d accessor x = 1; @d static accessor y = 2; accessor z = 3; }\nexport class D { @d accessor [Symbol.iterator] = 1; }\n',
    'statics': 'declare const d: any;\n@d class C { static #p = 1; static x = this.#p; static m() { return C.x; } }\nclass D { @d static x = 1; static { this.x; } static y = 2; @d static m() {} }\n',
    'this-in-decorator': 'declare const d: any;\nfunction f(this: any) { @this.d class C { @this.d m() {} @d [this.k]() {} } return C; }\n',
    'async': 'declare const d: any;\nclass C { @d async m() { await 1; } @d *g() {} @d async #p() {} }\n',
    'comments': 'declare const d: any;\n// on the class\n@d // after\nclass A {\n  // on the member\n  @d\n  m() {} // trailing\n  /** doc */\n  @d x = 1; // field\n}\n',
    'merged': 'declare const d: any;\n@d class A {}\nnamespace A { export const n = 1; }\nnamespace N { @d export class B {} }\nexport enum E { x }\n',
    'script': 'declare const d: any;\n@d class A { @d m() {} }\nnew A();\n',
    'default-static': 'declare const d: any;\nexport default @d class { static x = 1; }\n',
    'default-member': 'declare const d: any;\nexport default @d class { @d m() {} }\n',
    'private-statics': 'declare const d: any;\n@d class C { static #p = 1; static x = this.#p; static accessor y = 2; static #m() { return C.x; } static { this.#m(); #p in C; } static get #g() { return this.#p; } @d static #q = 3; @d static accessor #r = 4; }\n',
    'bindings': 'declare const d: any, o: any;\nconst { a = @d class {} } = o; const [b = class { @d m() {} }] = o; let c; ({ c = @d class {} } = o); c ||= @d class {}; c ??= (class { @d x }); c = { d: (@d class {}), 1: @d class {}, "e f": @d class {}, __proto__: @d class {} };\nfunction g({ p = @d class {} } = o, q = (@d class {})) {}\nexport = @d class {};\n',
    'super-more': 'declare const d: any; class B { static v: any = 1; static t(...a: any) {} }\n@d class C extends B { static a = super.t`x`; static { [super.v] = [1]; ({ a: super.v, ...super.v } = {}); --super.v; super["v"]++; const k = "v"; super[k] ||= 2; super.t(...[1]); } static m() { return super.v; } static n = () => super.v + this.name; static o = function () { return this; }; }\n',
    'nested': 'declare const d: any;\n@d class A { m() { @d class B { @d n() { return class { @d q() {} }; } } return B; } static p = @d class { static r = @d class {}; }; @d [(@d class {}).name]() {} }\n',
    'blocks': 'declare const d: any;\nif (d) { @d class A {} const f = () => { return @d class {}; }; for (const x of [@d class {}]) { x; } }\nwhile (d) { @d class W { @d m() {} } break; }\n',
    'accessor-names': 'declare const d: any, k: string;\nclass C { @d accessor [k] = 1; @d static accessor "s t" = 2; @d accessor 3 = 4; accessor [k + "x"] = 5; @d get [k + "y"]() { return 1; } }\n',
    'decorator-forms': 'declare const d: any, ns: any;\n@ns.d @(ns["e"]) @d(1, 2) @d.f.g() class C { @ns?.d m() {} @(d as any) n() {} @d!.x o() {} }\n',
    'empty': 'declare const d: any;\n@d class A { constructor() {} }\n@d class B extends A { x = 1; constructor() { super(); } }\n@d class C { declare z: number; static {} }\n@d abstract class D { abstract m(): void; @d n() {} }\n',
  };
  for (const [name, source] of Object.entries(standard)) {
    for (const [suffix, options] of [['es2015', { target: 2 }], ['es2021', { target: 8, sourceMap: true }], ['es2022', { target: 9 }], ['define', { target: 8, useDefineForClassFields: true }], ['next', { target: 99, useDefineForClassFields: false }], ['commonjs', { target: 9, module: 1 }], ['system', { target: 4, module: 4 }]]) {
      cases.push({ name: `standard-${name}-${suffix}`, files: [['file:///main.ts', source]], options });
    }
  }
  // `rewriteRelativeImportExtensions`, for each module format.
  const extensions = {
    'declarations': 'import a, { b } from "./a.ts";\nimport * as c from \'../c.tsx\';\nimport d from "./d.mts";\nimport e from "./e.cts";\nimport f from "./f.d.ts";\nimport g from "./g.js";\nimport h from "pkg/h.ts";\nimport "./side.ts";\nimport type { T } from "./t.ts";\nexport * from "./i.ts";\nexport * as j from "./j.ts";\nexport { k } from "./k.ts";\nimport l = require("./l.ts");\nexport import m = require("./m.ts");\nconsole.log(a, b, c, d, e, f, g, h, l);\n',
    'calls': 'declare const x: string, y: any;\nexport async function f() {\n  await import("./a.ts");\n  await import("./b.js");\n  await import(x);\n  await import(`./c.ts`);\n  await import(`./${x}.ts`);\n  await import(y.z, { with: {} });\n  return () => import("./d.tsx").then(m => m);\n}\n',
    'script': 'declare const x: string;\nimport("./a.ts");\nimport(x);\n',
  };
  for (const [name, source] of Object.entries(extensions)) {
    for (const [suffix, options] of [['esnext', { module: 99 }], ['es2015', { module: 5, target: 2 }], ['commonjs', { module: 1 }], ['amd', { module: 2 }], ['umd', { module: 3 }], ['system', { module: 4 }], ['node', { module: 100 }], ['lowered', { module: 1, target: 2 }], ['lowered-es', { module: 99, target: 3, sourceMap: true }], ['preserve', { module: 200 }], ['jsx', { module: 1, jsx: 1 }], ['helpers', { module: 1, importHelpers: true }]]) {
      cases.push({ name: `extensions-${name}-${suffix}`, files: [['file:///main.ts', source]], options: { rewriteRelativeImportExtensions: true, target: 9, ...options } });
    }
  }
  cases.push({ name: 'extensions-javascript', files: [['file:///main.js', 'const a = require("./a.ts");\nconst b = require(a);\nimport("./c.ts");\nexport const d = 1;\n']], options: { rewriteRelativeImportExtensions: true, allowJs: true, module: 1, outDir: 'file:///out' } });
  // One file for the whole program.
  const scripts = [
    ['file:///main.ts', '/// <reference path="./first.ts" />\n// about main\n"use strict";\nvar fromMain = fromFirst + 1;\nclass B extends A { m() { return { ...this }; } }\nasync function f() { await fromMain; }\n'],
    ['file:///first.ts', '#!/usr/bin/env node\n/* head */\n\n// about first\nconst fromFirst = 1;\nclass A {}\nenum E { a }\nnamespace N { export const x = E.a; }\nasync function g() { const { a, ...b } = {} as any; }\n'],
  ];
  const modules = [
    ['file:///main.ts', 'import d, { v } from "./lib/dep";\nimport * as ns from "lib/dep";\nexport * from "./lib/dep";\nimport "./side";\nimport type { T } from "./lib/dep";\nexport const a = [d, v, ns];\nexport const later = () => import("./lib/dep");\n'],
    ['file:///lib/dep.ts', 'export default function def() {}\nexport const v = 1;\nexport interface T {}\n'],
    ['file:///side.ts', 'declare var side: any;\nside = 1;\n'],
    ['file:///other.ts', 'import d from "./lib/dep";\nexport = d;\n'],
    ['file:///named.ts', '/// <amd-module name="chosen" />\n/// <amd-dependency path="legacy" name="l" />\nimport * as other from "./other";\nexport const o = other;\n'],
  ];
  for (const [kind, options] of [['none', {}], ['commonjs', { module: 1 }], ['amd', { module: 2 }], ['system', { module: 4 }], ['es2015', { target: 2 }]]) {
    cases.push({ name: `outfile-scripts-${kind}`, files: scripts, options: { outFile: 'file:///out.js', ...options } });
    cases.push({ name: `outfile-scripts-${kind}-map`, files: scripts, options: { outFile: 'file:///out/all.js', sourceMap: true, ...options } });
    cases.push({ name: `outfile-modules-${kind}`, files: modules, options: { outFile: 'file:///out.js', ...options } });
  }
  for (const [name, options] of [['helpers', { module: 2, importHelpers: true, target: 2 }], ['interop', { module: 2, esModuleInterop: true }], ['base', { module: 4, baseUrl: 'file:///', rootDir: 'file:///', inlineSourceMap: true }], ['over', { outFile: 'file:///main.ts' }], ['declarations-only', { emitDeclarationOnly: true }]]) {
    cases.push({ name: `outfile-${name}`, files: modules, options: { outFile: 'file:///out.js', ...options } });
  }

  // Names, helpers and directives shared across the files of one output.
  const shared = [
    ['file:///a.ts', '"use client";\n// a\n\n"use strict";\nimport { x } from "./b";\nclass A { static s = 1; #p = x; m(o: any) { const { a, ...rest } = o ?? {}; return [this.#p, rest, a?.b]; } }\nexport default A;\nexport async function f() { for await (const v of []) v; }\n'],
    ['file:///b.ts', '// b starts\n"use client";\n"use other";\n// after\nexport const x = 1;\nclass A { static s = 2; #p = x; m(o: any) { const { a, ...rest } = o ?? {}; return [this.#p, rest, a?.b]; } }\nexport { A };\nexport async function f() { for await (const v of []) v; }\nimport data from "./data.json";\nexport const d = data;\n'],
    ['file:///c.tsx', 'import * as b from "./b";\nimport m = require("./b");\nimport "pkg";\nimport { named } from "./named";\ndeclare const React: any;\ndeclare function dec(x: any, c: any): any;\nexport const e = <div {...b}>{m.x}{named}</div>;\n@dec export class D {}\nexport * as ns from "./named";\n'],
    ['file:///named.ts', '/// <amd-module name="chosen/name" />\nexport const named = 1;\n'],
    ['file:///data.json', '{ "a": 1, "b": [true, null] }'],
    ['file:///plain.ts', 'const plain = 1;\nclass A { static s = plain; #p = 2; m(o: any) { const { a, ...rest } = o ?? {}; return [this.#p, rest]; } }\n'],
    ['file:///empty.ts', ''],
    ['file:///node_modules/pkg/index.ts', 'export const pkg = 1;\n'],
    ['file:///types.d.ts', 'declare const ambient: number;\n'],
  ];
  const settings = { resolveJsonModule: true, jsx: 2, moduleResolution: 2, allowSyntheticDefaultImports: true };
  for (const [name, options] of [
    ['amd', { module: 2, target: 4, sourceMap: true }], ['system', { module: 4, target: 4, inlineSources: true, sourceMap: true }],
    ['amd-new', { module: 2 }], ['none', { module: 0 }], ['unset', {}], ['lowered', { module: 2, target: 2, esModuleInterop: true }],
    ['imported', { module: 4, target: 2, importHelpers: true }], ['quiet', { module: 2, target: 2, noEmitHelpers: true, removeComments: true, newLine: 0, emitBOM: true }],
    ['roots', { module: 2, sourceRoot: 'file:///src', mapRoot: 'maps', sourceMap: true }], ['mapped', { module: 2, mapRoot: 'file:///maps', inlineSourceMap: true, outFile: 'file:///dist/all.js' }],
    ['strict', { module: 2, strict: true, noEmitOnError: true }], ['outdir', { module: 2, outDir: 'file:///dist' }],
  ]) {
    cases.push({ name: `outfile-shared-${name}`, files: shared, options: { outFile: 'file:///out.js', ...settings, ...options } });
  }
  for (const [name, options] of [['amd', { module: 2 }], ['commonjs', { module: 1 }], ['esnext', { module: 99 }], ['system', { module: 4 }]]) {
    cases.push({ name: `outfile-named-${name}`, files: shared.slice(0, 5), options: { ...settings, ...options } });
    cases.push({ name: `outfile-json-${name}`, files: shared.slice(0, 5), options: { ...settings, ...options, outDir: 'file:///dist' } });
  }

  cases.push({ name: 'outfile-json-map', files: shared.slice(0, 5), options: { ...settings, module: 2, outDir: 'file:///dist', sourceMap: true } });
  cases.push({ name: 'outfile-json-inline', files: shared.slice(0, 5), options: { ...settings, outDir: 'file:///dist', inlineSourceMap: true, inlineSources: true } });

  for (const [name, options] of [['script', { module: 0 }], ['system', { module: 4 }], ['commonjs', { module: 1 }]]) {
    cases.push({ name: `directives-${name}`, files: [['file:///main.ts', '// head\n"use client";\n// middle\n"use other";\nconst a = 1;\n']], options: { ...options, strict: true } });
    for (const target of [4, 9]) {
      cases.push({ name: `system-private-${name}-${target}`, files: [['file:///main.ts', 'export class A { static s = 1; #p = 2; #m() { return this.#p; } static #q = 3; get() { return this.#m() + A.#q; } }\nclass B { #x = 1; f() { return this.#x; } }\n']], options: { ...options, target } });
    }
  }

  for (const [name, source] of [['exports', 'export const a = 1;\nexport default function f() {}\nexport * from "./m";\nimport d from "./m";\nd;\nexport const g = () => import("./m");\n'], ['equals', 'import m = require("./m");\nexport = m;\n'], ['script', 'const a = 1;\nclass A {}\n']]) {
    for (const [kind, options] of [['', {}], ['-helpers', { importHelpers: true, esModuleInterop: true }], ['-strict', { strict: true, target: 2 }]]) {
      cases.push({ name: `directives-none-${name}${kind}`, files: [['file:///main.ts', source], ['file:///m.ts', 'const m = 1;\nexport default m;\n']], options: { module: 0, ...options } });
    }
  }

  // Object rest before ES2018.
  for (const [name, source] of [
    ['declarations', 'declare const o: any;\nconst { a, ...r } = o;\nlet { b: { c, ...d } = {}, e = 1, ["f"]: g, 2: h, ...i } = o, z = 1;\nvar [{ ...j }, k = 2] = o;\nconst { ...l } = o.p;\n'],
    ['computed', 'declare const o: any, key: string;\nconst { [key]: a, [key + "x"]: b = 2, ...r } = o;\nlet { [key]: c } = o;\n'],
    ['self', 'declare let o: any;\nvar { o, ...p } = o;\n'],
    ['exported', 'declare const o: any;\nexport const { a, b: { ...c } } = o;\nexport let { d = 1, ...e } = o, f = 2;\nexport const [{ ...g }] = o;\n'],
    ['assignment', 'declare let a: any, b: any, r: any, o: any, f: any;\n({ a, ...r } = o);\nb = { x: a.y = 1, ...r } = o;\n[a, { ...r }] = o;\n({ a: o.p, b: [b] = [], ...o.q } = f());\nfor ({ a, ...r } = o; a; { b, ...r } = o) { }\n'],
    ['loops', 'declare const list: any[];\nfor (const { a, ...r } of list) { a; }\nfor (var [{ ...s }, t] of list) s;\ndeclare let u: any, v: any;\nfor ({ u, ...v } of list) {\n  u; // tail\n}\n'],
    ['catch', 'try { } catch ({ message, ...rest }) { rest; }\ntry { } catch ([{ ...a }]) { }\n'],
    ['parameters', 'function f({ a, ...r }: any, b = 1, { c }: any = {}, d?: any, [e]: any = [], ...g: any[]) { "use strict"; return r; }\nconst h = ({ ...a }) => a;\nconst i = async ({ a, ...b }: any, c = a) => { await c; };\nclass C { constructor({ ...x }: any, y = 2) { } m({ p: { ...q } }: any) { } set s({ ...v }: any) { } }\nfunction j(k = { ...{} }, l = 3) { }\n'],
  ]) {
    for (const [suffix, options] of [['', { target: 3 }], ['-mapped', { target: 4, sourceMap: true }], ['-es2017', { target: 4 }], ['-commonjs', { target: 3, module: 1, sourceMap: true }], ['-amd', { target: 2, module: 2 }], ['-helpers', { target: 3, importHelpers: true }]]) {
      cases.push(one(`object-rest-${name}${suffix}`, `${source}export {};\n`, options));
    }
  }
  // Object rest in an exported destructuring, which CommonJS takes apart itself.
  for (const [name, options] of [['es2018-commonjs', { target: 5, module: 1 }], ['es2022-amd', { target: 9, module: 2, sourceMap: true }], ['es2018-helpers', { target: 5, module: 1, importHelpers: true }]]) {
    cases.push(one(`object-rest-export-${name}`, 'declare const o: any;\nexport const { a, ...r } = o;\nexport let { b: { c, ...d }, "e f": g, ...h } = o.p;\n', options));
  }
  // `arguments` and `super` in `async` code before ES2017.
  for (const [name, source] of [
    ['arguments', 'export async function f(a: any) { return arguments.length; }\nexport function g() { return async () => arguments[0]; }\nexport async function h(x = 1) { const k = () => [arguments, { arguments: 1 }.arguments]; async function m() { return arguments; } return k(); }\nexport const o = { async m() { return async () => { await arguments; }; } };\n'],
    ['super', 'class B { m(..._: any[]) { return 1; } p: any; static s() { } }\nexport class C extends B {\n  async a() { super.m(); await super.m(1, 2); return super.p; }\n  async b() { const q = () => super.m; return q; }\n  c() { return async () => { super.m(); }; }\n  static async d() { super.s(); }\n  async e() { return 1; }\n}\n'],
    ['element', 'class B { m() { return 1; } }\nexport class C extends B {\n  async a(k: "m") { super[k](); return super["m"]; }\n  async b() { super.m(); }\n}\n'],
    ['assigned', 'class B { p: any; }\nexport class C extends B {\n  async a() { super.p = 1; super.p += 2; super.p++; }\n  async b(k: "p") { super[k] = 1; return super[k]; }\n}\n'],
    ['taken', 'const _super = 1;\nclass B { m() { } }\nexport class C extends B { async a(k: "m") { super.m(); super[k](); } }\n'],
  ]) {
    for (const [suffix, options] of [['', { target: 3 }], ['-mapped', { target: 2, sourceMap: true }], ['-commonjs', { target: 3, module: 1 }], ['-es2015-defined', { target: 2, useDefineForClassFields: false }]]) {
      cases.push(one(`async-${name}${suffix}`, source, options));
    }
  }
  // Async generators and `for await` before ES2018.
  for (const [name, source] of [
    ['generator', 'export async function* f(a: any) { const x = await a; yield; yield x; const y = yield* a; return; }\nexport const g = async function* () { return 1; };\nexport const o = { async *m(p = 1) { yield p; await p; } };\nexport default async function* () { yield 1; }\n'],
    ['for-await', 'declare const list: any, make: any;\nexport async function f() {\n  for await (const x of list) { x; }\n  for await (const { a, ...r } of make()) a;\n  let y;\n  for await (y of list.items) {\n    for await (const z of y) z; // inner\n  }\n  label: for await (const w of list) { continue label; }\n  for (const v of list) for await (const u of v) u;\n}\n'],
    ['both', 'declare const list: any;\nexport async function* f() { for await (const x of list) yield x; }\nclass B { m() { return 1; } }\nexport class C extends B { async *n() { yield super.m(); for await (const k of list) await super.m(); } static async *s() { yield this; } }\n'],
  ]) {
    for (const [suffix, options] of [['', { target: 3 }], ['-es2017', { target: 4 }], ['-mapped', { target: 4, sourceMap: true }], ['-commonjs', { target: 3, module: 1 }], ['-helpers', { target: 2, importHelpers: true }]]) {
      cases.push(one(`async-iteration-${name}${suffix}`, source, options));
    }
  }
  cases.push(one('amd-pragmas', '/// <amd-module name="Named"/>\n/// <amd-dependency path="a" name="a"/>\n/// <amd-dependency path="b"/>\nimport { x } from "./m";\nexport const y = x;\n', { module: 2 }));
  cases.push(one('system-pragmas', '/// <amd-module name="Named"/>\n/// <amd-dependency path="a" name="a"/>\nimport { x } from "./m";\nexport const y = x;\n', { module: 4 }));
  cases.push(one('umd-pragmas', '/// <amd-module name="Named"/>\n/// <amd-dependency path="a" name="a"/>\nimport { x } from "./m";\nexport const y = x;\n', { module: 3 }));
  const more = {
    'collisions': 'import { a } from "./m";\nimport { x } from "./side/m";\nconst m_1 = 1;\na; x; m_1;\n',
    'heritage': 'import { B } from "./m";\nimport d from "./m";\nexport class C extends B { m(x: typeof d) { return new d(); } }\nexport class D extends C {}\n',
    'comments': 'import { a } from "./m"; // about a\n\n/** doc */\nexport const b = a; /* after */\n// last\nexport * from "./m";\n// end\n',
    'templates': 'import { t } from "./m";\nt`a${t(1)}b`;\nnew t();\n(t)();\nt.u?.(1);\nlet s = { t, u: t };\ns = [t, ...t] as any;\n',
    'unused': 'import { a, b } from "./m";\nimport c from "./m";\nimport * as ns from "./m";\nlet v: typeof a;\nexport {};\n',
    'decorated': 'import { d } from "./m";\n@d export class A { @d m() {} }\n@d export default class B {}\n',
  };
  for (const [name, source] of Object.entries(more)) {
    const files = [[`file:///main.ts`, source], dependency, ['file:///side/m.ts', 'export const x = 1;\n']];
    for (const [suffix, options] of [['', { module: 1, experimentalDecorators: true }], ['-interop', { module: 1, esModuleInterop: true, alwaysStrict: true }], ['-es', { experimentalDecorators: true }]]) {
      cases.push({ name: `commonjs-${name}${suffix}`, files, options });
    }
  }
  cases.push(one('commonjs-javascript', 'const a = require("./m");\nmodule.exports = a;\n', { module: 1, allowJs: true }, 'js'));
  const older = {
    'optional': 'declare const a: any, f: any;\na?.b; a?.b.c; a?.[0]; a?.(); a.b?.(); a?.b?.c?.d; f()?.x; a?.b(1, 2); delete a?.b;\nconst x = a?.b ?? f() ?? 1;\nfunction g(p: any) { return p?.q?.r ?? p.s?.(); }\nconst h = (p: any) => p?.q;\n',
    'assignment': 'declare let a: any, o: any;\na ||= 1; a &&= 2; a ??= 3; o.p ||= 4; o.p.q ??= 5; o[a] &&= 6; o.p[a + 1] ||= 7;\n',
    'power': 'declare let a: any, o: any;\nconst b = 2 ** a ** 2;\na **= 3; o.p **= 2; o.p.q[a] **= 2;\nfunction f() { o.p **= a; }\n',
    'catch': 'try { } catch { }\nfunction f() { try { } catch { try { } catch { } } }\n',
    'spread': 'declare const a: any, b: any;\nconst c = { ...a }, d = { x: 1, ...a, y: 2, ...b }, e = { ...a, ...b }, f = { g: { ...a } };\n',
    'async': 'declare const p: Promise<number>;\nasync function f(a: number) { const x = await p; return x + await f(a); }\nconst g = async () => await p;\nconst h = async (v: number) => { await p; };\nclass C { async m() { return this.n(); } n() {} static async s() {} }\nconst o = { async m() { await 1; return (await p) + 1; } };\nasync function outer() { const inner = async () => this; function plain() { return 1; } if (await p) { await p; } }\n',
    'fields': 'class A { a = 1; b: string; "c" = 2; 3 = 4; static d = 5; e = () => this.a; }\nclass B extends A { f = 1; constructor() { console.log(1); super(); this.f = 2; } }\nclass C extends B { g = 1; }\nclass D { h = 1; constructor(private i: number) { i++; } m() {} }\nexport class E { static j = [1]; k = 2; }\n',
    'temps': 'declare const a: any, f: any;\nconst g = (p: any) => p.q?.r ?? f()?.s;\nfunction h() { return [a.b?.c, a.d?.e, f() ?? 2]; }\nconst i = async () => await a.b?.c ?? (await f())?.x;\nasync function j() { try { await a; } catch { return a.x?.y; } finally { f()?.(); } }\nconst k = a.b!?.c.d(); const l = (a?.b).c; const m = a?.b!.c;\nclass N { o = a.p?.q; r() { return this.o?.s?.(); } }\nfor (const x of a ?? []) { x?.y; }\n',
    'async-more': 'declare const a: any;\n// lead\nexport async function f() { // open\n  // inside\n  return await a; // tail\n}\nexport default async function () {}\nexport const g = async function named(x: number): Promise<number> { return x; };\nclass C { static m = async () => 1; async [a]() {} get x() { return async () => { await 1; }; } }\nif (a) { (async () => { for (const x of a) { await x; } })(); }\n',
    'async-parameters': 'declare const d: any;\nasync function a(x, y = 1, ...z) { return await x; }\nasync function b({ p, q }, r) { const s = d.m?.n; return p; }\nasync function c(x) { async function inner(x, w = 2) { return x; } return inner(x); }\nconst e = async (x = d) => x;\nconst f = async (x, ...rest) => rest;\nconst g = async ([y], z: number = 0) => y + z;\nclass C { async m(x = 1) {} static async s({ a }) { return a ?? 1; } }\nconst h = async function (this: any, n = 2, m?: string) { return this.n + n; };\n',
    'decorated-members': 'declare const a: any, d: any;\nclass D { constructor(@a x: number) {} @a constructor2() {} }\nclass E { @d m() {} }\n@d class F { @d static s = 1; }\n',
    'plain': 'declare const a: any;\nconst { b, c } = a; for (const d of a) {} const e = `t${a}`; class F { m() {} } export default F;\nlet n = 1_000_000;\n',
  };
  for (const [name, source] of Object.entries(older)) {
    for (const target of [2, 4, 7, 8, 9]) {
      cases.push(one(`older-${name}-${target}`, source, { target }));
    }
    cases.push(one(`older-${name}-define`, source, { useDefineForClassFields: false }));
    cases.push(one(`older-${name}-commonjs`, source, { target: 3, module: 1 }));
  }
  // ES5: each construct that has to be written another way.
  const older5 = {
    'let-const': 'let a = 1; const b = 2; let c;\nfunction f() { let d; if (d) { let a = 2; const b = 3; a + b; } return d; }\n{ let c = 1; c++; }\n',
    'arrows': 'const a = () => 1;\nconst b = (x, y) => { return x + y; };\nconst c = x => ({ x });\nclass C { m() { return () => this; } }\nfunction f() { return () => () => this.a; }\nvar g = () => {\n  return 2;\n};\n[1].map(v => v * 2);\n',
    'templates': 'declare const x: any;\nconst a = `a`; const b = `a${x}b${x}c`; const c = `${x}`; const d = "x" + `y`;\nfunction tag(s: any, ...v: any[]) { return s; }\ntag`a${x}b`; tag`\\u{41}`;\nconst e = 0b101, f = 0o17, g = "\\u{1F600}";\n',
    'templates-module': 'declare const tag: any;\nexport const a = tag`a\r\nb`;\nexport const b = tag`c${1}`;\n',
    'classes': 'class A { x = 1; static y = 2; constructor(a) { this.x = a; } m() { return this.x; } static s() {} get g() { return 1; } set g(v) {} ["k"]() {} }\nclass B extends A { constructor() { super(1); this.m(); } m() { return super.m() + 1; } static s() { super.s(); } }\nclass C extends A {}\nclass D extends B { z = 3; }\nconst E = class { }; const F = class Named { n() { return Named; } };\n',
    'classes-more': 'class A { constructor(x?) {} p: any; }\nclass B extends A { constructor(public q) { super(); } }\nclass C extends A { constructor(y) { if (y) { super(y); } else { super(); } } }\nclass D extends A { constructor() { super(); return; } }\nclass E extends A { constructor() { super(); const f = () => this; } }\nclass F extends null { constructor() { return Object.create(null); } }\nclass G extends A { f = () => super.constructor; }\nexport default class extends A {}\nexport class H {}\n',
    'for-of': 'declare const xs: any;\nfor (const x of xs) { x; }\nfor (let x of [1, 2]) x;\nvar y; for (y of xs) {}\nfor (const { a, b } of xs) {}\nfor ([y] of xs) ;\nlabel: for (const x of xs) { for (const x2 of x) { continue label; } }\nfor (const z of f()) {}\ndeclare function f(): any;\n',
    'spread': 'declare const a: any, f: any, o: any;\nconst b = [...a]; const c = [1, ...a, 2, ...a]; const d = [...[1, 2]];\nf(...a); f(1, ...a); o.m(...a); o.p.m(1, ...a, 2); new f(...a); new o.C(1, ...a);\n',
    'destructuring': 'declare const o: any;\nconst { a, b: c = 2, d: { e } } = o;\nconst [f, , g = 1, ...h] = o;\nlet x, y; [x, y] = [y, x]; ({ x, y } = o);\nfunction i({ p, q = 1 }, [r], s = 2) { return p; }\ntry {} catch ({ message }) {}\nexport const [z] = o;\n',
    'parameters': 'function f(a, b = 1, ...c) { return arguments; }\nfunction g(...[a, b]) {}\nconst h = (a = () => 1, ...rest) => rest;\nfunction k(x = this) {}\n',
    'objects': 'declare const k: any, v: any;\nconst a = { k, v, m() { return 1; }, *g() {}, get x() { return 1; }, [k]: v, z: 1, [k + 1]() {}, get [k + 2]() { return 1; }, set [k + 2](w) {}, k2: () => this };\nconst b = { a: 1, [k]: 2 };\n',
    'new-target': 'function f() { return new.target; }\nclass C { constructor() { new.target; } m() { new.target; } }\n',
    'scoping': 'let a = 1; { let a = 2; a++; } function f(b) { { let b = 3; b; } return b; }\nfor (let i = 0; i < 3; i++) { let j = i; }\nswitch (a) { case 1: let a = 4; break; }\n',
    'loop-closures': 'declare const fs: any[];\nfor (let i = 0; i < 3; i++) { fs.push(() => i); }\nfor (const x in fs) { fs.push(() => x); }\nlet n = 0; while (n < 3) { const m = n++; fs.push(function () { return m; }); }\ndo { let d = 1; fs.push(() => d); } while (false);\nfor (const y of fs) { fs.push(() => y); }\n',
    'loop-jumps': 'declare const fs: any[], c: any;\nfunction f() { outer: for (let i = 0; i < 3; i++) { for (let j = 0; j < 3; j++) { fs.push(() => i + j); if (c) break; if (c) continue outer; if (c) return i; if (c) break outer; switch (c) { case 1: break; } } } }\nfunction g() { for (let i = 0; i < 3; i++) { if (c) return; fs.push(() => i); i++; var v = 1, w; fs.push(() => this.x + arguments.length + v); } }\nfor (let i = 0; i < 2; fs.push(() => i), i++) { }\nfor (let i = 0, n = () => i; n() < 2; i++) { }\n',
    'super-properties': 'class A { a: any; }\nclass B extends A { m() { super.a; super["a"]; super.a = 1; return [super.toString, () => super.valueOf()]; } static s = super.name; }\nconst o = { __proto__: {}, m() { return super.toString(); } };\n',
    'generators': 'function* a() {}\nfunction* b() { yield; yield 1; return 2; }\nfunction* c(x) { const y = yield x; yield* x; var z = yield* b(); return y + z; }\nexport const d = function* () { yield 1; };\nconst e = { *f(x = 1) { yield x; } };\nclass G { *h() { yield this; } static *i(...r) { yield* r; } }\nfunction* j() { \'use strict\'; function k() { return 1; } let v; yield k(); }\n',
    'generators-expressions': 'declare const a: any, f: any, o: any;\nfunction* g() { a(yield 1, 2); a(1, yield 2); o.m(yield); o[yield].m(1, yield); new a(1, yield 2); new o.C(yield);\n  const x = [1, yield 2, 3, yield]; const y = { p: 1, q: yield, r: yield 2, [yield]: 3 }; const z = (yield 1) + (yield 2);\n  o.p = yield; o[a] += yield; o[yield] = yield; o.n **= yield;\n  a && (yield); a || (yield 1); (yield) ?? 2; const c = a ? yield 1 : yield 2; const d = (yield, a, yield); f(...a, yield); -(yield); typeof (yield); `t${yield}u`; a[yield]; (yield).b; delete a[yield]; }\n',
    'generators-control': 'declare const c: any, xs: any;\nfunction* g() { if (c) { yield 1; } if (c) yield 2; else { yield 3; } while (c) { yield; if (c) break; if (c) continue; } do { yield; } while (c);\n  for (let i = 0; i < 3; i++) { yield i; } for (;;) { yield; break; } for (var k in xs) { yield k; } for (const v of xs) { yield v; }\n  switch (yield) { case 1: yield 2; break; case yield 3: case 4: return 5; default: yield 6; } switch (c) { case 1: yield 7; }\n  L: for (const a of xs) { for (;;) { if (a) continue L; if (c) break L; yield a; } } M: { if (c) break M; yield; }\n  if (c) return; while (c) { c(); if (c) break; } yield; throw c; }\n',
    'generators-try': 'declare const c: any;\nfunction* g() { try { yield 1; } catch (e) { e; yield e; const f = () => e; } try { yield 2; } finally { c(); } try { yield 3; } catch { c(); } finally { yield 4; }\n  try { try { yield; } catch (e) { e; } } catch (e) { e; } try { c(); } catch (x) { x; } try { yield; } catch ({ message }) { message; return message; } }\n',
    'async': 'declare const a: any;\nasync function b() { await a; return await a + 1; }\nexport async function c(x = 1, ...r) { try { await x; } catch (e) { await e; } finally { a(); } }\nconst d = async () => { for (const v of a) { await v; } };\nconst e = async x => x;\nclass F { async g() { return this.h; } static async i() { super.toString(); } h: any; }\nasync function j() { return arguments.length + await a; }\nconst k = async function () { return () => this; };\n',
    'async-generators': 'declare const a: any;\nasync function* b() { await a; yield 1; yield* a; return 2; }\nasync function c() { for await (const x of a) { x; } }\nconst d = { async *e() { yield await a; } };\n',
    'misc': 'declare const a: any, b: any;\nconst c = a ** 2; let d = 1; d **= 2; const e = a?.b?.c ?? b; a ||= b; a &&= b; a ??= b;\nconst { f, ...g } = a; const h = { ...a, i: 1, ...b }; let j; ({ j, ...a.k } = b);\nfunction l({ m, ...n }) { return n; }\ntry { a(); } catch { b(); }\nclass O { #p = 1; static q = 2; r = () => this.#p; }\n',
    'exports': 'export class A {}\nexport const b = 1, c = () => 2;\nexport let [d] = [3];\nexport function e() {}\nclass F {}\nexport { F, F as G };\n',
  };
  for (const [name, source] of Object.entries(older5)) {
    cases.push(one(`es5-${name}`, source, { target: 1 }));
    cases.push(one(`es5-${name}-iteration`, source, { target: 1, downlevelIteration: true }));
    cases.push(one(`es5-${name}-commonjs`, source, { target: 1, module: 1 }));
  }
  for (const [name, source] of Object.entries(older)) {
    cases.push(one(`es5-older-${name}`, source, { target: 1 }));
  }
  cases.push({ name: 'commonjs-jsx', files: [['file:///main.tsx', 'import React from "react";\nexport const a = <div />, b = <></>;\n'], ['file:///react.d.ts', 'declare module "react" { const React: any; export default React; }\ndeclare namespace JSX { interface IntrinsicElements { div: any } }\n']], options: { module: 1, jsx: 2 } });
  cases.push(one('commonjs-jsx-automatic', 'export const a = <div><span /></div>;\n', { module: 1, jsx: 4 }, 'tsx'));
  cases.push(one('tsx', 'const a: number = 1;\nexport const b = <div id={a as any}>x</div>;\n', { jsx: 1 }, 'tsx'));
  // Programs of the other checks: mostly types, classes and expressions.
  cases.push(...require('./ts-check-cases.cjs')(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-real.cjs')());
  // The same programs written for ES5.
  for (const c of [...require('./ts-check-cases.cjs')(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-real.cjs')()]) {
    cases.push({ ...c, name: `es5-prog-${c.name}`, options: { ...c.options, target: 1 } });
  }
  // Source maps of the other cases.
  const mapped = cases.filter((c, i) => i % 3 === 0 && !c.options?.noEmit);
  for (const c of mapped) {
    cases.push({ ...c, name: `map-${c.name}`, options: { ...c.options, sourceMap: true } });
  }
  const source = '// head\nexport const a = "héllo";\n/* b */ function f(x: number) { return x; }\n';
  for (const [name, options] of [['inline', { inlineSourceMap: true }], ['sources', { sourceMap: true, inlineSources: true }], ['root', { sourceMap: true, sourceRoot: 'src' }], ['inline-sources', { inlineSourceMap: true, inlineSources: true }], ['bom', { sourceMap: true, emitBOM: true }]]) {
    cases.push(one(`map-option-${name}`, source, options));
  }
  for (const options of [{ noEmit: true }, { noEmit: false }, { emitBOM: true }]) {
    cases.push(one(`more-${Object.keys(options)}-${Object.values(options)}`, 'export const a: number = 1;\n', options));
  }
  // ES3 is gone as a target: what asks for it gets ES5, and is told.
  const old = 'export class A { x = 1; get y() { return 2; } m(...r: number[]) { return [...r]; } }\nexport const f = (o: { a?: number }) => o.a ?? 1;\n';
  for (const options of [{ target: 0 }, { target: 0, module: 99 }, { target: 0, sourceMap: true }, { target: 0, declaration: true }]) {
    cases.push(one(`es3-${Object.entries(options).join('-')}`, old, options));
  }
  return cases;
};
