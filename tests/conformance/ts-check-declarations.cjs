// Cases of the declaration file a file is written with.
const one = (name, source, options = {}, files = []) => ({ name, files: [[`file:///main.ts`, source], ...files], options: { declaration: true, ...options } });

const written = {
  'consts': 'export const a = 1, b = "x", c = true, d = -1, e = 1n, f = `t`;\nexport let g = 1, h = "x", i = null, j = undefined;\nexport const k: number = 2;\nexport var l;\nconst hidden = 1;\n',
  'objects': 'export const o = { a: 1, b: "s", c: [1, 2], d: { e: true }, f() { return 1; }, g: () => "x", "h i": null, 1: 2 };\nexport const arr = [{ a: 1 }, { b: 2 }];\nexport const tuple = [1, "a"] as const;\nexport const empty = {};\n',
  'functions': 'export function f(a: number, b = "x", ...c: boolean[]) { return a; }\nexport function g(a?: string): void {}\nexport async function h() { return 1; }\nexport function* i() { yield 1; }\nexport const j = async (x: number) => x;\nexport function k<T extends object = {}>(t: T) { return { t }; }\nexport function over(a: string): void;\nexport function over(a: number): void;\nexport function over(a: any) {}\nexport function ds({ a, b }: { a: number; b: string }, [c]: number[] = []) {}\n',
  'classes': 'export class A { p = 1; private q = "x"; protected r?: number; readonly s = 2; static t = [1]; #u = 1; declare v: string;\n  constructor(a: number, public b = "y", private c?: boolean) {}\n  m(x: string) { return x; } private n() {} get g() { return this.p; } set g(v) {} get only() { return 1; } static sm<T>(t: T): T { return t; } }\nexport class B extends A { constructor() { super(1); } m(x: string) { return x + 1; } }\nexport abstract class C<T = string> implements I { abstract a(): T; x!: T; }\nexport interface I { x: unknown }\n',
  'class-expressions': 'export function mixin<T extends new (...args: any[]) => object>(Base: T) { return class extends Base { added = 1; }; }\nclass Base {}\nexport class D extends mixin(Base) {}\nexport const E = class { e = 1; };\n',
  'types': '/** Doc. */\nexport interface I<T> extends Array<T> { (x: T): void; new (): I<T>; [k: string]: any; readonly a?: T; m?(): this; }\nexport type U = "a" | "b" | { c: number } | ((x: number) => void) | keyof typeof globalThis;\nexport type M<T> = { [K in keyof T]?: T[K] extends infer V ? V : never };\nexport enum E { a, b = 5, c, d = "s", e = d, f = 1 << 3 }\nexport const enum F { x = -1 }\nexport declare namespace N { const n: number; }\n',
  'namespaces': 'namespace Hidden { export interface H { a: number } export const v = 1; }\nexport const uses: Hidden.H = { a: Hidden.v };\nexport namespace N { const a = 1; export const b = a; export namespace M { export type T = typeof b; } }\nexport namespace Outer.Inner { export class C {} }\ndeclare global { interface Window { extra: string } }\n',
  'private-types': 'interface Local { a: number }\nclass Other { o = 1 }\nexport function f(): Local { return { a: 1 }; }\nexport const g = new Other();\ntype Alias = string;\nexport let h: Alias;\nexport const i = f();\n',
  'exports': 'const a = 1; const b = 2; type T = number; interface I {}\nexport { a, b as c, T, I };\nexport default a + b;\n',
  'default-class': 'export default class { m() { return 1; } }\n',
  'default-function': 'export default function () { return "x"; }\n',
  'export-equals': 'class A { static x = 1; }\nexport = A;\n',
  'script': 'var a = 1; let b = "s"; function f() {} class C {} interface I {} type T = I; namespace N { export const n = 1; }\n',
  'comments': '// line\n/** module doc */\n\n/** a doc */\nexport const a = 1; // trailing\n/* block */\nexport const b = 2;\n/**\n * multi\n * @param x the x\n */\nexport function f(x: number /** inline */) {}\nexport class C {\n  /** p */ p = 1;\n  /// triple\n  m() {}\n}\n',
  'destructuring': 'declare const o: { a: number; b: { c: string }; d: boolean[] };\nexport const { a, b: { c }, d: [first, ...rest] } = o;\n',
  'expando': 'export function f() {}\nf.a = 1;\nf.b = "x";\nexport const g = () => {};\ng.c = true;\n',
  'late-bound': 'export const key = "k";\nexport const sym: unique symbol = Symbol();\nexport const o = { [key]: 1, [sym]: 2 };\nexport class C { [key] = 1; [sym]() {} ["lit"] = 2; }\n',
  'generics': 'export const id = <T,>(t: T) => t;\nexport function make<T>(t: T) { return { get: () => t, set(v: T) {} }; }\nexport const made = make({ deep: { er: [1] } });\nexport function cond<T>(t: T) { return t as T extends string ? "s" : "n"; }\n',
  'import-types': 'import { make, Shape } from "./m";\nimport * as ns from "./m";\nimport def from "./m";\nexport const a = make();\nexport const b: Shape = a;\nexport const c = ns.value;\nexport const d = def;\nexport * from "./m";\nexport { make };\n',
  'inaccessible': 'export function f() { class Local { a = 1 } return new Local(); }\n',
  'isolated': 'export const a = 1 + 1;\nexport function f() { return "x"; }\n',
  'imported-types': 'import { make, Box, Color, box } from "./types";\nexport const a = make(1);\nexport function f() { return new Box("s"); }\nexport const c = Color.Red;\nexport let d = Color.Red;\nexport const e = box;\n',
  'members': 'export class A { set only(v: number) {} get(k?: string): this { return this; } [n: number]: string; static make() { return new A(); } }\nexport abstract class B { protected abstract p?(): void; constructor(protected readonly x = 1, y?: string) {} }\nexport class C<T extends string = "a"> { m<U>(t: T, u?: U) { return [t, u] as const; } o(a: number): void; o(a: string): void; o(a: any) {} }\n',
  'satisfies': 'export const a = { x: 1 } satisfies { x: number };\nexport const b = (x: number) => (y: string) => x + y;\nexport const c = async <T,>(t: T) => [t];\nexport const d = [1, "a", { e: null }];\nexport const f = Math.random() > 0.5 ? { a: 1 } : { b: "x" };\n',
  'recursive': 'export function f() { type R = { next: R | null }; const r: R = { next: null }; return r; }\nexport const g = () => g;\nexport function h(n: number) { return { n, again: () => h(n + 1) }; }\n',
  'augment': 'import { Box } from "./types";\ndeclare module "./types" { interface Box { extra: number } }\nexport const b: Box | null = null;\n',
  'alias-namespace': 'export namespace N { export namespace M { export const v = 1; export interface I {} } }\nexport import A = N.M;\nimport B = N.M;\nexport const b: B.I = {};\nexport default N;\n',
  'copied-inside': 'export namespace N {\n  export interface Box<T, U = T> { t: T; u: U }\n}\ndeclare function make<T>(t: T): { get(n: N.Box<string, number>): T; set: <K extends keyof N.Box<T>>(k: K, v?: N.Box<T>[K]) => void };\nexport const a = make(1);\nexport function f(x: { [key: string]: typeof a | null; readonly r?: [first: N.Box<1>, ...rest: string[]] }) { return { x, y: (p: Array<number> = [], ...q: typeof x.r[]) => p }; }\nexport const o = {\n  /** one */\n  one: (n: N.Box<number>) => n,\n  /**\n   * two\n   */\n  two(this: void, k: "a" | `b${string}`): k is "a" { return k === "a"; },\n};\nexport class C { m() { return { inner: (v: unique symbol | N.Box<any>) => v }; } }\n',
  'jsdoc-kept': '/** Top. */\nexport class A {\n  /** Field. */\n  a = 1;\n  // gone\n  /** Method. */\n  m(/** p */ p: number) {}\n}\n/** Fn. */\nexport const f = (/** x */ x: number) => x;\nexport const o = {\n  /** prop */\n  p: 1,\n  /** meth */\n  m() {},\n};\n',
  'unions': 'export const long = null as unknown as "alpha" | "beta" | "gamma" | "delta" | "epsilon" | "zeta" | "eta" | "theta" | "iota" | "kappa" | "lambda" | "mu";\nexport let pick = [long, 1 as const, true as boolean];\nexport const big = { aaaaaaaaaa: 1, bbbbbbbbbbbbbbb: "x", cccccccccccccccc: true, dddddddddddddddddd: [1], eeeeeeeeeee: { f: 1 } };\n',
  'isolated-fine': 'export const a = 1, b: string = "x";\nexport function f(x: number = 1): number { return x; }\nexport const g = (): void => {};\nexport class C { p: number = 1; q = "s"; m(): void {} }\n',
  'isolated-errors': 'export class C { m() { return Math.random(); } }\n',
};

const types = ['file:///types.ts', 'export interface Box { value: string }\nexport class Box { constructor(public v?: string) {} }\nexport enum Color { Red, Green }\nexport interface Shape<T> { t: T }\ninterface Hidden { h: number }\nexport const box: Hidden = { h: 1 };\nexport function make<T>(t: T): Shape<T> { return { t }; }\n'];
const dependency = ['file:///m.ts', 'export interface Shape { area: number }\nclass Hidden { h = 1 }\nexport function make() { return { area: 1, hidden: new Hidden() }; }\nexport const value: Shape | null = null;\nexport default class D {}\n'];

module.exports = () => {
  const cases = [];
  for (const [name, source] of Object.entries(written)) {
    const files = source.includes('"./m"') ? [dependency] : source.includes('"./types"') ? [types] : [];
    cases.push(one(name, source, {}, files));
    cases.push(one(`${name}-strict`, source, { strict: true, target: 9, module: 99 }, files));
    cases.push(one(`${name}-commonjs`, source, { module: 1, declarationMap: true }, files));
  }
  cases.push(one('only', written.classes, { emitDeclarationOnly: true }));
  cases.push(one('isolated-option', written.isolated, { isolatedDeclarations: true }));
  cases.push(one('isolated-option-fine', written['isolated-fine'], { isolatedDeclarations: true }));
  cases.push(one('isolated-option-errors', written['isolated-errors'], { isolatedDeclarations: true }));
  cases.push(one('strip', '/** @internal */\nexport const a = 1;\nexport class C { /** @internal */ x = 1; y = 2; }\n', { stripInternal: true }));
  cases.push(one('dir', written.consts, { declarationDir: 'types', outDir: 'out' }));
  cases.push(one('no-comments', written.comments, { removeComments: true }));
  cases.push(one('written-returns', 'declare function Base(n: number): new () => { a: number };\ndeclare function make(): { b: number; c(x: number): { d: string } };\ndeclare const f: (x: { e: number }) => { g: number };\nexport const h = Base(1);\nexport const i = make();\nexport const j = f;\nexport class K extends Base(2) {}\n', {}));
  // Names that the declaration file cannot use, each with the error that says so.
  const unusable = 'export function f() { class Local { private a = 1 } return new Local(); }\nexport const b = f();\n';
  const errors = {
    'error-anonymous-private': unusable,
    'error-unique': 'declare const s: unique symbol;\nexport function f() { const local: unique symbol = null as any; return local; }\n',
    'error-default': 'export default (class { private p = 1 });\n',
    'error-extends': 'declare function mix(): new () => object;\nexport class A extends (class { private q = 1 }) {}\n',
    'error-unserializable': 'declare const s: unique symbol;\ndeclare function f<K extends PropertyKey>(k: K): { [P in K]: number };\nexport const x = f(s);\nexport class C { m() { return f(s); } }\n',
    'error-return': 'export class C { m() { return class { protected p = 1 }; } static s() { return class { private p = 1 }; } }\n',
    'error-this': 'export const o = { m() { return this; }, self: null as unknown };\nexport class C { make() { return { me: this }; } }\n',
  };
  for (const [name, source] of Object.entries(errors)) {
    cases.push(one(name, source, {}));
    cases.push(one(`${name}-strict`, source, { strict: true, target: 9, module: 99 }));
  }
  // One of each place a private name can be met.
  const names = {
    'error-names-class': 'export default {} as any;\ninterface P { x: number }\ndeclare const p: P;\nclass Q { q = 1 }\nexport class C<T extends P> extends Q implements P {\n  x = 1;\n  a: P = p;\n  static b: P = p;\n  private c: P = p;\n  constructor(d: P, public e: P, private f: P) { super(); }\n  g(h: P): P { return h; }\n  static i(j: P) { return j; }\n  get k(): P { return p; }\n  set k(v: P) {}\n  static get l() { return p; }\n  static set l(v: P) {}\n  [n: string]: any;\n  m<U extends P>(u: U) { return u; }\n}\n',
    'error-names-interface': 'export default 1;\ninterface P { x: number }\nexport interface I<T extends P = P> extends P {\n  a: P;\n  b(c: P): P;\n  <U extends P>(d: P): P;\n  new <V extends P>(e: P): P;\n  [f: string]: P;\n}\nexport type A<T extends P = P> = P | T;\nexport type M = { [K in keyof P]: P[K] };\nexport type F = <U extends P>(a: P) => P;\nexport type N = new (a: P) => P;\nexport type Z<T> = T extends infer U extends P ? U : never;\n',
    'error-names-values': 'export {};\nclass L { private x = 1 }\ndeclare function make(): L;\nexport const a = make();\nexport let [b, c] = [make(), 1];\nexport const { d } = { d: make() };\nexport function f(x = make()) { return x; }\nexport const g = (y: L) => y;\nexport default make();\nexport const o = { m: make(), n(p: L) { return p; } };\n',
    'error-names-alias': 'export default 1;\nimport fs = N.inner;\nnamespace N { export namespace inner { export interface T {} } }\nexport import other = fs;\nnamespace H { interface Hidden {} export const h: Hidden = {}; export function make(): Hidden { return {}; } }\nexport const v = H.make();\nexport const w = H.h;\nexport let q: typeof H.h;\n',
  };
  for (const [name, source] of Object.entries(names)) {
    cases.push(one(name, source, {}));
    cases.push(one(name + '-strict', source, { strict: true, target: 9, module: 99 }));
  }
  // A module a type comes from is named as an import in the file would name it.
  const lib = ['lib/shapes.ts', 'export interface Shape { s: number }\nexport class Box<T> { v!: T }\nexport enum Kind { A, B }\nexport function make(): Shape { return { s: 1 }; }\nexport function box(): Box<Shape> { return new Box(); }\nexport const kind = () => Kind.A;\nexport namespace NS { export interface Inner { n: 1 } export const inner: Inner = { n: 1 }; }\n'];
  const barrel = ['lib/index.ts', 'export * from "./shapes";\nimport { make } from "./shapes";\nexport const again = make;\n'];
  for (const [name, user] of Object.entries({
    'import-type': 'import { make, box, kind, NS } from "./lib/shapes";\nexport const a = make();\nexport const b = box();\nexport const c = kind();\nexport const d = NS.inner;\nexport class C { e = make(); f() { return box(); } }\nexport default make;\n',
    'import-type-index': 'import { again } from "./lib";\nexport const a = again();\n',
    'import-type-extension': 'import { again } from "./lib/index.js";\nexport const a = again();\n',
    'import-type-namespace': 'import * as s from "./lib/shapes";\nexport const a = s.make();\nexport const b = s.box();\n',
  })) {
    cases.push({ name: 'declarations-' + name, files: [lib, barrel, ['main.ts', user]], options: { declaration: true, module: 99, target: 9, moduleResolution: 2 } });
  }
  cases.push({ name: 'declarations-import-type-package', files: [['node_modules/dep/index.d.ts', 'export interface Deep { d: number }\nexport declare function get(): Deep;\n'], ['node_modules/@types/other/sub.d.ts', 'export interface S { s: 1 }\nexport declare const s: S;\n'], ['app/a.ts', 'import { get } from "dep";\nimport { s } from "other/sub";\nexport const mine = { get, s };\n'], ['app/main.ts', 'import { mine } from "./a";\nexport const value = mine.get();\nexport const other = mine.s;\n']], options: { declaration: true, module: 1, target: 9, moduleResolution: 2 } });
  cases.push({ name: 'declarations-error-other-module', files: [['other.ts', 'interface Secret { s: number }\nexport function get(): Secret { return { s: 1 }; }\nexport class K { private p = 1; }\nexport const anon = class { private z = 1; };\n'], ['main.ts', 'import { get, anon } from "./other";\nexport const value = get();\nexport const made = new anon();\nexport class D { field = get(); m() { return get(); } }\nexport default get;\n']], options: { declaration: true, module: 99, target: 9 } });
  cases.push({ name: 'declarations-error-unsafe-import', files: [['node_modules/dep/node_modules/deep/index.d.ts', 'export interface Deep { d: number }\n'], ['node_modules/dep/index.d.ts', 'import { Deep } from "deep";\nexport declare function get(): Deep;\n'], ['main.ts', 'import { get } from "dep";\nexport const value = get();\n']], options: { declaration: true, module: 1, target: 9, moduleResolution: 2 } });
  for (const [name, source] of Object.entries({
    'why-isolated': 'export const a = 1 + 1;\nexport let b;\nexport function f(x, y = Math.random()) { return "x"; }\nexport const g = () => {};\nexport class C { p = Math.PI; m() {} get q() { return this.p; } set r(v) {} }\nexport default 1 + 2;\n',
    'why-isolated-shapes': 'declare function make(): any;\nconst n = 1;\nexport const o = { a: make(), b: { c: make() }, ...o2, n, [make()]: 1, m() {} };\ndeclare const o2: {};\nexport const arr = [1, 2];\nexport const t = [1, make(), ...arr] as const;\nexport class D extends make() {}\nexport enum E { x = n, y = "s".length }\nexport function h() {}\nh.p = 1;\n',
    'why-isolated-more': 'declare function make(): any;\nexport const u = undefined;\nexport const n = null;\nexport const t = `a${1}b`;\nexport const s = `plain`;\nexport const neg = -1;\nexport const par = ((1 as number));\nexport const sat = (make() satisfies number) as number;\nexport const fnType = (a: string, b = 1, ...c: number[]): void => {};\nexport const fnBad = (a = make()) => make();\nexport const fnOne = function (x: number) { return x as number; };\nexport const cls = class {};\nexport function f(a = 1, b?: string, c: number = 2, d: string) { return 1; }\nexport function g(p?: number) { if (p) return 1; return 2; }\nexport async function h() { return 1; }\nexport function* gen() { yield 1; }\n',
    'why-isolated-objects': 'declare function make(): any;\nexport const o = { a: 1, b: "x", c: true, d: { e: [1] }, f: () => 1, g(): number { return 1; }, h() { return make(); }, get i() { return make(); }, set i(v) {}, get j(): string { return ""; }, set k(v: number) {} };\nexport const c = { a: [1, make()], b: [...[1]] } as const;\nexport let arr = [[1]] as const, bad = [make()] as const;\n',
    'why-isolated-classes': 'declare function make(): any;\ndeclare function Base(): new () => object;\nexport class C extends Base() {\n  a = 1;\n  readonly b = "b";\n  static c = make();\n  d?: number;\n  e = null;\n  private f = make();\n  #g = make();\n  constructor(public h = make(), private i = 1, readonly j = 2) { super(); }\n  get k() { return 1; }\n  get l(): number { return 1; }\n  set l(v) {}\n  get m() { return make(); }\n  set m(v: string) {}\n  set n(v) {}\n  o(p = make(), q = 1) {}\n  r() { return this; }\n  [s: string]: any;\n}\nexport interface I { [make()]: number; }\nexport type T = typeof make;\n',
    'why-isolated-enums': 'const x = 1;\ndeclare const y: number;\nexport enum E { a = 1, b = a << 1, c = E.b + 1, d = x, f = "s".length }\nexport enum F { g = E.a, h = E.d }\nexport function ex() {}\nex.prop = 1;\nex["other"] = 2;\nexport const arrow = () => {};\narrow.p = "";\nexport default { a: make() };\ndeclare function make(): any;\n',
    'why-isolated-undefined': 'export function f(a = 1, b: string) {}\nexport function g(a: number | string = 1, b: () => void) {}\nexport class C { constructor(public a = 1, b: number) {} m(x: typeof C = C, y: number) {} }\n',
  })) {
    cases.push(one(name, source, { isolatedDeclarations: true }));
    cases.push(one(name + '-strict', source, { isolatedDeclarations: true, strict: true, target: 9, module: 99 }));
  }
  for (const [name, source, options] of [
    ['consts', written.consts, {}], ['private-types', written['private-types'], { declaration: false }], ['inaccessible', 'export function f() { class Local { private a = 1 } return new Local(); }\nexport const b = 2;\n', {}],
    ['no-emit', written.consts, { noEmit: true }], ['errors', 'export const a: number = "x";\n', { noEmitOnError: true }],
  ]) {
    cases.push(one(`ask-dts-${name}`, source, { ...options, askOnlyDts: true }));
    cases.push(one(`ask-force-${name}`, source, { ...options, askForceDts: true }));
    cases.push(one(`ask-both-${name}`, source, { ...options, askOnlyDts: true, askForceDts: true }));
  }
  for (const [name, source] of Object.entries(written)) {
    const files = source.includes('"./m"') ? [dependency] : source.includes('"./types"') ? [types] : [];
    cases.push(one(`${name}-amd-one-file`, source, { module: 2, outFile: 'file:///out.js' }, files));
    cases.push(one(`${name}-only-one-file`, source, { emitDeclarationOnly: true, outFile: 'file:///out.js', declarationMap: true }, files));
  }
  // Reference comments that a declaration file keeps.
  const other = ['file:///sub/other.ts', 'declare const other: number;\n'];
  const ambient = ['file:///global.d.ts', 'declare const ambient: string;\n'];
  const typed = ['file:///node_modules/@types/pkg/index.d.ts', 'declare const pkg: number;\n'];
  const directives = '/// <reference path="./sub/other.ts" preserve="true" />\n/// <reference path="./global.d.ts" preserve="true" />\n/// <reference path="./missing.ts" preserve="true" />\n/// <reference path="./sub/other.ts" />\n/// <reference types="pkg" preserve="true" />\n/// <reference types="pkg" resolution-mode="import" preserve="true" />\n/// <reference types="pkg" />\n/// <reference lib="es2015.promise" preserve="true" />\n/// <reference lib="es2015.collection" />\n';
  for (const [name, source] of [
    ['references', directives + 'export const a = 1;\n'],
    ['references-script', directives + 'const s = 1;\n'],
    ['references-amd', '/// <amd-module name="named" />\n/// <amd-dependency path="dep" name="d" />\n/// <amd-dependency path="other" />\nexport const a = 1;\n'],
    ['references-header', '/** @license kept */\n\n/// <reference path="./sub/other.ts" preserve="true" />\n\n// dropped\n\n/** Doc. */\nexport const a = 1;\n'],
    ['references-shebang', '#!/usr/bin/env node\n/// <reference path="sub/other.ts" preserve="true" />\nexport const a = 1;\n'],
    ['references-no-default-lib', '/// <reference no-default-lib="true"/>\n// kept?\n/** Doc. */\nexport const a = 1;\n'],
  ]) {
    cases.push(one(name, source, { declarationMap: true }, [other, ambient, typed]));
    cases.push(one(`${name}-out-dir`, source, { declarationDir: 'types/deep', outDir: 'out' }, [other, ambient, typed]));
    cases.push(one(`${name}-one-file`, source, { emitDeclarationOnly: true, outFile: 'file:///out.js', module: 2 }, [other, ambient, typed]));
  }
  // Every TypeScript program the other features are compared on.
  for (const c of [...require('./ts-check-cases.cjs')(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-real.cjs')()]) {
    cases.push({ ...c, name: `prog-${c.name}`, options: { ...c.options, declaration: true } });
  }
  return cases;
};
