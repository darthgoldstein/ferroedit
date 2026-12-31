// Less travelled checker paths, one or more cases each.
const strict = { strict: true };
const one = (name, source, options = strict, file = 'main.ts') => ({ name: `gap-${name}`, options, files: [[`file:///${file}`, source]] });
const many = (name, files, options = strict) => ({ name: `gap-${name}`, options, files: Object.entries(files).map(([f, s]) => [`file:///${f}`, s]) });

module.exports = () => [
  many('import-ts-extension', {
    'lib.ts': 'export const a = 1;\nexport interface T {}\n',
    'view.tsx': 'export const b = 2;\n',
    'main.ts': "import { a } from './lib.ts';\nimport type { T } from './lib.ts';\nimport { b } from './view.tsx';\nexport * from './lib.ts';\nconst c = import('./lib.ts');\nimport x = require('./lib.ts');\nlet t: import('./lib.ts').T;\na; b;\n",
  }, { strict: true, module: 99 }),
  many('import-js', {
    'lib.js': 'export const a = 1;\nexport default function () {}\n',
    'cjs.js': 'module.exports = { b: 2 };\n',
    'global.js': 'var g = 1;\n',
    'main.ts': "import d, { a } from './lib.js';\nimport * as ns from './cjs.js';\nimport c from './cjs';\nimport './global.js';\nimport { z } from './global';\nd(); a; ns.b; c;\n",
  }, { strict: true, allowJs: true, module: 99 }),
  many('import-js-untyped', {
    'lib.js': 'module.exports = 1;\n',
    'main.ts': "import a from './lib';\nimport b = require('./lib.js');\na; b;\n",
  }),
  many('pattern-modules', {
    'types.d.ts': 'declare module "*.css" { const classes: { [name: string]: string }; export default classes; }\ndeclare module "virtual:*" { export const id: string; }\ndeclare module "*!text";\ndeclare module "*.special.css" { export const special: number; }\n',
    'main.ts': "import styles from './a.css';\nimport { id } from 'virtual:config';\nimport t from 'x!text';\nimport { special } from './b.special.css';\nimport { nope } from './c.css';\nimport('virtual:other').then(m => m.id);\nstyles.foo; id; t; special;\n",
  }, { strict: true, module: 99 }),
  many('type-export-star', {
    'lib.ts': 'export class A {}\nexport const b = 1;\n',
    're.ts': "export type * from './lib';\n",
    'ns.ts': "export type * as ns from './lib';\n",
    'main.ts': "import { A, b } from './re';\nimport { ns } from './ns';\nnew A(); b; new ns.A();\nlet x: A; let y: ns.A;\n",
  }, { strict: true, module: 99 }),
  many('js-default', {
    'cjs.js': 'exports.a = 1;\nexports.__esModule = true;\n',
    'esm.js': 'export const b = 1;\n',
    'obj.js': 'module.exports = function () {};\n',
    'main.ts': "import a from './cjs';\nimport b from './esm';\nimport c from './obj';\nimport * as n from './obj';\na; b; c(); n();\n",
  }, { strict: true, allowJs: true, module: 1, esModuleInterop: true }),
  many('node-modes', {
    'lib.ts': 'export default class A {}\nexport const b = 1;\n',
    'eq.cts': 'const x = { y: 1 };\nexport = x;\n',
    'esm.mts': 'export const m = 1;\nexport default 2;\n',
    'main.ts': "import A, { b } from './lib.js';\nimport x = require('./eq.cjs');\nimport d from './eq.cjs';\nimport m from './esm.mjs';\nimport n = require('./esm.mjs');\nimport * as ns from './esm.mjs';\nexport = x;\nnew A(); d.y; m; n.m; ns.m;\nawait b;\nimport.meta;\n",
    'other.mts': "import d from './eq.cjs';\nimport { y } from './eq.cjs';\nimport z from './lib.js';\nconst r = await import('./lib.js');\nd.y; y; z; r.default;\nexport = 1;\n",
  }, { strict: true, module: 199, target: 99 }),
  many('node16-modes', {
    'eq.cts': 'export const y = 1;\n',
    'main.mts': "import x = require('./eq.cjs');\nimport d from './eq.cjs';\nx.y; d.y;\n",
  }, { strict: true, module: 100, target: 99 }),
  many('js-imports-checked', {
    'lib.ts': 'export interface I {}\nexport const v = 1;\nexport default 2;\n',
    'main.js': "import { I, v } from './lib';\nimport * as lib from './lib';\nimport def from './lib';\nconst { I: J } = require('./lib');\nexport { I, v };\nimport x = require('./lib');\nimport { nope } from './lib';\nv; lib; def;\n",
    'interop.js': "const a = require('./lib');\nimport b = require('./lib');\nmodule.exports.x = a;\nexports['y'] = b;\nmodule.exports = require('./lib').v;\n",
  }, { strict: true, allowJs: true, checkJs: true, module: 99 }),
  many('js-invalid-import', {
    'eq.d.ts': 'declare const x: number;\nexport = x;\n',
    'main.js': "import { x } from './eq';\nimport { toString } from './eq';\nx; toString;\n",
  }, { strict: true, allowJs: true, checkJs: true, module: 1 }),
  many('verbatim-namespaces', {
    'main.ts': "namespace N { export const a = 1; }\nnamespace T { export interface I {} }\ndeclare namespace D { const b: number; }\nexport {};\n",
    'script.ts': "namespace S { export const c = 1; }\n",
  }, { strict: true, verbatimModuleSyntax: true, module: 99 }),
  many('isolated-aliases', {
    'lib.ts': 'export interface I {}\nexport type T = I;\nexport const v = 1;\nexport class C {}\n',
    'main.ts': "import { I, T, v, C } from './lib';\nimport type { I as J } from './lib';\nexport { I, J };\nexport type { T };\nconst I2 = 1;\nimport Q = J;\nexport default T;\nlet x: I = {}; v; new C();\n",
    'clash.ts': "import { I } from './lib';\nconst I = 1;\nexport const z: I = {};\n",
  }, { strict: true, isolatedModules: true, module: 99 }),
  many('preserve-aliases', {
    'lib.ts': 'export interface I {}\nexport const v = 1;\n',
    'main.ts': "import { I, v } from './lib';\nimport x = require('./lib');\nexport { I, v };\nx.v;\n",
    'cjs.ts': "const q = require('./lib');\nexport = q;\n",
    'mixed.ts': "import a = require('./lib');\nexport const b = a.v;\n",
  }, { strict: true, module: 200, target: 99 }),
  many('verbatim-assignments', {
    'lib.ts': 'export interface I {}\nexport const v = 1;\nexport default class D {}\n',
    'a.ts': "import { I } from './lib';\nexport = I;\n",
    'b.ts': "import { I } from './lib';\nexport default I;\n",
    'c.ts': "import type D from './lib';\nexport default D;\n",
    'd.ts': "import type D from './lib';\nexport = D;\n",
    'e.ts': "interface X {}\nexport default X;\n",
    'f.ts': "const y = 1;\nexport = y;\n",
  }, { strict: true, verbatimModuleSyntax: true, module: 99 }),
  many('isolated-assignments', {
    'lib.ts': 'export interface I {}\n',
    'a.ts': "import { I } from './lib';\nexport = I;\n",
    'b.ts': "import type { I } from './lib';\nexport default I;\n",
  }, { strict: true, isolatedModules: true, module: 1 }),
  one('decorator-metadata', `declare function d(a: any, b?: any): void;\nimport { T, U } from './lib';\nimport type { V } from './lib';\nclass C { @d x: T; @d m(y: U): T { return y as any; } @d z: V; }\n`, { strict: false, experimentalDecorators: true, emitDecoratorMetadata: true, isolatedModules: true, module: 99 }),
  one('decorator-uncallable', `const d = 1;\nclass C { @d x: number; @d() m() {} @(d as any) n() {} }\nclass D { @((a: string, b: number, c: boolean, e: any) => {}) f() {} }\n`, { strict: true, experimentalDecorators: true }),
  one('decorator-names', `declare function d(a: any, b: any, c?: any): void;\nclass C { @d [1n]: number; @d "s t"() {} @d #p = 1; @d [Symbol.iterator]() {} }\n`, { strict: true, experimentalDecorators: true, target: 99 }),
  many('isolated-exports', {
    'lib.ts': 'export interface I { a: number }\nexport type T = string;\nexport const v = 1;\nexport const enum E { A }\ndeclare const enum F { B }\nexport { F };\n',
    'main.ts': "import { I, T, v, E, F } from './lib';\nimport type { T as U } from './lib';\nexport { I, T, v };\nexport { U };\nexport default I;\nE.A; F.B; let x: I; U;\nexport * from './lib';\nexport = v;\n",
  }, { strict: true, isolatedModules: true, module: 99 }),
  many('verbatim', {
    'lib.ts': 'export interface I { a: number }\nexport type T = string;\nexport const v = 1;\nexport const enum E { A }\nexport default class D {}\n',
    'main.ts': "import D, { I, T, v, E } from './lib';\nimport * as ns from './lib';\nexport { I, v };\nexport default T;\nE.A; new D(); let x: ns.I;\nimport Q = ns.I;\n",
    'other.ts': "export = 1;\n",
    'third.ts': "interface X {}\nexport = X;\n",
  }, { strict: true, verbatimModuleSyntax: true, module: 99 }),
  many('synthetic-default', {
    'lib.ts': 'declare function f(): void;\nexport default f;\nexport const a = 1;\n',
    'eq.d.ts': 'declare const x: { y: number };\nexport = x;\n',
    'main.ts': "import * as f from './lib';\nimport h = require('./lib');\nimport * as e from './eq';\nimport d from './eq';\nf.a; h.default(); e.y; d.y; e.default;\nconst z = import('./eq').then(m => m.default.y);\nconst w = import('./lib').then(m => m.default());\n",
  }, { strict: true, module: 1, esModuleInterop: true }),
  one('untyped-more', `declare const anything: any;\nanything\`x\${1}\`;\nnew anything();\nclass A extends (anything as any) { constructor() { super(); } }\nclass B { @(anything) m() {} }\ndeclare const fn: Function;\nfn(); new fn();\nfn\`y\`;\n`, { strict: true, experimentalDecorators: true }),
  one('generic-returns-generic', `declare function compose<A, B>(f: (a: A) => B): (a: A) => B;\ndeclare function id<T>(t: T): T;\ndeclare function pipe<A extends any[], B, C>(ab: (...args: A) => B, bc: (b: B) => C): (...args: A) => C;\ndeclare function list<T>(a: T): T[];\ndeclare function box<V>(x: V): { value: V };\nconst f = pipe(list, box);\nconst n: number = f(1);\nconst g = compose(id);\nconst h = pipe(id, compose);\n`),
  one('spread-labels', `function f<T extends unknown[]>(...args: T): T { return args; }\ndeclare const pair: [a: string, b: number];\ndeclare const plain: [boolean, symbol];\nconst a: 1 = f(...pair, ...plain);\nconst b: 1 = f(1, ...pair);\n`),
  one('type-argument-heads', `declare function f<T extends string>(x: T): void;\ndeclare namespace JSX { interface Element {} interface ElementClass {} interface IntrinsicElements {} }\nfunction C<T extends string>(p: { v: T }) { return null as any as JSX.Element; }\nconst a = <C<number> v={1} />;\ndeclare function tag<T extends string>(s: TemplateStringsArray): void;\ntag<number>\`x\`;\nclass B<T extends string> {}\nclass D extends B<number> {}\nfunction dec<T extends string>(a: any, b: any) {}\n`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('aliased-index', `interface M { a: { x: 1 }; b: { y: 2 } }\ntype V<K extends keyof M> = M[K];\ndeclare let v: M["a" | "b"];\nfunction f(m: M, k: "a" | "b") { type W = M[typeof k]; const w: W = 1 as any; m[k] = 1; m[k] = w; let q: 1 = w; }\n`),
  one('return-mapper', `declare function make<T>(f: (x: T) => void): T;\ndeclare function wrap<U>(u: U): (cb: (u: U) => void) => U;\nconst a: string = make(x => {});\nfunction g<R>(r: () => R): R { return r(); }\nconst b: { (x: number): number } = g(() => x => x);\nconst c: Promise<[number, string]> = Promise.all([1, "a"].map(x => x)) as any;\ndeclare function on<T>(): (handler: (t: T) => T) => void;\nconst d: (handler: (t: number) => number) => void = on();\n`),
  many('import-attributes', {
    'data.json': '{ "a": 1 }\n',
    'main.ts': "import j from './data.json' with { type: 'json' };\nexport * from './data.json' with { type: \"json\", other: 'x' };\nconst k = import('./data.json', { with: { type: 'json' } });\nj.a;\n",
  }, { strict: true, resolveJsonModule: true, module: 99 }),
  one('qualified-jsdoc-link', `namespace N { export interface I { m(): void } }\n/** See {@link N.I} and {@link N.I#m} and {@see N.I.m}. */\nfunction f() {}\nf();\n`),
  one('optional-assertion', `declare const a: { b?: { ok(x: unknown): asserts x } } | undefined;\nfunction f(x: string | undefined) { a?.b?.ok(x); x.length; }\nif (a?.b?.ok(1)) {}\n`),
  one('js-override', `class A { m() {} n = 1; }\nclass B extends A { /** @override */ m() {} /** @override */ q() {} }\nclass C { /** @override */ z() {} }\nabstract class D {}\nclass E extends A { [Symbol.iterator]() {} /** @override */ ["m" + ""]() {} }\n`, { allowJs: true, checkJs: true, noImplicitOverride: true, strict: true }, 'main.js'),
  one('private-ctor-props', `class A { x: number; "y": string; [k]: boolean; #z: number; constructor() {} }\nconst k = "k";\ndeclare const s: unique symbol;\nclass B { [s]: number; 1: string; constructor() { this[s] = 1; } }\n`),
  one('conditional-identity', `type A<T> = T extends string ? 1 : 2;\ntype B<T> = T extends string ? 1 : 2;\nfunction f<T>() { var x: A<T>; var x: B<T>; var y: T extends number ? T : never; var y: T extends string ? T : never; }\ninterface I<T> { p: A<T> }\ninterface I<T> { p: B<T> }\n`),
  one('js-constructor-return', `function F(a) { this.a = a; }\n/** @type {function(number): F} */\nlet g = F;\n/** @type {(a: number) => number} */\nlet h = F;\nvar o = { x: 1 };\no = F;\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('static-block-props', `class C { static a = C.b; static b = 1; static { C.a; } x = this.y; y = 1; static { this.c; } static c = 2; }\nclass D { static { D.later; const q = D.more; } static later = 1; static more = D.later; }\n`, { strict: true, target: 99, useDefineForClassFields: true }),
  one('for-await-node', `for await (const x of [1]) {}\nawait 1;\n`, { strict: true, module: 100, target: 99 }),
  one('base-parameter', `function f<T>(base: T) { class C extends base {} return C; }\nfunction g<T extends object>(base: T) { return class extends base {}; }\n`),
  one('js-expando-ctor', `class Base { constructor() { this.a = 1; } }\nclass Derived extends Base { get a() { return 2; } }\nclass E extends Base { a = 2; }\nfunction F() { this.b = 1; }\nF.prototype.m = function () { return this.b; };\nvar o = {};\no.p = o.q;\no.q = 1;\nclass G { constructor() { this.x; this.x = 1; this.y.z = 1; } }\n`, { allowJs: true, checkJs: true, strict: true, useDefineForClassFields: true, target: 99 }, 'main.js'),
  one('overload-tags', `/**\n * @overload\n * @param {number} a\n * @returns {number}\n */\n/**\n * @overload\n * @param {string} a\n * @returns {string}\n */\n/** @param {any} a */\nfunction f(a) { return a; }\nf(1); f("a"); f(true);\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('printed-types', `type S<T extends string> = Uppercase<T>;\nfunction f<T extends string>(x: S<T>, y: T[keyof T], z: keyof T & string) { const a: 1 = x; const b: 1 = y; const c: 1 = z; }\nfunction g<T>(x: T extends infer U ? U : never, y: NoInfer<T>) { const a: 1 = x; const b: 1 = y; }\ndeclare function h<const T>(t: T): T;\nconst d: 1 = h;\nfunction i([a, b]: [number, string], { c }: { c: boolean }) {}\nconst e: 1 = null as any as Parameters<typeof i>;\ndeclare let ac: abstract new () => object;\nconst j: 1 = ac;\ndeclare let both: { new (): number; abstract new (x: number): string };\nconst k: 1 = both;\n`),
  one('mapped-shadow', `type M<T> = { [K in keyof T]: T[K] };\nfunction f<T>() { function g<T>(x: M<T>) { const a: 1 = x; return x; } return g; }\nconst h: 1 = f;\nfunction i<K extends string>() { return <K2 extends K>(): { [K in K2]: K } => null as any; }\nconst j: 1 = i;\n`),
  one('js-instance-property', `class A { constructor() { this.x = this.y; this.y = 1; } z = this.w; w = 1; }\nclass B extends A { get x() { return 1; } y = 2; }\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('jsdoc-const-template', `/**\n * @template const T\n * @param {T} t\n * @returns {T}\n */\nfunction f(t) { return t; }\nf([1]);\n/** @typedef {number} const */\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('this-operator', `
class A { n = 0; f() { return this + 1; } g() { const x = this * 2; return x; } h() { return this < 3; } }
`),
  one('exact-optional', `
interface P { a?: number; b?: string }
const p: P = {};
p.a = undefined;
p.b ??= undefined;
function f(q: P) { q.a = Math.random() ? 1 : undefined; }
`, { strict: true, exactOptionalPropertyTypes: true }),
  one('async-es5', `
async function f(): number { return 1; }
async function g(): Promise<number> { await f(); return 2; }
const h = async (x: Promise<string>): Promise<string> => await x;
`, { strict: true, target: 1, lib: ['lib.es2015.d.ts', 'lib.dom.d.ts'] }),
  one('assertion-calls', `
const assert = (x: unknown): asserts x => { if (!x) throw new Error(); };
function f(x: string | undefined) { assert(x); x.length; }
declare const a: { ok(x: unknown): asserts x };
a.ok(1);
`),
  one('untyped-calls', `
declare const anything: any;
anything<string>(1);
declare const fn: Function;
fn<number>(2);
declare const both: Function & { (x: number): void };
both(1);
`),
  one('optional-chain-this', `
declare const o: { m?<T>(this: unknown, x: T): T } | undefined;
o?.m?.(1).toFixed();
declare function f(this: void, x: number): void;
o?.m?.call(o, 1);
`),
  one('labelled-spread', `
declare function f(a: number, b: string, c?: boolean): void;
declare const t: [first: number, string];
f(...t);
declare const u: [number, second?: string];
f(...u, true);
`),
  one('type-argument-errors', `
declare function f<T extends string>(x: T): T;
declare const g: { <T extends number>(x: T): T };
f<number>(1);
class C<T extends object> {}
new C<string>();
function tag<T extends number>(s: TemplateStringsArray, ...v: T[]) { return v; }
tag<string>\`a\${'b'}\`;
`),
  one('declaration-spaces', `
export default interface Foo { a: number }
export default class Foo { b = 1 }
export interface Bar {}
const Bar = 1;
export type Baz = string;
export default Baz;
namespace N { export const x = 1 }
interface N {}
export default N;
`),
  one('collisions', `
export {};
const WeakMap = 1;
class C { #x = 1; static { C.prototype; } m() { return this.#x; } }
const Reflect = 2;
class D extends Object { static y = super.toString(); }
`, { strict: true, target: 2 }),
  one('loop-computed-names', `
const out: unknown[] = [];
for (let i = 0; i < 3; i++) {
  out.push(class { [String(i)] = i; static [i] = 1; });
}
`, { strict: true, target: 1, lib: ['lib.es2015.d.ts'] }),
  one('dynamic-names', `
declare const key: string;
declare const sym: unique symbol;
class C { [key]: number; [sym] = 1; [key + 'x']() {} }
interface I { [key]: number }
const o = { [key]: 1, [sym]: 2 };
`),
  one('duplicate-infer', `
type A<T> = T extends [infer U, infer U] ? U : never;
type B<T> = T extends { a: infer U extends string; b: infer U extends number } ? U : never;
const a: A<[1, 2]> = 1;
`),
  one('static-block-properties', `
class C {
  static x: number;
  static y: string;
  static { this.x = 1; }
  static z = C.y.length;
  static { C.y = 'a'; }
}
C.x;
`),
  one('constraint-hint', `
function f<T extends U, U extends string>(t: T): number { return t; }
class C<K> { get<T extends K>(x: T): string { return x; } }
`),
  one('optional-chain-assert', `
declare const a: { b?: { assert(x: unknown): asserts x } };
function f(x: string | null) { a.b?.assert(x); x.length; }
`),
  one('for-of-explicit', `
let xs: (string | number)[] = [1];
for (const x of xs) { if (typeof x === 'string') x.length; }
let y = xs[0];
for (y of xs) { y; }
for (let z of 'abc') { z.length; }
`),
  one('private-narrowing', `
class C { #v?: string; static has(o: object) { if (#v in o) { o.#v?.length; return o; } return null; }
  f() { if (this.#v) this.#v.length; } }
C.has({});
`),
  one('variadic-rest-inference', `
declare function f<T extends unknown[]>(...args: [...T, string]): T;
declare function g<H, T extends unknown[]>(x: [H, ...T, ...number[]]): [H, T];
f(1, true, 'a');
g([1, 'a', 2, 3]);
function h<T extends unknown[]>(x: [...T, ...boolean[]]) { return x; }
h([1, 'a', true]);
`),
  one('return-mapper', `
declare function make<T>(f: () => (x: T) => T): T;
const n: number = make(() => x => x);
declare function id<T>(x: T): T;
declare function call<A, B>(f: (a: A) => B, a: A): B;
const s: string[] = call(x => [x], 'a');
const r: <T>(x: T) => T = call(id, id);
`),
  one('index-access-intersections', `
type A = { a: string; b: number };
type M<K extends keyof A> = { [P in K]: A[P] }[K];
function f<K extends 'a' | 'b'>(k: K, o: A & Record<K, number>) { const v: A[K] & number = o[k]; return v; }
function g<T extends A, K extends keyof T>(o: T, k: K) { o[k] = 1; }
`),
  one('jsx-namespaced', `
declare namespace JSX { interface IntrinsicElements { a: { 'xml:lang'?: string } } interface Element {} }
const x = <a xml:lang="en" />;
`, { strict: true, jsx: 1 }, 'main.tsx'),
  one('non-literal-property-name', `
declare const n: number;
declare const s: symbol;
const { [n]: a, [s]: b, ...rest } = { x: 1 } as Record<string | number | symbol, number>;
type K = { [x: string]: number };
class C { [\`t\${1}\`] = 1 }
`),
  one('late-binding-assignment', `
const sym: unique symbol = Symbol();
function f() {}
f[sym] = 1;
f['a b'] = 2;
f[sym].toFixed();
`),
  one('spread-type-variable', `
function f<T extends object, U>(t: T & U, u: { a: number }) { return { ...t, ...u }; }
function g<T>(t: T & { b: string }) { const x = { ...t, c: 1 }; x.b; x.c; }
`),
  one('invalid-initializer', `
class A { x = y; constructor(y: number) {} }
class B { x = this.z + w; constructor(public z: number) { const w = 1; } }
`),
  one('printing', `
class C { self() { return this; } }
const a = new C().self;
type F = abstract new (x: number) => C;
declare let f: F;
f = 1;
declare function mk<T>(x: T): { [K in keyof T]: (k: K) => T[K] };
function outer<K>(k: K) { return mk({ k }); }
const o = outer(1);
o.missing;
declare const sym: unique symbol;
const obj = { [sym](x: string) { return x; } };
obj.nope;
declare const idx: { [x: \`a\${string}\`]: number; [y: number]: number };
const p: string = idx;
type Pair = [first: number, second: string];
function h(...[a, b]: Pair) {}
h.apply;
const t = ({ a: 1 } as const);
t.z;
`),
  one('augmentation-export-star', `
export {};
declare module './other' { export interface Extra { n: number } }
`, strict),
  many('augmentation-stars', {
    'base.ts': `export interface A { a: 1 }`,
    'other.ts': `export * from './base';`,
    'main.ts': `import { A } from './other';\ndeclare module './other' { interface A { b: 2 } }\nconst x: A = { a: 1 };`,
  }),
  one('write-deferred', `
type T = [number, string] | [boolean, number];
declare let t: T;
t[0] = null;
declare let u: { p: number } | { p: string; q: 1 };
u.p = false;
function f<T extends [1] | [2, 3]>(x: T) { x[0] = 4; }
`),
  one('flow-property-declaration', `
class C {
  x;
  y = null;
  z = [];
  constructor() { this.x = 1; this.y = 'a'; this.z.push(1); }
  f() { return [this.x, this.y, this.z]; }
}
`, { noImplicitAny: true }),
  one('indexed-by-name', `
type A = { a: { b: number } };
type B = A['a']['b'];
let x: A.a;
let y: A['c'];
`),
  one('enum-relations', `
enum A { X, Y }
enum B { X, Y }
let a: A = B.X;
declare let b: B;
a = b;
namespace N { export enum A { X, Y, Z } }
let c: N.A = A.X;
let d: A = N.A.Z;
enum S { P = 'p' }
enum T { P = 'p' }
let s: S = T.P;
`),
  one('conditional-identity', `
type E<X, Y> = (<T>() => T extends X ? 1 : 2) extends (<T>() => T extends Y ? 1 : 2) ? true : false;
const a: E<{ a: 1 }, { a: 1 }> = true;
const b: E<any, unknown> = false;
function f<A, B>(x: A extends B ? string : number) { const y: A extends B ? string : number = x; const z: B extends A ? string : number = x; }
`),
  one('private-mismatch', `
class A { #x = 1; }
class B { #x = 1; }
const a: A = new B();
class C { private x = 1 }
class D { #x = 1 }
const c: C = new D();
`),
  one('unused', `
export {};
const { a, ...b } = { a: 1, c: 2 };
for (const [x, y] of [[1, 2]]) {}
function f<T, U>() {}
class C { #p = 1; private q?: number; }
let [m, , n] = [1, 2, 3];
type X<T> = T extends infer U ? number : string;
`, { strict: true, noUnusedLocals: true, noUnusedParameters: true }),
  one('decorators', `
function d(...a: any[]) {}
function e(x: number) {}
class C {
  @d get v() { return 1; }
  @d set v(x: number) {}
  @e m() {}
  @1 n() {}
  [1 + 1]: number = 1;
}
class D { @d p: C; constructor(@d a: C) {} @d q(x: D): C { return x.p; } }
`, { strict: true, experimentalDecorators: true, emitDecoratorMetadata: true }),
  one('new-decorators', `
function e(x: number, y: unknown) {}
function f() {}
class C { @e m() {} @f n() {} @(() => {}) o() {} }
`),
  one('js-variadic', `/** @param {...number} nums */\nfunction sum(...nums) { const a = /** @type {string} */ (nums); return nums; }\n/** @param {...string} args */\nfunction f(args) { args.length.foo; }\nf("a"); sum(1, "2");\n/** @type {function(...number): void} */\nlet g = (x) => {};\ng("x");\n/** @param {number=} a @param {...*} rest */\nfunction h(a, ...rest) {}\nconst n = /** @type {1} */ (h);\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('js-inherited-this', `class Base { constructor() { this.a = 1; this.b = "x"; } m() {} }\nclass Derived extends Base { constructor() { super(); this.a = "s"; this.c = 2; this.m = 3; } }\nconst d = new Derived();\n/** @type {boolean} */\nlet v = d.a;\nv = d.b; v = d.c;\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('js-class-properties', `class A { constructor() { this.p = 1; } get q() { return 1; } }\nclass B extends A { p = "x"; get p2() { return this.p; } q = 2; }\nclass C extends A { constructor() { super(); this.q = 3; } }\nfunction F() {}\nF.prototype.x = 1;\nF.y = 2;\nF.y.z;\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('js-alias-references', `/** @typedef {{ n: Count }} Box */\n/** @typedef {number} Count */\n/** @type {Box} */\nconst b = { n: "s" };\n/** @typedef {Array<Tree>} Tree */\n/** @type {Tree} */\nconst t = [1];\n/** @type {List<string>} */\nlet l = [2];\n/** @template T @typedef {T[] | Nested<T>} List */\n/** @template T @typedef {{ v: T }} Nested */\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('alias-of-references', `interface Box<T> { v: T }\ntype A = Box<B>;\ntype B = Box<number> | null;\ntype C = D[];\ntype D = [E?];\ntype E = F;\ntype F = 1 | 2;\nlet a: A = 1; let c: C = 2; let e: E = 3;\ntype G = G[];\ntype H = Box<H>;\nlet g: G = 1; let h: H = 1;\n`),
  one('optional-chain-assertion', `interface A { isS(x: unknown): x is string; must(x: unknown): asserts x; }\nfunction f(a: A | undefined, v: string | number) { if (a?.isS(v)) { const n: number = v; } const m: 1 = v; }\nfunction g(a: { b?: A }, v: string | null) { if (a.b?.isS(v)) { const n: 1 = v; } }\n`),
  one('deferred-write', `interface A { get x(): string; set x(v: string | number) }\ninterface B { get x(): string; set x(v: string | boolean) }\ndeclare let u: A | B;\nu.x = 1; u.x = true; u.x = {};\ndeclare let i: A & B;\ni.x = 1; i.x = {};\nlet s: number = u.x;\n`),
  one('binding-labels', `function f(...[a, b]: [number, string]) {}\nconst n: 1 = f;\nfunction g(x: number, ...[c, ...d]: [boolean, ...symbol[]]) {}\nconst m: 1 = g;\ndeclare function h<T extends any[]>(fn: (...args: T) => void): T;\nconst p: 1 = h(f);\n`),
  one('abstract-signatures', `declare let a: { abstract new (): object; new (x: number): string };\nconst n: 1 = a;\ndeclare let b: { new (): number; p: string; abstract new (x: string): boolean };\nconst m: 1 = b;\n`),
  one('merged-declaration-spaces', `export class A {}\ninterface A { x: number }\nexport interface B {}\nclass B {}\nexport namespace N {}\nclass N {}\nenum E { a }\nexport namespace E { export const b = 1 }\nexport default function F() {}\ninterface F {}\ntype T = string;\nexport const T = 1;\nimport I = N;\nexport interface I {}\nexport {}\n`),
  one('mapped-type-hint', `type K = 'a' | 'b';\ntype M = { [K]: string };\nlet v: M;\n`),
  one('decorator-not-callable', `declare let s: string;\n@s\nclass C { @s m() {} @s p = 1; }\ndeclare let a: any;\n@a class D { @a ['x'](){} @a #y = 1; constructor(@a q: number) {} }\n`, { experimentalDecorators: true }),
  one('untyped-calls', `declare let f: any; declare let g: Function;\nf\`a\${1}\`; g\`b\`; g(); new f(); f<number>(); g<string>\`c\`;\n@f class A {}\nlet e = <f.x a={1}/>;\n`, { jsx: 1 }, 'a.tsx'),
  one('jsdoc-unique-symbol', `/** @type {unique symbol} */\nconst a = Symbol();\n/** @type {unique symbol} */\nlet b = Symbol();\n/** @type {unique string} */\nconst c = '';\n`, { checkJs: true, allowJs: true }, 'a.js'),
  one('js-property-suggestion', `const o = { alpha: 1, beta: 2 };\no.alpah;\nclass C { gamma() {} }\nnew C().gama();\nalhpa;\n`, { allowJs: true }, 'a.js'),
  one('import-helpers', `export async function f() {}\nexport class A { #x = 1; get x() { return this.#x } }\nconst o = { a: 1 }; export const p = { ...o };\nexport * as ns from './b';\n`, { importHelpers: true, target: 1, module: 1, isolatedModules: true }),
  one('js-unique-symbol-members', `class A { /** @readonly @type {unique symbol} */ static a = Symbol(); /** @type {unique symbol} */ b = Symbol(); }\n/** @type {unique symbol} */\nexports.c = Symbol();\n/** @type {(unique symbol)} */\nconst d = Symbol();\nconst o = { [d]: 1, [A.a]: 2 }; o[d]; o[A.a];\n`, { checkJs: true, allowJs: true }, 'a.js'),
  one('js-variadic-misplaced', `/** @param {...number} a\n * @param {string} b */\nfunction f(a, b) {}\n/** @returns {...number} */\nfunction g() {}\n/** @type {...number} */\nlet v;\n/** @type {function(...number, string)} */\nlet h;\n/** @type {*} */ let i; /** @type {?string} */ let j = 1; /** @type {!number} */ let k = 'a'; /** @type {string=} */ let l = 2; /** @type {Array.<nope>} */ let m;\n`, { checkJs: true, allowJs: true, strict: true }, 'a.js'),
  one('module-none', `export const a = 1;\n`, { module: 0, target: 1 }),
  one('out-file-unset-module', `export const a = 1;\n`, { outFile: 'o.js' }),
  many('types-entry', { 'node_modules/@types/env/index.d.ts': 'declare const ENV: string;\n', 'main.ts': 'const a: number = ENV;\n' }, { types: ['env'], strict: true }),
  many('json-bundler', { 'data.json': '{ "a": 1 }\n', 'main.ts': "import d from './data.json';\nconst s: string = d.a;\n" }, { module: 200, strict: true }),
  one('computed-index-names', `declare const s: string; declare const n: number; declare const u: 'a' | 'b';\ntype A = { [s]: number; [n]: string };\ninterface I { [s]: 1; [u]: 2 }\nclass C { [s] = 1; static [n] = 'x'; }\nconst o = { [s]: 1, [n]: 2, [u]: 3 };\nlet a: A; let i: I; let c: C; a; i; c; o; C;\n`),
  one('computed-unresolved-name', `type M = { [nope]: string };\nlet v: M; v;\ninterface J { [gone]: 1 }\nlet w: J; w;\n`),
  many('import-helpers-missing', { 'node_modules/tslib/index.d.ts': 'export declare function __extends(d: Function, b: Function): void;\nexport declare function __awaiter(a: any, b: any, c: any, d: any): any;\nexport declare function __rest(t: any, k: string[]): any;\nexport declare function __classPrivateFieldGet(a: any, b: any): any;\nexport declare function __spreadArray(a: any, b: any): any;\nexport declare function __decorate(...a: any[]): any;\n', 'b.ts': 'export default 1;\nexport const z = 2;\n', 'main.ts': "export async function f() {}\nexport class B {}\nexport class A extends B { #x = 1; static #y = 2; get x() { return this.#x } set x(v) { this.#x = v; } has(o: any) { return #x in o; } }\nconst o = { a: 1, b: 2 }; export const p = { ...o }; export const { a, ...rest } = o;\nexport const arr = [...[1, 2], 3];\nexport function* g() { yield* [1]; }\nexport async function* h() { yield* h(); for await (const x of h()) {} }\ndeclare function tag(s: TemplateStringsArray): void; tag`a`;\nfor (const q of [1]) q;\nexport * from './b';\nexport * as ns from './b';\nimport d from './b'; import * as n from './b'; import { default as e } from './b';\nexport { default } from './b';\nd; n; e;\n" }, { importHelpers: true, target: 1, module: 1, downlevelIteration: true, esModuleInterop: true, moduleResolution: 2 }),
  many('import-helpers-decorators', { 'node_modules/tslib/index.d.ts': 'export declare function __esDecorate(): void;\n', 'main.ts': "declare const dec: any; declare const k: string;\n@dec export class C { @dec static m() {} @dec #p() {} @dec [k]() {} }\nexport const x = class { static #z = 1; }; export const o = { [k]: class { static { } } };\n" }, { importHelpers: true, target: 7, module: 1, moduleResolution: 2 }),
  many('import-helpers-legacy', { 'node_modules/tslib/index.d.ts': 'export declare function __decorate(): void;\n', 'main.ts': "declare const dec: any;\n@dec export class C { m(@dec a: string) {} @dec p: number = 1; }\n" }, { importHelpers: true, target: 2, module: 1, moduleResolution: 2, experimentalDecorators: true, emitDecoratorMetadata: true }),
  many('jsx-runtime', { 'node_modules/react/jsx-runtime.d.ts': 'export namespace JSX { interface IntrinsicElements { div: {} } interface Element {} }\nexport declare function jsx(a: any, b: any): any;\n', 'main.tsx': 'export const e = <div />;\nconst s: string = e;\n' }, { jsx: 4, module: 1, moduleResolution: 2, strict: true }),
  one('jsdoc-overload-return', `/**\n * @overload\n * @param {string} a\n */\n/**\n * @overload\n * @param {number} a\n * @returns {number}\n */\nfunction f(a) { return a; }\nf(1);\n`, { checkJs: true, allowJs: true, strict: true }, 'a.js'),
  one('jsdoc-variance', `/** @template in T */\nfunction f() {}\n/** @template out T */\nclass C {}\n/**\n * @template in U\n * @typedef {(u: U) => void} F\n */\n/** @template out V */\nconst x = 1;\n`, { checkJs: true, allowJs: true }, 'a.js'),
  one('aliased-index-write', `type O = { a: { x: 1 }; b: { y: 2 } };\ntype W<K extends keyof O> = O[K];\nfunction f<K extends 'a' | 'b'>(o: O, k: K) { o[k] = {} as any; }\ndeclare let o: O; declare let k: 'a' | 'b';\ntype A = O['a' | 'b'];\no[k] = { x: 1, y: 2 };\nlet v: W<'a' | 'b'>; o[k] = 1;\n`),
  many('attributes-nodenext', { 'data.json': '{ "a": 1 }\n', 'c.cts': "import d from './data.json' with { type: 'json' };\nd;\n", 'm.mts': "import d from './data.json' assert { type: 'json' };\nimport e from './data.json' with { type: 'json' };\nexport * from './data.json' with { type: 'json' };\nd; e;\n" }, { module: 199, strict: true }),
  many('attributes-node18', { 'data.json': '{ "a": 1 }\n', 'm.mts': "import d from './data.json' with { type: 'json' };\nimport type { a } from './data.json' with { type: 'json' };\nd;\n" }, { module: 101, strict: true }),
  one('jsdoc-unused-templates', `/**\n * @template A, B\n */\nfunction f() {}\n/**\n * @template C, D\n * @param {C} c\n */\nfunction g(c) {}\n/**\n * @template E\n * @template F\n */\nclass K {}\n/** @template G @param {G} x */\nfunction h(x) {}\nfunction i<H, I>() {}\nf; g; K; h;\n`, { checkJs: true, allowJs: true, noUnusedParameters: true, noUnusedLocals: true }, 'a.js'),
  many('members-elsewhere', { 'lib.ts': 'export class C {\n  a = 1;\n  m() {}\n}\nexport interface I {\n  b: string;\n}\nexport type L = { c: number };\nexport enum E {\n  A,\n}\n', 'main.ts': "import { C, I, L, E } from './lib';\ndeclare const c: C; declare const i: I; declare const l: L;\nc.x = 2; c.go(1); C.st = 'a'; c._p;\ni.y; i.run('a', 2);\nl.z = true; l.w();\nE.B;\n" }, { strict: true }),
  many('members-elsewhere-js', { 'lib.js': 'export class C {\n  constructor() {\n    this.a = 1;\n  }\n}\n', 'main.js': "import { C } from './lib';\nconst c = new C();\nc.b; C.s; c.go();\n" }, { checkJs: true, allowJs: true, strict: true }),
  one('members-two-space', `export class C {\n  a = 1;\n  m() {}\n}\nexport interface I {\n  b: string;\n}\ndeclare const c: C; declare const i: I;\nc.x = 2; c.go(1); i.y; i.run('a', 2);\n`),
  one('members-two-space-js', `export class C {\n  constructor() {\n    this.a = 1;\n  }\n}\nconst c = new C();\nc.b;\n`, { checkJs: true, allowJs: true, strict: true }, 'a.js'),
  many('functions-elsewhere', { 'lib.ts': "import './other';\nexport namespace N {\n  export const a = 1;\n}\nexport enum S {\n  A = \"A\",\n}\nexport const v = 1;\n", 'other.ts': 'export {};\n', 'main.ts': "import * as lib from './lib';\nimport { N, S } from './lib';\nlib.go(1); N.run('x'); S.B; lib.missing; new lib.Thing();\n" }, { strict: true }),
  one('return-value', `function a(): number { 1 + 2 }\nfunction b(): { a: number } { a: 1 }\nconst c: () => number = () => { 42 };\ndeclare function f(g: () => { x: string }): void;\nf(() => { x: 'y' });\nf(function () { x: 'y' });\nconst d: () => { y: number } = () => { { y: 2 } };\nconst e: (n: number) => Promise<number> = async (n) => { n };\nclass C { m(): string { 'm' } get g(): number { 3 } }\nconst h: () => object = () => { a: 'b' };\n`),
  one('return-value-bare', `const a: () => number = () => {\n  1\n}\nfunction b(): boolean {\n  true\n}\n`),
  one('implicit-this-convert', `class C { n = 1; m() { [1].forEach(function (x) { this.n += x; }); function inner() { return this.n; } const q = function named () { return this; }; const r = function () {\n return this;\n }; const s = async function* () { this; }; } }\nfunction top() { this.x = 1; }\nconst o = { f: () => { function g(a: number): void { this.y = a; } } };\n`),
  one('literal-to-mapped', `type K = 'a' | 'b';\ntype A = { [K]: string };\ntype P = 'x';\nlet b: {\n  [P]: number\n};\n`),
  many('invalid-import', { 'eq.d.ts': 'declare function f(): void;\ndeclare namespace f { const a: number; }\nexport = f;\n', 'cls.d.ts': 'declare class C {}\ndeclare namespace C {}\nexport = C;\n', 'main.ts': "import * as f from './eq';\nimport * as C from './cls';\nimport g = require('./eq');\nf();\nnew C();\ndeclare function take(cb: () => void): void;\ntake(f);\nconst h: () => void = f;\n" }, { strict: true, module: 1, esModuleInterop: true }),
  many('invalid-import-bare', { 'eq.d.ts': 'declare function f(): void;\ndeclare namespace f { const a: number; }\nexport = f;\n', 'main.ts': "import * as f from \"./eq\"\nf()\n" }, { strict: true, module: 99, esModuleInterop: true, moduleResolution: 2 }),
  one('export-equals-scope', `declare const x: number;\nexport = x;\n\n`),
  one('jsx-names-js', `function Box() { return <section><custom-tag data-x="1" /><Box.Inner></Box.Inner></section>; }\nBox;\n\n`, { allowJs: true, checkJs: true, jsx: 1 }, 'a.jsx'),
  one('asserted-returns', `type A = 'x' | 'y';\nfunction f(v: unknown) { return v as 'y' | 'x'; }\nconst g = (v: any) => <A>v;\nclass C { m(v: any) { return (v as A | undefined); } get p() { return null as any as { b: number, a: string }; } }\nfunction h(v: any) { if (v) { return v as A; } return v as A; }\nasync function i(v: any) { return v as A; }\nfunction j(v: any) { return v as const; }\nfunction k(v: any) { function n() { return 1; } return v as Array<number>; }\nfunction l<T>(v: any) { return v as T; }\nl<string>(1); f(1); g(1); new C().m(1); h(1); i(1); j(1); k(1);\n`),
  many('paths-base-url', {
    'src/lib/a.ts': 'export const a = 1;\n',
    'src/lib/b/index.ts': 'export const b = 2;\n',
    'src/shared/c.d.ts': 'export declare const c: string;\n',
    'other/c.ts': 'export const c = 3;\n',
    'src/plain.ts': 'export const p = 4;\n',
    'src/exact.js.ts': 'export const e = 5;\n',
    'main.ts': "import { a } from '@lib/a';\nimport { b } from '@lib/b';\nimport { c } from '@any/c';\nimport { p } from 'plain';\nimport { e } from 'the-exact';\nimport { n } from '@lib/none';\nimport * as m from 'missing';\nconst s: string = a;\nconst t: string = b;\nconst u: number = c;\np; e; n; m;\n",
  }, { strict: true, module: 99, moduleResolution: 100, baseUrl: 'file:///src', paths: { '@lib/*': ['lib/*'], '@any/*': ['nowhere/*', 'shared/*', '../other/*'], 'the-exact': ['exact.js.ts'], '@lib/b': ['lib/b'] } }),
  many('paths-no-base-url', {
    'src/a.ts': 'export const a = 1;\n',
    'main.ts': "import { a } from '~/a';\nimport { z } from '~/z';\nconst s: string = a; z;\n",
  }, { strict: true, module: 1, moduleResolution: 2, paths: { '~/*': ['file:///src/*'], 'x/*': ['src/*'] } }),
  many('paths-classic', {
    'gen/a/index.ts': 'export const a = 1;\n',
    'gen/d.ts': 'export const d = 1;\n',
    'main.ts': "import { a } from 'g/a';\nimport { d } from 'd';\nconst s: string = a; const t: string = d;\n",
  }, { strict: true, module: 5, moduleResolution: 1, baseUrl: 'file:///gen', paths: { 'g/*': ['*'] } }),
  many('root-dirs', {
    'src/views/a.ts': "import { t } from './template';\nimport { u } from './missing';\nconst s: string = t; u;\n",
    'generated/views/template.ts': 'export const t = 1;\n',
  }, { strict: true, module: 99, moduleResolution: 100, rootDirs: ['file:///src', 'file:///generated'] }),
  one('paths-specifiers', `import {} from '';\nimport {} from '@';\nimport {} from '@lib/';\nimport {} from '@lib/sub/';\nimport {} from 'e';\nimport {} from './';\nimport {} from 'file:///';\ndeclare module 'ambient' {}\ndeclare module 'exact' {}\n`, { strict: true, module: 99, moduleResolution: 100, baseUrl: 'file:///', paths: { '@lib/*': ['lib/*'], '@lib/sub/*': ['sub/*'], '@lib/b': ['b'], exact: ['e'], 'extra/': ['x'], 'pre*suf': ['y'], '@other/x/*': ['z'] } }),
  one('binding-default-earlier', `declare const args: number[];\nfunction f() {\n  const [sx, sy = sx] = args;\n  const { a, b = a } = { a: 1 } as { a: number; b?: number };\n  let [x, y = x, z = y + x] = args;\n  for (const [p, q = p] of [args]) { q; }\n  const [[m], n = m] = [args, 1];\n  const [u = u] = args;\n  const { c = d, d } = {} as any;\n  return [sy, b, y, z, n];\n}\nconst [g, h = g] = args;\nfunction k([r, t = r]: number[]) { return t; }\n`),
  one('numeric-string-mapped', `type SomeType = { _zod: { a: number } };\ninterface Opt<T extends SomeType> { v: T }\ntype Items = ReadonlyArray<SomeType>;\ninterface Tup<T extends Items> { partial(): Tup<{ -readonly [k in keyof T]: Opt<T[k]> }>; p(): { [k in keyof T]: T[k]['_zod'] }; }\ndeclare function f<T extends Items>(x: T): { [k in keyof T]: Opt<T[k]> };\ndeclare let a: ReadonlyArray<string>[\`\${number}\`];\nconst b: number = a;\nfunction g<T extends string[], K extends \`\${number}\`>(t: T, k: K) { const s: string = t[k]; const n: number = t[k]; }\n`),
  one('variance-conditional-parameter', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ntype Fn<A extends In> = (...args: In extends A ? never[] : Out<A>) => void;\ninterface Internals<A extends In> { o: Fn<A>; def: { input: A } }\ndeclare let mini: Internals<Mini & In>;\nlet tuple: Internals<Tuple & In> = mini;\nmini = tuple;\ninterface F<A extends In> { z: Internals<A>; input(...a: any[]): F<any> }\ninterface G<A extends In> extends F<A> { input(...a: any[]): G<any> }\ndeclare let m2: Internals<any>; let t2: Internals<In> = m2;\n`),
  one('variance-conditional-generic', `interface Base<O = unknown> { o: O }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ntype Fn<A extends In> = (...args: In extends A ? never[] : Out<A>) => void;\ntype Cond<A> = In extends A ? never[] : Out<A>;\ninterface Box<A extends In> { o: Fn<A> }\ninterface Box2<A extends In> { c: Cond<A> }\nfunction g<T extends In, U extends T>(a: Fn<T>, b: Fn<U>, c: Box<T>, d: Box<U>, e: Box2<T>, f: Box2<U>, h: Cond<T>, i: Cond<U>) { a = b; b = a; c = d; d = c; e = f; f = e; h = i; i = h; }\n`),
  one('variance-v1', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ntype Fn<A extends In> = (...args: In extends A ? never[] : Out<A>) => void;\ninterface I<A extends In> { o: Fn<A> }\ndeclare let mini: I<Mini & In>; declare let tuple: I<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('variance-v2', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ntype Fn<A extends In> = (args: In extends A ? never[] : Out<A>) => void;\ninterface I<A extends In> { o: Fn<A>; d: A }\ndeclare let mini: I<Mini & In>; declare let tuple: I<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('variance-v3', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ninterface I<A extends In> { o: In extends A ? never[] : Out<A>; d: A }\ndeclare let mini: I<Mini & In>; declare let tuple: I<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('variance-v4', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ninterface I<A extends In> { o: (x: Out<A>) => void; d: A }\ndeclare let mini: I<Mini & In>; declare let tuple: I<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('variance-v5', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ninterface I<A extends In> { o: (x: In extends A ? 1 : 2) => void; d: A }\ndeclare let mini: I<Mini & In>; declare let tuple: I<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('variance-v6', `interface Base<O = unknown> { o: O }\ninterface Tuple extends Base { t: 1 }\ninterface Mini extends Tuple { check(): void }\ntype In = Base<unknown[]>;\ntype Out<A> = A extends Base<infer O> ? O : never;\ntype Fn<A extends In> = (args: In extends A ? never[] : Out<A>) => void;\ndeclare let mini: Fn<Mini & In>; declare let tuple: Fn<Tuple & In>;\ntuple = mini;\nmini = tuple;\n`),
  one('enum-literal-contextual', `enum F { Combo = 1, Edit = 2 }\ninterface O { [name: string]: L }\ntype L = O | string | number | boolean | null | undefined;\ndeclare function obj(l: null | undefined): 1;\ndeclare function obj(l: string): 2;\ndeclare function obj(l: number): 3;\ndeclare function obj(l: boolean): 4;\ndeclare function obj(l: O): 5;\nconst d = obj({ Ff: F.Combo, a: F.Edit, b: 1, c: 'x', t: true });\nobj({ Ff: F.Combo });\n`),
  one('optional-mapped-display', `type allKeys<T> = T extends any ? keyof T : never;\ntype Flat<T, U = string> = { formErrors: U[]; fieldErrors: { [P in allKeys<T>]?: U[] } };\ndeclare function toHash<T extends string = string>(arr: T[]): { [K in T]?: true };\nlet a: Flat<{ x: 1 }>; toHash(['a']);\n`),
  many('alias-intersection-members', { 'types.ts': 'const _jsonTypes = ["string", "number"] as const\nexport type JSONType = (typeof _jsonTypes)[number]\nexport interface KD { k: string }\nexport type Added = KD & {\n  type: JSONType[]\n  schemaType: JSONType[]\n}\n', 'main.ts': "import { Added } from './types';\nimport type { Added as B } from './types';\ndeclare const a: Added; a; let b: B;\n" }, { strict: true, module: 99 }),
  many('enum-literal-overload', { 'flags.ts': 'export enum F { Combo = 1 << 1, Edit = 1 << 2 }\n', 'main.ts': "import { F } from './flags';\nclass P { p = 1 }\ninterface O { [name: string]: L | P }\ninterface A { [index: number]: L | P }\ntype L = O | A | string | number | boolean | null | undefined;\nclass C {\n  obj(l: null | undefined): 1;\n  obj(l: string): 2;\n  obj(l: number): 3;\n  obj(l: boolean): 4;\n  obj(l: O): 5;\n  obj(l: A): 6;\n  obj(l: L) { return l as any; }\n  register(x: 5) {}\n}\nclass D {\n  static create = (context: C) => {\n    const dict = context.obj({ FT: 'Ch', Ff: F.Combo, Kids: [] });\n    context.register(dict);\n  };\n}\n" }, { strict: true, module: 99 }),
  one('computed-enum-widening', `const flag = (bit: number) => 1 << bit;\nenum F { Combo = flag(1), Edit = flag(2) }\nconst o = { Ff: F.Combo, e: F.Edit };\nlet v = F.Combo; const c = F.Edit; let w = c;\nfunction f() { return F.Combo; }\nfunction g(x: number) { return x ? F.Combo : F.Edit; }\nclass K { p = F.Combo; readonly q = F.Edit; }\nconst a = [F.Combo];\nconst n: typeof F.Combo = F.Combo;\n`),
  one('alias-member-annotation', `const j = ["string", "number"] as const\ntype JT = (typeof j)[number]\ntype U = "a" | "b"\ninterface KD { k: string }\ntype A = { type: JT[]; u: U[] }\ntype B = KD & { type: JT[]; u: U[] }\ntype C = { type: JT; u: U; n: (typeof j)[0][] }\ndeclare const a: A, b: B, c: C; a; b; c;\n`),
  many('alias-out-of-scope', { 'types.ts': 'const j = ["string", "number"] as const\nexport type JT = (typeof j)[number]\nexport type U = "a" | "b"\nexport interface I { i: 1 }\ntype O = { o: 1 }\nexport type A = { t: JT[]; u: U[]; v: U; w: I[]; x: O; y: JT }\n', 'main.ts': "import { A } from './types';\ndeclare const a: A; a;\n" }, { strict: true, module: 99 }),
  one('reused-mapped', `type K = 'a' | 'b';\ninterface I { m: { readonly [P in K]: P[] }; n: { +readonly [P in K]+?: number }; o: { -readonly [P in K]-?: (x: P) => void }; p: { [P in K as \`get\${P}\`]: P }; }\ndeclare function f<T>(t: T): { [P in keyof T]?: T[P] | null };\ndeclare function g(): { [P in K]: { [Q in P]?: Q } };\nfunction h(v: { [key in K]?: string }) { return v; }\ndeclare const i: I; i; i.m; i.n; i.o; i.p; f; g; h;\n`),
  one('mapped-optional-undefined', `type P = Partial<{ message?: string | undefined; a: number | undefined; b?: boolean; c: string }>;\ndeclare const p: P; p; p.message; p.a; p.b;\nfunction f(x: Partial<{ m?: string | undefined }>) { return x; }\nfunction g(y: number | undefined = 1, z = 2) {}\nf; g;\n`),
  one('keyof-array-alias', `type ArrayKeys = keyof any[];\ntype TupleKeys = keyof [1, 2];\ntype S = keyof string;\ndeclare const k: ArrayKeys; k; declare const t: TupleKeys; t; declare const s: S; s;\n`),
  one('infer-written-constraint', `class Opt<T extends string> { t!: T }\ntype D<T> = T extends Opt<infer U> ? D<U> : T;\ntype E<T> = T extends [...infer R] ? R : never;\ndeclare const d: D<Opt<'a'>>; d; declare const e: E<[1]>; e;\n`),
  one('asserted-property-types', `const sizes = { a4: [1, 2] as [number, number], n: <string | number>'x', c: { d: [3, 4] as [number, number] } }; sizes; sizes.a4;\nclass C { p = [1, 2] as [number, number]; q = ('a' as 'a' | 'b'); r = 1 as const; }\ndeclare const c: C; c; const o = { c, f: null as unknown as (x: number) => void }; o;\ntype L = { [K in keyof typeof sizes]: (typeof sizes)[K] }; declare const l: L; l;\n`),
  one('asserted-property-truncated', `const Sizes = {\n` + Array.from({ length: 40 }, (_, i) => `  S${i}: [${i}.5, ${i}] as [number, number],\n`).join('') + `};\nSizes; export const T = Sizes;\n`),
  one('narrowed-loop-member', `type Check =\n  | { kind: 'min'; value: number; message?: string }\n  | { kind: 'max'; value: number; message?: string }\n  | { kind: 'email'; message?: string }\n  | { kind: 'base64'; message?: string }\n  | { kind: 'regex'; regex: RegExp; message?: string };\nfunction f(checks: Check[]) {\n  for (const check of checks) {\n    if (check.kind === 'min') { check.value; }\n    else if (check.kind === 'email') { check.message; }\n    else if (check.kind === 'base64') { check.message; }\n  }\n}\nf;\n`),
  one('deprecated-parameter', `function f(a: number, /** @deprecated use b */ fatal?: boolean) { return fatal; }\nf; class C { constructor(/** @deprecated */ public x = 1) {} }\nnew C().x;\n/** @deprecated */\nconst old = 1; old;\n`),
  many('namespace-imported-names', { 'main.ts': `import * as core from './core';\nimport * as util from './core/util';\nexport function make(proto?: core.util.ProtoOf<string> | undefined, K?: typeof core.util.Class) { return proto ?? K; }\nmake; make();\n`, 'core/index.ts': `export * as util from './util';\n`, 'core/util.ts': `export type ProtoOf<T> = { p: T };\nexport abstract class Class { constructor(...a: unknown[]) {} }\n` }),
  many('same-name-through-aliases', { 'main.ts': `import * as util from './util';\nimport { make } from './core';\nutil; make; make('a');\n`, 'core.ts': `import * as util from './util';\nexport declare function make<T>(t: T, proto?: util.ProtoOf<T> | undefined): T;\n`, 'util.ts': `export type ProtoOf<T> = { p: T };\n` }),
  many('two-ways-to-a-namespace', { 'main.ts': `import * as core from './core/index';\nimport * as util from './core/util';\nutil; const x = core.make<number>; x; core.make('a'); core.K;\n`, 'core/index.ts': `export * as util from './util';\nexport * from './core';\n`, 'core/core.ts': `import * as util from './util';\nexport declare function make<T>(t: T, proto?: util.ProtoOf<T> | undefined): T;\nexport declare const K: { Parent?: typeof util.Class | undefined };\n`, 'core/util.ts': `export type ProtoOf<T> = { p: T };\nexport abstract class Class { constructor(...a: unknown[]) {} }\n` }),
  many('reexported-unique-symbol', { 'main.ts': `import * as core from './core';\nexport {\n  $brand,\n  make,\n} from './core';\ncore.$brand;\n`, 'core.ts': `export const $brand: unique symbol = Symbol('b');\nexport declare function make(): typeof $brand;\n` }),
  many('generic-namespace-member', { 'main.ts': `import { pretty } from './errors';\npretty;\nexport { pretty as p2 } from './errors';\n`, 'std.ts': `export interface StandardSchemaV1<Input = unknown, Output = Input> { s: [Input, Output] }\nexport declare namespace StandardSchemaV1 { export interface FailureResult { issues: string[] } }\n`, 'errors.ts': `import { StandardSchemaV1 } from './std';\nexport declare function pretty(error: StandardSchemaV1.FailureResult): string;\n` }),
  many('generic-constructor-const', { 'main.ts': `import * as core from './core';\nexport const O: core.Ctor<{ a: 1 }> = null!;\nnew O(); O;\nconst F: core.Fn<string> = null!; F(''); F;\nclass Box<T> { v!: T }\ninterface I<T> { new (): T; (x: T): void }\ndeclare const i: I<number>; new i(); i(1);\ndeclare const b: typeof Box; new b<string>();\n`, 'core.ts': `export interface Ctor<T extends object, D = T> { new (): T; d: D }\nexport interface Fn<T> { (x: T): T }\n` }),
  many('imported-interface-parameters', { 'main.ts': `import type { Z } from './schemas';\nimport * as iso from './iso';\nconst z = { ...iso } as const;\nlet v: Z; z; v!;\nimport { Z as Z2 } from './schemas';\nZ2;\n`, 'iso.ts': `export const a = 1;\n`, 'core.ts': `export interface Internals<O, I> { o: O; i: I }\n`, 'schemas.ts': `import * as core from './core';\nexport interface Z<out O = unknown, out N extends core.Internals<O, O> = core.Internals<O, O>> extends core.Internals<O, O> { n: N }\nexport const Z: new () => Z = null!;\n` }),
  one('merged-namespace-parameters', `interface S<I = unknown, O = I> { i: [I, O] }\ndeclare namespace S { interface Issue { m: string } interface Props<A = any> { a: A } }\ndeclare const issues: S.Issue[]; issues.sort((a, b) => 0); issues.map(x => x); issues;\ndeclare function hide<T>(k: string, v: T): T; declare const p: S.Props; hide('a', p); const h = hide<S.Props>; h;\ndeclare const u: (string | S.Issue)[]; u.map<any>(v => v);\n`),
  one('union-property-docs', `interface A { /** @internal Internal use */ def: string; }\ninterface B extends A { /** @internal Internal use */ def: 'b'; }\ninterface C { /** The definition. */ def: number }\ndeclare const u: A | B | C; u.def;\ninterface D { /** */ d: 1 } interface E { /** Doc. */ d: 2 } declare const v: D | E; v.d;\ninterface F { /**\n * @see x\n */ f: 1 } interface G { /** Gee. */ f: 2 } declare const w: F | G; w.f;\n`),
  one('inherited-empty-docs', `interface Base { d: string; }\ninterface A extends Base { /** @inheritDoc */ d: 'a' }\ninterface B extends Base { /** @internal */ d: 'b' }\ninterface C extends Base { /** Schema definition. */ d: 'c' }\ninterface E extends Base { d: 'e' }\ndeclare const u: A | B | C | E; u.d;\nclass P { m() {} } class Q extends P { /** {@inheritDoc} Mine. */ m() {} } new Q().m;\n`),
  one('inherited-second-base', `interface T { def: string }\ninterface Named { /** Schema definition. */ def: string }\ninterface Other { def: string }\ninterface A extends T { def: 'a' }\ninterface B extends T, Named { def: 'b' }\ninterface C extends T, Other { def: 'c' }\ninterface D extends A, Other { def: 'a' }\ndeclare const u: A | B | C | D; u.def;\n`),
  one('destructured-loop-optional-chain', `type N = { next?: N; v?: { w: string } };\nfunction f({ v, next }: N, list: N[]) {\n  for (const item of list) {\n    if (v?.w.length) { v; }\n    if (item?.v?.w === 'a') { item.v; }\n  }\n  let [a, b]: [N?, N?] = [];\n  while (a?.v?.w) { a.v; b = a; }\n  return { v, next, a, b };\n}\nf;\n`),
  one('constructor-reference-order', `class Parent { constructor(readonly nodes: number[] = []) {} }\nclass Else extends Parent {}\nclass If extends Parent { constructor() { super([1]) } }\nnew Else(); new If(); new Parent();\nclass Block extends Parent {}\nclass For extends Block { constructor() { super() } }\nclass Func extends Block { constructor() { super() } }\nnew Block(); new For(); new Func(); new Else([]);\n`),
  many('jsdoc-intended-types', { 'main.js': `/**\n * @param {Object} o The object.\n * @param {string|Object|undefined} p\n * @param {Array<Object>} q\n * @param {function} f\n * @param {String} s\n * @returns {Object|null}\n */\nfunction g(o, p, q, f, s) { return null; }\ng;\n/**\n * @param {Object} [opts]\n * @param {string|false|undefined} [opts.file]\n * @param {string} opts.cwd\n */\nfunction h({ file, cwd } = { cwd: '' }) { return file; }\nh;\n` }, { allowJs: true, checkJs: true, strict: false }),
  many('jsdoc-short-arguments', { 'main.js': `/**\n * @param {Array|string|number} a\n * @param {Promise} b\n */\nfunction g(a, b) { return a; }\ng;\n` }, { allowJs: true, checkJs: true, strict: false }),
  many('unresolved-import-names', { 'main.js': `// @ts-check\nconst { merge } = require("./missing");\n/** @import { Rule } from "nowhere" */\n/** @import { Linter } from "eslint-none" */\n/**\n * @param {Linter.Config} config\n * @returns {Rule|undefined}\n */\nfunction f(config) { merge; return undefined; }\nf;\n` }, { allowJs: true, checkJs: true, strict: false }),
  many('unresolved-import-only', { 'main.js': `/** @import { Rule } from "nowhere" */\n/**\n * @param {Rule} rule\n */\nfunction f(rule) { return rule; }\nf;\n` }, { allowJs: true, checkJs: true, strict: false }),
  many('unresolved-written-names-length', { 'main.js': `/**\n * @param {ASTNode} node A node.\n * @returns {void}\n */\nfunction exit(node) {}\n/** @returns {void} */\nfunction enter() {}\nfunction create(flag) {\n  return {\n    "FunctionDeclaration": enter,\n    "FunctionDeclaration:exit": exit,\n    "FunctionExpression": enter,\n    "FunctionExpression:exit": exit,\n    "AccessorProperty > *.key:exit": enter,\n    "AccessorProperty:exit": enter,\n    "PropertyDefinition > *.key:exit": enter,\n    "PropertyDefinition:exit": enter,\n    StaticBlock: enter,\n    "StaticBlock:exit": enter,\n    ThisExpression: enter,\n    Super: enter,\n    ...(flag && {\n      "AccessorProperty > ArrowFunctionExpression.value": enter,\n      "AccessorProperty > ArrowFunctionExpression.value:exit": exit,\n      "PropertyDefinition > ArrowFunctionExpression.value": enter,\n      "PropertyDefinition > ArrowFunctionExpression.value:exit": exit,\n    }),\n  };\n}\ncreate;\n` }, { allowJs: true, checkJs: true, strict: false }),
  many('unresolved-import-from-another-file', { 'a.ts': `import type { Trusted } from "nowhere/lib";\nexport function make(): Trusted { return null as any; }\nexport interface Maker { make(dirty: Trusted): Trusted; }\n`, 'b.ts': `import { make, Maker } from "./a";\nmake;\nmake();\ndeclare const m: Maker;\nm.make;\n` }),
  many('unresolved-import-from-another-file-js', { 'a.js': `/** @import { Trusted } from "nowhere" */\n/** @returns {Trusted} */\nexport function make() { return null; }\n`, 'b.js': `// @ts-check\nimport { make } from "./a.js";\nmake;\n` }, { allowJs: true, checkJs: true }),
  one('jsdoc-override-tags', `class A { m() {} n() {} }\nclass B extends A {\n    /**\n     * Says more.\n     * @override\n     */\n    x() {}\n    /** @override */\n    y() {}\n    /** Existing words. */\n    m() {}\n    /**\n     * @param {string} [s] the string\n     * @returns {void}\n     */\n    n(s) {}\n}\n`, { allowJs: true, checkJs: true, noImplicitOverride: true }, 'main.js'),
  one('jsdoc-added-tags', `/**\n * Words above.\n * @param first the first\n * @param {Object.<string,number>|?string} second\n * @returns nothing\n */\nfunction f(first, second, third) { return first * 2; }\nf(1, {}, 'a');\n/** @deprecated */\nfunction g(a) {}\ng(1);\n`, { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  one('class-from-function', "function A() { this.x = 1; }\nA.prototype.f = function () {};\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-exported', "/** Doc. */\nexport function A(a, b) {\n  if (a) {\n    this.x = a\n  }\n  this.y = [\n    b,\n  ]\n}\n// about f\nA.prototype.f = async function (q) {\n  return q // why\n};\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-variable-list', "var A = function () {}, B = 1;\nA.prototype.f = () => {};\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-prototype-object', "const A = function () {};\nA.prototype = { constructor: A, get v() { return 1; }, m: function () {}, n: 1 };\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-statics', "function A() {}\nA.prototype.x = 1;\nA.prototype[\"y z\"] = function () {};\nA.prototype.q = async () => 2;\nA.s = () => {};\nA.count = 0;\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-inside-blocks', "function outer() {\n    function Point(x) {\n        this.x = x\n        for (const k of [1]) {\n            if (k) {\n                x++\n            }\n        }\n        const o = {\n            a: () => { return 1 },\n            b: {},\n        }\n    }\n    /* one */\n    Point.prototype.get = function () {\n        /* two */\n        return this.x\n    }\n    Point.prototype.none = function () {\n    }\n    return new Point(1)\n}\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-prototype-methods', "/** about */\nfunction A(n) {}\nA.prototype = {\n    // first\n    one() { return 1 },\n    two: function (a, b) { return a + b },\n    /** three */\n    set s(v) {},\n};\nA.make = function () { return new A() }\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-with-semicolons-off', "const x = 1\nconst y = 2\nfunction A() { this.z = 3 }\nA.prototype.f = function () { return this.z }\n", { allowJs: true, checkJs: true }, 'main.js'),
  one('class-from-function-ts', 'function A() { this.x = 1; }\nA.prototype.f = function () {};\nA.s = 1;\n'),
  one('class-one-line-blocks-without-semicolons', 'const x = 1\nconst y = 2\nfunction A() { for (const k of [1]) { if (k) { continue } } }\nA.prototype.f = function () {}\n', { allowJs: true, checkJs: true }, 'main.js'),
  one('jsdoc-setter-infer', 'class C {\n    /** three */\n    set s(v) {}\n    set t(v) {}\n}\nnew C().s = 1;\n', { allowJs: true, checkJs: true, strict: true }, 'main.js'),
  many("esm-reexports", { "main.js": "module.exports = require('./plain');\nrequire('./side');\n", "plain.js": "exports.a = 1;\n" }, { allowJs: true, checkJs: true }),
  many("esm-reexport-default", { "main.js": "module.exports = require('./d');\n", "d.js": "export default 1;\nexport const q = 2;\n" }, { allowJs: true, checkJs: true }),
  many("esm-reexport-equals", { "main.js": "module.exports = require(\"./e\");\n", "e.js": "module.exports = 5;\n" }, { allowJs: true, checkJs: true }),
  many("esm-reexport-missing", { "main.js": "module.exports = require('nowhere');\n" }, { allowJs: true, checkJs: true }),
  many("esm-importers", { "main.js": "module.exports = { a: 1 };\n", "other.js": "const m = require('./main');\nimport n = require('./main');\nm.a;\n" }, { allowJs: true, checkJs: true }),
  many("esm-renames", { "main.js": "const a = 1;\nexports.a = 2;\nexports.default = 3;\nexports.class = function () {};\nexports.b = exports.a + 1;\nexports.Object = 1;\n" }, { allowJs: true, checkJs: true }),
  many("esm-functions", { "main.js": "exports.f = function (a, b) { return a; };\nexports.g = async (x) => x;\nexports.h = y => y + 1;\nexports.i = function* () {};\nexports.j = function j() {};\nexports.k = function other() {};\nexports.l = async function () { await 1 };\nexports.m = () => { return 1; };\nexports.C = class C {};\nexports.D = class Other {};\nexports.E = class extends Array {};\n" }, { allowJs: true, checkJs: true }),
  many("esm-object", { "main.js": "/** top */\nmodule.exports = {\n  // about a\n  a: 1,\n  b: function () { return 2; },\n  c: (x) => x,\n  d: class {},\n  async e(q) { return q; },\n  *f() {},\n};\n" }, { allowJs: true, checkJs: true }),
  many("esm-object-shorthand", { "main.js": "const x = 1;\nmodule.exports = { x, y: 2 };\n" }, { allowJs: true, checkJs: true }),
  many("esm-default-values", { "main.js": "module.exports = function (a) { return a; };\n" }, { allowJs: true, checkJs: true }),
  many("esm-default-class", { "main.js": "// header\nmodule.exports = class A {};\n" }, { allowJs: true, checkJs: true }),
  many("esm-destructure", { "main.js": "const { x: { y }, z = 1 } = require('./some-lib');\nconst [p, q] = require(\"./other/index.js\");\nvar { r, ...s } = require('rest');\nlet {} = require('empty');\ny; z; p; q; r; s;\nexports.n = 1;\n" }, { allowJs: true, checkJs: true }),
  many("esm-uses", { "main.js": "const path = require('path');\nconst lib = require('./lib');\nconst both = require('./both');\nconst join = 1;\npath.join('a', path.sep);\nlib.default();\nlib.thing;\nboth.one; both;\njoin;\nexports.r = path.resolve(join);\n" }, { allowJs: true, checkJs: true }),
  many("esm-property-access", { "main.js": "const a = require('./m').a;\nconst c = require('./m').b;\nconst d = require('./m').default;\nvar { e } = require('./m').f;\nconst g = require('./m').g, h = 2;\na; c; d; e; g; h;\nexports.z = 1;\n" }, { allowJs: true, checkJs: true }),
  many("esm-aliases", { "main.js": "var e = module.exports = {};\ne.a = 1;\nvar f = exports;\nf.b = function () {};\nexports = module.exports;\n" }, { allowJs: true, checkJs: true }),
  many("esm-nested", { "main.js": "function init() {\n  exports.late = require('./x');\n}\nif (init) { module.exports.cond = 1; }\nconst v = require('./v');\nv.go(exports.cond);\n" }, { allowJs: true, checkJs: true }),
  many("esm-mixed-statement", { "main.js": "var fs = require('fs'), n = 1, m;\nfs; n; m;\nmodule.exports.z = n;\n" }, { allowJs: true, checkJs: true }),
  one("infer-arrow-argument", "function run(cb) { cb(1, \"a\"); }\nrun(x => x);\nrun(\n    y => y.toFixed());\n[1, 2].map(item => item * 2);\n", { allowJs: true, checkJs: true, strict: true }, "main.js"),
  one("infer-arrow-argument-ts", "function run(cb) { cb(1, \"a\"); }\nrun(x => x);\nrun(\n    y => y.toFixed());\nconst o = {\n    f: z => z * 2,\n};\n", strict, "main.ts"),
  many("esm-comments-above", { "main.js": "x;\n\n// one\n\n/** two */\nexports.c = 1;\n/** @type {number} */ exports.d = 2;\nif (x) {\n    // three\n    exports.e = 3; // four\n}\n// five\nexports.f = function () {};\n// six\nmodule.exports.g = require('./h').i;\n" }, { allowJs: true, checkJs: true }),
  many("esm-printed-breaks", {"main.js": "const u = require(\"./u\");\nmodule.exports = {\n    create(context) {\n        const [\n            {\n                allow,\n                properties,\n            },\n        ] = context.options;\n        const {\n            d,\n        } = x;\n        g(\n            a,\n            b,\n        );\n        g(\n            a,\n            u.b,\n        );\n        h([\n            1,\n        ], {\n            a,\n        });\n        u.run(\n            a\n        );\n    },\n};\n", "u.js": "exports.b = 1;\nexports.run = () => {};\nexports.x = 1;\nexports.q = 1;\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-commas", {"main.js": "const u = require(\"./u\");\nmodule.exports = {\n    create(context) {\n        g(\n            a,\n            f(b),\n        );\n        g(\n            a,\n            1,\n        );\n        g(\n            a,\n            \"s\",\n        );\n        g(\n            f(b),\n            c,\n        );\n        x.forEach(ref =>\n            report(\n                ref,\n                c,\n            ),\n        );\n        u.run(\n            a,\n        );\n    },\n};\nexports.q = function () {\n    g(\n        a,\n        b,\n    );\n};\n", "u.js": "exports.b = 1;\nexports.run = () => {};\nexports.x = 1;\nexports.q = 1;\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-comments", {"main.js": "var u;\nmodule.exports = {\n    create(context) {\n        g(\n            a,\n            f(b), // trail comma\n        );\n        g(\n            a,\n            1 // trail bare\n        );\n        u.q(); const o = {\n            a, // obj trail\n            // obj own\n        };\n        if (a) {\n            // only comment\n        }\n        if (a) {\n            b();\n            // after last\n        }\n        // before closing of function\n    },\n};\nmodule.exports.h = function () {\n    if (a) {\n        // only comment\n    }\n    x(1); /* block */\n    // end\n};\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-rebuilt-comments", {"main.js": "const u = require(\"./u\");\nmodule.exports = { create() { u.x(); g(\n a, // c1\n ); if (a) {\n // c2\n }\n if (b) { d();\n // c3\n }\n // c4\n } };\n", "u.js": "exports.b = 1;\nexports.run = () => {};\nexports.x = 1;\nexports.q = 1;\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-constructs", {"main.js": "module.exports = {\n\n    meta: {\n        type:\n            \"x\",   // trail\n        list: [1,\n            2],\n\n        // lead a\n\n        // lead b\n        multi: [\n            1,\n\n            2,\n        ],\n        /** doc */\n\n        fn(a,\n           b,) { return a\n             + b },\n        g: () => {},\n        h: () => {\n        },\n        i: call(x,\n            y,),\n    },\n    create(context) {\n        const [\n            { allow = [],\n              deny }\n        ] = context.options;\n\n        const {\n            one,\n            two } = context;\n        if (one) { two() } else if (two) return; else {\n        }\n        try { one() } catch { } finally { two() }\n        do x++; while (x < 1)\n        switch (x) {\n            case 1: return 2;\n            case 2:\n                break;\n            default: { break }\n        }\n        for (;;)\n            y();\n\n        class Q { a = 1; static b() {} \n        ;\n          c\n        }\n        return {\n\n            ...a,\n            \"b c\": `t ${x\n            } u`,\n        }\n    }\n};\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-nesting", {"main.js": "module.exports = {\n    f(\n        a,\n        b,\n    ) {\n        const [\n            c,\n        ] = [\n            a,\n        ];\n        const {\n            d,\n        } = {\n            d: 1,\n        };\n        g(\n            c,\n        );\n        new G(\n            d\n        );\n        const h = (\n            x,\n            y\n        ) => [\n            x\n        ];\n        const i = [ 1, 2\n        ];\n        const j = { k,\n            l };\n        return (\n            a &&\n            b\n        ) ?\n            c\n            : d\n                .e\n                .f();\n    },\n    x:\n        {\n        },\n    y: [\n    ],\n    z:\n        function\n        () {\n            if (a)\n            {\n                b()\n            }\n            else\n            {\n                c()\n            }\n            return `a\nb`\n        },\n};\n"}, { allowJs: true, checkJs: true }),
  many("esm-printed-patterns", {"main.js": "module.exports = {\n    create(context) {\n        const [\n            {\n                allow,\n                properties,\n            },\n        ] = context.options;\n        const {\n            d,\n        } = x;\n        const [\n            c,\n        ] = y;\n        const [\n            { e },\n        ] = y;\n        const [\n            { f }\n        ] = y;\n        g([\n            { f },\n        ], {\n            a: {\n                b,\n            },\n        });\n    },\n};\n"}, { allowJs: true, checkJs: true }),
  many("missing-method-in-commonjs", {"main.js": "const { A } = require('./a');\nconst a = new A();\na.push(1);\na.other;\nexports.x = 1;\n", "a.js": "class A { constructor() {} }\nmodule.exports = { A };\n"}, { allowJs: true, checkJs: true }),
  one("missing-property-after-unterminated", "class A {\n    constructor(x) {\n        this.x = x\n    }\n    f() { return this.y }\n}\nclass B {\n    constructor(x) {\n        if (x) {\n        }\n    }\n    f() { return this.y }\n}\n", { allowJs: true, checkJs: true }, 'main.js'),
  one("missing-property-after-unterminated-mixed", "const a = 1;\nconst b = 2;\nclass A {\n    constructor(x) {\n        this.x = x\n    }\n    f() { return this.y; }\n}\nclass B {\n    constructor(x) {\n        if (x) {\n        }\n    }\n    f() { return this.y; }\n}\n", { allowJs: true, checkJs: true }, 'main.js'),
  one("binding-pattern-tuple-labels", "declare function f({ a, b }: { a: string; b: number }, [c, d]: [string, number]): void;\ntype P = Parameters<typeof f>;\ndeclare const p: P;\np;\nfunction g<T extends any[]>(cb: (...args: T) => void): (...args: T) => T { return null!; }\nconst h = g(({ x }: { x: number }, [y]: number[]) => {});\nh;\nh({ x: 1 }, [2]);\n", strict, "main.ts"),
  one("shadowed-mapped-type-parameters", "function f<T>(t: T) {\n    function g<U extends T>(u: U) {\n        type M = { [K in keyof U]: U[K] };\n        return null! as { [T in keyof U]: M[keyof M] };\n    }\n    return g;\n}\nf;\nconst r = f({ a: 1 });\nr;\n", strict, "main.ts"),
  one("mapped-shadowed-in-errors", "function f<T>(x: { [P in keyof T]: T[P] }) {\n    function g<T>(y: T) {\n        const z: typeof x = y;\n        return z;\n    }\n}\n", strict, "main.ts"),
  one("property-initialization-kinds", "class C {\n    #p: number;\n    'q r': string;\n    [Symbol.iterator]: number;\n    5: boolean;\n    constructor() {\n        this.#p = 1;\n        this['q r'] = '';\n        this[Symbol.iterator] = 1;\n        this[5] = true;\n    }\n}\nnew C();\n", strict, "main.ts"),
  one("declaration-spaces-of-exports", "const a = { b: 1 };\nexport default a.b;\nexport = a;\n", strict, "main.ts"),
  one("merged-default-exports", "export default interface A {}\nexport default class {}\nexport default enum E {}\nexport default namespace N {}\n", strict, "main.ts"),
  one("alias-targets-js", "const o = { a: 1 };\nmodule.exports = o.a;\nexports.x = class {};\nmodule.exports.y = require('./b').c;\nexports.z = this;\nexports.w = [1][0];\n", { allowJs: true, checkJs: true, strict: true }, "main.js"),
  one("entity-names-odd", "let x: a?.b;\nlet y: (typeof import('x'))['a'];\nclass D implements foo() {}\ninterface I extends a.b<c>.d {}\nlet z: typeof this.q;\n", strict, "main.ts"),
  one("binary-operators-odd", "let a = 1, b = 2;\na **= b; a &&= b; a ||= b; a ??= b; a >>>= 1; b = (a, b); b = a instanceof Object; 'x' in b; a <<= 2; a ^= 3;\n", strict, "main.ts"),
  one("decorators-odd", "declare const d: any;\n@d() class C { @d 'x y': number; @d [1 + 1]() {} @d(1, 2, 3) static accessor s: string; m(@d p: any) {} @d get g() { return 1; } }\nfunction dec(a: number, b: string, c: boolean, e: object) {}\nclass E { @dec x: number; @dec() y() {} }\n", strict, "main.ts"),
  one("keyof-local-mapped-alias", "function g<U>(u: U) {\n    type M = { [K in keyof U]: U[K] };\n    type X = keyof M;\n    let x!: X;\n    let y!: M[keyof M];\n    x;\n    y;\n    return null! as { [P in keyof U]: M[keyof M] };\n}\ng;\n", strict, 'main.ts'),
  one("keyof-module-mapped-alias", "export {};\ntype B = { a: number; b: string };\ntype M = { [K in keyof B]: B[K] };\ninterface I { p: M }\nfunction g<U>(u: U) {\n    return null! as { x: M[keyof M]; y: keyof I; z: I['p']; w: keyof B; v: typeof u[] };\n}\ng;\nfunction h() {\n    interface L { q: number }\n    class C {}\n    enum E { A }\n    const v = 1;\n    return null! as { a: keyof L; b: C[]; c: keyof typeof E; d: typeof v; e: L['q'] };\n}\nh;\n", strict, 'main.ts'),
  many("missing-parameter-elsewhere", {"main.js": "const u = require('./u');\nu.run(1, 'a');\nu.go(true);\nu.other({}, []);\n", "u.js": "exports.run = () => {};\nexports.go = function () {};\nmodule.exports.other = function other(a) { a; };\n"}, { allowJs: true, checkJs: true }),
  many("missing-parameter-elsewhere-ts", {"main.ts": "import { run, C } from './u';\nrun(1, 'a');\nnew C().m(2);\nconst o = { f: () => {} };\no.f(3);\n", "u.ts": "export const run = () => {};\nexport class C { m() {} }\n"}, strict),
  many("import-fix-require", {"main.js": "const u = require('./u');\nu;\nx;\nb();\n", "u.js": "exports.b = 1;\nexports.x = 1;\n"}, { allowJs: true, checkJs: true }),
  many("import-fix-require-default", {"main.js": "const { a } = require('./u');\nconst d = require('./d');\nb;\nthing;\nnew Other();\n", "u.js": "exports.a = 1;\nexports.b = 1;\n", "d.js": "module.exports = { thing: 1 };\n", "Other.js": "module.exports = class Other {};\n"}, { allowJs: true, checkJs: true }),
  many("require-destructured-references", {"main.js": "const { A, b: c, d } = require('./a');\nA; c; d;\nconst E = require('./e');\nE;\nconst f = require('./a').d;\nf;\n", "a.js": "class A {}\nfunction b() {}\nexports.d = 1;\nmodule.exports.A = A;\nmodule.exports.b = b;\n", "e.js": "module.exports = class E {};\n"}, { allowJs: true, checkJs: true }),
  many("require-object-exports-references", {"main.js": "const { A, b } = require('./a');\nnew A(); b();\n", "a.js": "class A {}\nfunction b() {}\nmodule.exports = { A, b };\n"}, { allowJs: true, checkJs: true }),
  many("import-fix-require-forms", {"main.js": "const { a } = require('./b');\nconst {} = require('./c');\nconst x = require('./x').y;\nlet t = [alpha, zed, c1, thing, DEF, y];\n", "b.js": "exports.a = 1;\nexports.zed = 1;\nexports.alpha = 2;\n", "c.js": "exports.c1 = 1;\n", "x.js": "exports.y = 1;\n", "d.js": "export default function DEF() {}\nexport const thing = 1;\n"}, { allowJs: true, checkJs: true }),
  many("import-fix-require-multiline", {"main.js": "const {\n  a,\n  c,\n} = require('./b');\nconst z = require('./z');\nb; q; a; c; z;\n", "b.js": "exports.a = 1;\nexports.b = 1;\nexports.c = 1;\n", "z.js": "exports.z = 1;\n", "q.js": "exports.q = 1;\n"}, { allowJs: true, checkJs: true }),
  many("import-fix-esm-js", {"main.js": "import { a } from './b';\na; b; T; DEF;\n/** @type {T} */\nlet v;\n", "b.js": "export const a = 1;\nexport const b = 1;\nexport default class DEF {}\n", "t.ts": "export interface T { x: number }\n"}, { allowJs: true, checkJs: true }),
  many("import-fix-export-equals", {"main.ts": "new Foo(); bar; baz(); qux; Foo.s;\n", "Foo.ts": "class Foo { static s = 1; }\nexport = Foo;\n", "obj.ts": "const o = { bar: 1, baz() {} };\nexport = o;\n", "lib.d.ts": "declare module 'qux-lib' { const qux: number; export = qux; }\n"}, { strict: true, module: 1 }),
  many("import-fix-export-equals-interop", {"main.ts": "import x = require('./other');\nnew Foo(); bar; x;\n", "other.ts": "export const k = 1;\n", "Foo.ts": "class Foo {}\nexport = Foo;\n", "obj.ts": "const o = { bar: 1 };\nexport = o;\n"}, { strict: true, module: 1, esModuleInterop: true }),
  many("import-fix-export-equals-es", {"main.ts": "new Foo(); bar; qux;\n", "Foo.ts": "class Foo {}\nexport = Foo;\n", "obj.ts": "const o = { bar: 1 };\nexport = o;\n", "lib.d.ts": "declare module 'qux-lib' { const qux: number; export = qux; }\n"}, { strict: true, module: 99, moduleResolution: 2 }),
  many("import-fix-default-names", {"main.ts": "someName; otherThing; my_file; aliased;\n", "a.ts": "const someName = 1;\nexport default someName;\n", "b.ts": "export default function otherThing() {}\n", "my-file.ts": "export default 1;\n", "c.ts": "import a from './a';\nexport { a as default };\n", "d.ts": "export { default as aliased } from './a';\n"}, { strict: true, module: 99 }),
  many("async-convert-0", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction f1() {\n  return get().then(s => use(s));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-1", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction f2() {\n  return get().then(s => { use(s); return num(s); }).then(n => n + 1);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-2", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction f3() {\n  return get().then(num).catch(e => { use(e); return 0; });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-3", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction f4() {\n  return get().then(use).finally(() => use(\"done\"));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-4", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nexport function f6(a: number) {\n  // leading\n  if (a) return get().then(x => { // trailing\n    return x.length;\n  });\n  return get();\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-5", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nclass C {\n  m(): Promise<number> {\n    const q = 1;\n    return get().then(res => num(res)).then(res => res * q, undefined);\n  }\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-6", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g1() {\n    return get().catch(e => e).then(x => use(x));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-7", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g2() {\n    return get().then(num).finally(() => {});\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-8", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g3(s: string) {\n    return get().then(s => s + 1);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-9", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g4() {\n    const s = 1;\n    return get().then(s => { use(s); }).then(() => s);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-10", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g5() {\n    return get().then(({ length }) => length).then((n) => use(n + \"\"));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-11", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g6() {\n    return get().then(undefined, e => use(e));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-12", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g7() {\n    return get().then(x => { if (x) { return 1; } });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-13", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g8() {\n    return get().then(x => getN()).then(function (y) { return y; });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-14", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nconst obj = { m() { return get().then<number>(x => num(x)); } };\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-15", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction g9() {\n    return Promise.resolve(1).then(x => Promise.resolve(x)).then(y => { const result = y; return result; });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-16", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nconst h1 = async (x: number) => x;\nconst h2 = () => {\n    return get().then(s => num(s)).then(h1);\n};\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-17", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction h3() {\n    return get().catch(use);\n}\nfunction h4() {\n    return get().then(s => getN().then(n => s + n));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-18", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction h5() {\n    return get().then(s => s as unknown).then(u => [u]).catch(() => null);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-19", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction h6(flag: boolean) {\n    const data = 1;\n    return get().then(data => ({ data })).then(({ data }) => use(data));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-20", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction h7(o: { load(): Promise<string> }) {\n    return o.load().then(s => { if (!s) { throw new Error(s); } return s; }).then(use).catch(console.error).finally();\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-convert-js", {"main.js": "function h1() {\n    return fetch('a').then(res => res.json()).then(data => console.log(data)).catch(err => console.error(err));\n}\nfunction h2() {\n    return Promise.all([1]).then(([a]) => a).then(a => ({ a }));\n}\nfunction h3() {\n    return fetch('b').catch(e => e).finally(() => 1);\n}\n"}, { allowJs: true, checkJs: true, target: 99, module: 99 }),
  many("async-more-0", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m1(a: boolean) {\n  if (a) {\n    return get().then(s => {\n      // first\n      const t = s +\n        \"x\"; // tail\n      /* block */\n      use(t);\n    });\n  } else {\n    return getN().then(n => use(String(n)));\n  }\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-1", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m2() {\n  return get().then(function named(s) { return { s }; }).catch(() => { return \"no\"; }).then(v => v);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-2", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m3() {\n  return getN().catch(e => \"s\").then(x => x.toString());\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-3", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m4() {\n  return get().then(s => getN().then(n => s + n)).then(t => use(t));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-4", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m5(x: Promise<{ a: number; b: string }>) {\n  return x.then(({ a, b: c }) => a + c.length).then(([q]: any) => q);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-5", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nconst m6 = async () => 1;\nfunction m7() {\n  return get().then(() => m6()).then(v => { return v + 1; }).finally(() => { use(\"z\"); });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-6", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction result() {}\nfunction m8() {\n  return get().then(num).then(num as any);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-7", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m9() {\n  return get().then(s => { for (const c of s) { use(c); } }).then(() => get());\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-8", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m10() {\n  return get().then(s => { if (s) return s; return \"q\"; });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-9", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m11() {\n  return get().then(s => s.length > 0 ? s : getN()).then(v => use(v + \"\"));\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-10", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m12(): Promise<void> {\n  get();\n  const p = get().then(use);\n  return p;\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-11", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m13() {\n  return get().then(s => { const u = () => { return s; }; return u(); }).catch(err => { throw err; });\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-12", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nnamespace N {\n  export function m14() {\n    return get()\n      .then(s => s)\n      .then(s => use(s))\n      .catch(e => use(e));\n  }\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-13", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m15() {\n  return get().then().catch(undefined).then(null, null);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("async-more-14", {"main.ts": "declare function get(): Promise<string>;\ndeclare function getN(): Promise<number>;\ndeclare function use(s: string): void;\ndeclare function num(s: string): number;\nfunction m16() {\n  return (get().then(s => s));\n}\nfunction m17() {\n  return get().then(s => s).then(s => s).then(s => s);\n}\n"}, { strict: true, target: 99, module: 99 }),
  many("import-promote-type", {"main.ts": "import type { Foo, Bar } from './lib';\nimport type Def from './lib';\nimport { type T, Foo as F } from './lib';\nimport type * as ns from './lib';\nnew Foo(); new Bar(); new Def(); T; ns.Foo;\n", "lib.ts": "export class Foo {}\nexport class Bar {}\nexport default class Def {}\nexport interface T { x: number }\n"}, { strict: true, module: 99 }),
  many("import-promote-specifier", {"main.ts": "import { Bar, type Foo } from './lib';\nimport { type Def as D } from './lib';\nimport {\n  type T as Z,\n} from './lib';\nnew Foo(); new D(); Z;\n", "lib.ts": "export class Foo {}\nexport class Bar {}\nexport class Def {}\nexport class T {}\n"}, { strict: true, module: 99 }),
  many("import-promote-verbatim", {"main.ts": "import type { Bar, Foo, Def } from './lib';\nimport type X = require('./eq');\nnew Foo(); new X();\n", "lib.ts": "export class Foo {}\nexport class Bar {}\nexport class Def {}\n", "eq.ts": "class X {}\nexport = X;\n"}, { strict: true, module: 99, verbatimModuleSyntax: true, moduleResolution: 100 }),
  many("import-jsx-namespace", {"main.tsx": "export const a = <div/>;\nexport const b = <Panel></Panel>;\nexport const c = <>x</>;\n", "panel.tsx": "export function Panel() { return null as any; }\n", "node_modules/@types/react/index.d.ts": "export = React;\nexport as namespace React;\ndeclare namespace React {\n  function createElement(...args: any[]): any;\n  class Component {}\n  const Fragment: any;\n}\ndeclare global { namespace JSX { interface IntrinsicElements { div: any } interface Element {} } }\n"}, { strict: true, jsx: 2, module: 99, moduleResolution: 2 }),
  many("import-umd-global", {"main.ts": "export const a = React.createElement('a');\nclass B extends React.Component {}\n", "node_modules/@types/react/index.d.ts": "export = React;\nexport as namespace React;\ndeclare namespace React {\n  function createElement(...args: any[]): any;\n  class Component {}\n  const Fragment: any;\n}\ndeclare global { namespace JSX { interface IntrinsicElements { div: any } interface Element {} } }\n"}, { strict: true, module: 1 }),
  many("import-umd-global-es", {"main.ts": "import { x } from './x';\nx; Lib.go();\n", "x.ts": "export const x = 1;\n", "lib.d.ts": "export function go(): void;\nexport as namespace Lib;\n"}, { strict: true, module: 99, moduleResolution: 2 }),
  many("import-base-url", {"src/app/deep/main.ts": "a; b; c; d; e;\n", "src/lib/util.ts": "export const a = 1;\n", "src/app/deep/near.ts": "export const b = 1;\n", "src/components/index.ts": "export const c = 1;\n", "shared/d.ts": "export const d = 1;\n", "src/app/e.ts": "export const e = 1;\n"}, { strict: true, module: 99, moduleResolution: 2, baseUrl: 'file:///src' }),
  many("import-paths", {"src/app/deep/main.ts": "a; b; c; d; e;\n", "src/lib/util.ts": "export const a = 1;\n", "src/app/deep/near.ts": "export const b = 1;\n", "src/components/index.ts": "export const c = 1;\n", "shared/d.ts": "export const d = 1;\n", "src/app/e.ts": "export const e = 1;\n"}, { strict: true, module: 99, moduleResolution: 2, baseUrl: 'file:///', paths: { '@lib/*': ['src/lib/*'], '@c': ['src/components'], '@shared/*': ['shared/*.ts'], '@exact': ['src/app/e'] } }),
  many("import-paths-without-base", {"src/app/deep/main.ts": "a; b; c; d; e;\n", "src/lib/util.ts": "export const a = 1;\n", "src/app/deep/near.ts": "export const b = 1;\n", "src/components/index.ts": "export const c = 1;\n", "shared/d.ts": "export const d = 1;\n", "src/app/e.ts": "export const e = 1;\n"}, { strict: true, module: 99, moduleResolution: 2, paths: { '@lib/*': ['src/lib/*'], '@shared/*': ['./shared/*'] } }),
  many("import-js-ending", {"src/main.ts": "import { z } from './z.js';\nz; a; b; c;\n", "src/z.ts": "export const z = 1;\n", "src/a.ts": "export const a = 1;\n", "src/dir/index.ts": "export const b = 1;\n", "src/c.tsx": "export const c = 1;\n"}, { strict: true, module: 99, moduleResolution: 2 }),
  many("import-js-ending-preserve", {"src/main.ts": "import { z } from './z.js';\nz; a; b; c;\n", "src/z.ts": "export const z = 1;\n", "src/a.ts": "export const a = 1;\n", "src/dir/index.ts": "export const b = 1;\n", "src/c.tsx": "export const c = 1;\n"}, { strict: true, module: 99, moduleResolution: 2, jsx: 1, baseUrl: 'file:///src' }),
  many("accessor-over-property", {"main.ts": "class A {\n  x = 1;\n  static s: string = '';\n  protected y?: number;\n  'q r': boolean = true;\n  constructor(public z: number, readonly w: string) {\n    this.w = w;\n  }\n}\nclass B extends A {\n  get x() { return 2; }\n  get y() { return 2; }\n  get z() { return 2; }\n  get w() { return ''; }\n  get 'q r'() { return false; }\n}\n"}, { strict: true, target: 99, module: 99, useDefineForClassFields: true }),
  many("property-over-accessor", {"main.ts": "class A {\n  get x() { return 1; }\n  set x(v) {}\n  get y(): string { return ''; }\n}\nclass B extends A {\n  x = 2;\n  readonly y: string = 'a';\n}\n"}, { strict: true, target: 99, module: 99, useDefineForClassFields: true }),
  many("accessor-over-property-elsewhere", {"main.ts": "import { A } from './a';\nclass B extends A {\n  get x() { return 2; }\n}\n", "a.ts": "export class A {\n    x?: number | string\n}\n"}, { strict: true, target: 99, module: 99, useDefineForClassFields: true }),
  many("resolution-mode-forms", {"lib.d.mts": "export interface T { x: number }\n", "main.ts": "import type { T } from './lib.mjs';\nimport type * as ns from \"./lib.mjs\"\nlet a: import('./lib.mjs').T;\ntype U = import('./lib.mjs').T[];\nlet x: T; let y: ns.T;\n"}, { strict: true, module: 100 }),
  many("resolution-mode-require", {
    "node_modules/pkg/package.json": '{"name":"pkg","version":"1.0.0","exports":{".":{"import":{"types":"./i.d.mts"},"require":{"types":"./r.d.mts"}}}}',
    "node_modules/pkg/i.d.mts": "export interface T { x: number }\n",
    "node_modules/pkg/r.d.mts": "export interface T { y: number }\n",
    "node_modules/same/package.json": '{"name":"same","version":"1.0.0","exports":{".":{"types":"./s.d.mts"}}}',
    "node_modules/same/s.d.mts": "export interface U { z: number }\n",
    "main.ts": "import type { T } from 'pkg';\nimport type { U } from 'same';\nimport type * as ns from \"pkg\"\nlet a: import('pkg').T;\nlet x: T; let y: U; let z: ns.T;\n",
  }, { strict: true, module: 100 }),
  many("import-root-dirs", {"src/app/main.ts": "a; b; c; d;\n", "gen/app/util.ts": "export const a = 1;\n", "gen/other/deep/x.ts": "export const b = 1;\n", "gen/app/index.ts": "export const c = 1;\n", "lib/y.ts": "export const d = 1;\n"}, { rootDirs: ["file:///src", "file:///gen"] }),
  many("import-root-dirs-nested", {"src/app/main.ts": "a; b; c; d;\n", "gen/app/util.ts": "export const a = 1;\n", "gen/other/deep/x.ts": "export const b = 1;\n", "gen/app/index.ts": "export const c = 1;\n", "lib/y.ts": "export const d = 1;\n"}, { rootDirs: ["file:///src", "file:///gen", "file:///gen/other", "file:///"] }),
  many("import-root-dirs-relative", {"src/app/main.ts": "a; b; c; d;\n", "gen/app/util.ts": "export const a = 1;\n", "gen/other/deep/x.ts": "export const b = 1;\n", "gen/app/index.ts": "export const c = 1;\n", "lib/y.ts": "export const d = 1;\n"}, { rootDirs: ["src", "gen"] }),
  many("missing-async", {"main.ts": "type F = () => Promise<number>;\nconst a: F = () => 1;\nconst b: F = function () { return 2; };\ndeclare function run(f: (x: number) => Promise<number>): void;\nrun(x => x);\nrun((x) => { return x; });\nconst o: { m(): Promise<void> } = {\n    m() {},\n};\n"}, { strict: true }),
  many("super-first", {"main.ts": "class B { constructor(x?: number) {} }\nclass C extends B {\n    y = 0;\n    constructor() {\n        this.y = 1;\n        super();\n    }\n}\nclass D extends B {\n    z = 0;\n    constructor() {\n        this.z;\n        if (1) {\n            super(this.z);\n        }\n    }\n}\n"}, { strict: true }),
  many("mapped-type", {"main.ts": "type K = 'a' | 'b';\ninterface Base { c: number }\nexport interface A<T> extends Base {\n    readonly [key: K]?: T;\n    d: string;\n}\ntype B = {\n    [key: \"x\" | \"y\"]: number;\n};\n"}, { strict: true }),
  many("types-to-install", {"main.ts": "import fs from 'fs';\nimport p from \"node:path/posix\";\nimport t from 'node:test';\nimport s from 'fs/nothing';\nimport x from '@scope/missing';\nimport y from 'left-pad';\nimport z from './nowhere';\nconst m = import('sys');\n"}, { strict: true, module: 1 }),
  many("decorator-metadata", {"lib.ts": "export interface I { a: number }\nexport interface J {}\nexport class C {}\nexport default interface D {}\n", "main.ts": "import { I, J as K } from './lib';\nimport D from './lib';\nimport type { C } from './lib';\ndeclare function dec(a: any, b: any): void;\nclass A {\n    @dec p!: I;\n    @dec q!: K;\n    @dec r!: D;\n}\nconst lib = 1;\nlet v: I;\nexport { K, v };\n"}, { isolatedModules: true, emitDecoratorMetadata: true, experimentalDecorators: true, module: 99, moduleResolution: 2 }),
  many("decorator-metadata-plain", {"lib.ts": "export interface I { a: number }\n", "main.ts": "import { I } from './lib';\ndeclare function dec(a: any, b: any): void;\nclass A {\n    @dec p!: I;\n}\nconst o: I = { a: 1 };\n"}, { isolatedModules: true, emitDecoratorMetadata: true, experimentalDecorators: true, module: 1 }),
  many("hover-union-method", {"main.ts": "class Arr { size() { return 1; } }\nclass Form {\n    Fields(): Arr | undefined { return undefined; }\n    normalizedEntries() {\n        let Fields = this.Fields();\n        if (!Fields) { Fields = new Arr(); }\n        return { Fields };\n    }\n}\nclass Terminal {\n    Kids(): Arr | undefined { return undefined; }\n    normalizedEntries() {\n        let Kids = this.Kids();\n        if (!Kids) { Kids = new Arr(); }\n        return { Kids };\n    }\n}\ndeclare const parent: Form | Terminal;\nconst entries = parent.normalizedEntries();\n'Kids' in entries ? entries.Kids : entries.Fields;\n"}, { strict: true }),
  many("hover-computed-local", {"main.ts": "declare class Ref {}\nfunction f(fonts: { name: string }[]) {\n    const Font: { [x: string]: Ref } = {};\n    let out: any;\n    for (const font of fonts) {\n        const Resources = { Font: { [font.name]: new Ref() } };\n        out = { Resources };\n        Resources.Font;\n    }\n    const key: string = \"k\";\n    const o = { [key]: 1 };\n    o;\n    return out;\n}\n"}, { strict: true }),
  many("hover-union-predicate", {"main.ts": "interface Cxt { a: number }\ninterface Ctx { b: string }\nexport interface Validate<T = unknown> {\n    (this: Ctx | any, data: any, dataCxt?: Cxt): data is T\n    errors?: null | string[]\n}\nexport interface AsyncValidate<T = unknown> extends Validate<T> {\n    (...args: Parameters<Validate<T>>): Promise<T>\n    $async: true\n}\nexport type AnyValidate<T = any> = Validate<T> | AsyncValidate<T>\ndeclare const def: { validate?: AnyValidate };\nlet v: AnyValidate | undefined = def.validate;\nif (v) { v.call(null, 1); const ok = v(1); ok; }\ndef.validate?.(2);\n"}, { strict: true }),
  // One output file orders the files of scripts, so a use can come before its declaration.
  ...[['unset', {}], ['amd', { module: 2 }], ['none', { module: 0 }]].map(([name, o]) => many(`outfile-order-${name}`, {
    'a.ts': 'early; new Early(); Kind.a; const x = fromB;\nfunction later() { return fromB; }\nclass C { static s = fromB; p = fromB; m() { fromB; } }\nlet t: typeof fromB;\nclass D extends Early {}\nconst e = E.b;\n',
    'b.ts': 'let early = 1;\nclass Early {}\nenum Kind { a }\nconst fromB = 2;\nconst enum E { b = 3 }\n',
  }, { strict: true, outFile: 'file:///out.js', ...o })),
  many('outfile-specifiers', {
    'lib/dep.ts': 'export class A {}\nexport const make = () => new A();\n',
    'main.ts': "import { make } from './lib/dep';\nexport const a: number = make();\nexport const b: string = import('./lib/dep');\nconst made = make();\nexport function f(x = make()) { return { x, made }; }\nf.q = make();\n",
  }, { strict: true, module: 2, outFile: 'file:///out.js' }),
  // Code fixes that write a type from another file import its name.
  ...require('./ts-check-adder.cjs')(),
];
