// Less travelled checker paths, one or more cases each.
const strict = { strict: true };
const one = (name, source, options = strict, file = 'main.ts') => ({ name: `gap-${name}`, options, files: [[`file:///${file}`, source]] });
const many = (name, files, options = strict) => ({ name: `gap-${name}`, options, files: Object.entries(files).map(([f, s]) => [`file:///${f}`, s]) });

module.exports = () => [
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
];
