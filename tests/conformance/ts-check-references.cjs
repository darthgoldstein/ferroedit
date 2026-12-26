// Sources written to exercise find-references, rename and highlights.
const one = (name, source, options = {}, ext = 'ts') => ({ name: `references-${name}`, options, files: [[`file:///main.${ext}`, source]] });
const many = (name, files, options = {}) => ({ name: `references-${name}`, options, files });

module.exports = () => [
  one('locals', `
let count = 0;
count = 1; count += 2; count++; --count;
function add(a: number, b = a) { const sum = a + b; return sum; }
add(count, count);
[count] = [1]; ({ a: count } = { a: 2 }); ({ count } = { count: 3 });
for (count of [1]) {} for (count in {}) {}
declare const ambient: number; ambient;
var twice = 1; var twice: number; twice;
try {} catch (e) { e; }
const { x, y: renamed, ...others } = { x: 1, y: 2, z: 3 }; x; renamed; others.z;
`),
  one('functions', `
function over(a: string): void;
function over(a: number): void;
function over(a: any) {}
over(1); over("");
const expression = function named() { named(); };
const arrow = () => arrow();
export default function () {}
`),
  one('classes', `
class Base {
  static made = 0;
  private hidden = 1;
  #secret = 2;
  constructor(public width: number, private height = 1) { this.width; height; this.height; }
  area() { return this.width * this.height + this.hidden + this.#secret; }
  static create() { this.made++; return new this(1); }
  get size() { return 1; }
  set size(v) {}
}
class Derived extends Base {
  constructor() { super(1); }
  area() { return super.area() + this.width; }
}
class Deeper extends Derived {}
new Base(1).area(); new Derived().area(); new Deeper(); Base.made; Base.create(); new Base(2).size = 3;
const Expr = class Inner { self() { return Inner; } };
`),
  one('interfaces', `
interface Shape { area(): number; readonly name: string; kind: "a" | "b" }
interface Round extends Shape { radius: number }
class Circle implements Round { radius = 1; name = "c"; kind: "a" = "a"; area() { return this.radius; } }
const s: Shape = { area: () => 1, name: "x", kind: "a" };
s.area(); s.name; s["name"]; new Circle().area();
function f({ name, area }: Shape) { return name + area(); }
type U = { tag: string; only: 1 } | { tag: number; other: 2 };
declare const u: U; u.tag;
const lit: U = { tag: "", only: 1 };
let k: Shape["kind"] = "a"; k = "b"; if (k === "a") {}
switch (k) { case "a": break; case "b": break; default: break; }
`),
  one('types', `
type Id = string | number;
let a: Id; let b: Array<Id>;
enum Color { Red, Green = Red + 1 }
Color.Red; let c: Color = Color.Green; let d: Color.Red;
namespace NS { export const v = 1; export interface I {} export namespace Deep { export type T = 1 } }
NS.v; let i: NS.I; let t: NS.Deep.T; import Alias = NS.Deep;
let al: Alias.T;
interface Merged { a: 1 } interface Merged { b: 2 } namespace Merged { export const c = 3 } let m: Merged; Merged.c;
function generic<T extends Merged = Merged>(value: T): T { let x: T = value; return x; }
type M<K extends string> = { [P in K]: P };
type C<X> = X extends Array<infer E> ? E : X;
declare const sym: unique symbol; let q: typeof sym; type Keys = keyof Merged; let ro: readonly string[];
void 0; let v: void; let n: null = null; let u: undefined; let any1: any; let nev: never; let bo: boolean; let bi: bigint; let ob: object; let un: unknown;
`),
  one('labels', `
outer: for (;;) { inner: while (true) { if (1) break outer; else continue inner; } break; }
again: { break again; }
for (const x of []) { continue; }
do { if (x) break; } while (false);
`),
  one('keywords', `
function f(a: number) {
  if (a) { return 1; } else if (a > 1) { return 2; } else
  if (a > 2) { throw new Error(); } else { }
  try { throw 1; } catch (e) { return; } finally { }
  switch (a) { case 1: break; case 2: { return; } default: break; }
  for (;;) { if (a) break; else continue; }
  while (a) { switch (a) { case 1: continue; case 2: break; } }
  do { } while (a);
}
async function g() { await 1; const h = async () => await 2; for await (const x of []) {} await g(); }
function* gen() { yield 1; yield* gen(); const inner = function* () { yield 2; }; }
class K { private a = 1; public b = 2; private c() {} static d; protected e; readonly f = 1; constructor(private p: number, public q: number) {} get g() { return 1; } set g(v) {} declare h: string; }
export const x = 1; export function y() {} export class Z {} export interface W {}
declare module "m" { export const a: number; export function b(): void; }
abstract class A { abstract x(): void; abstract y: number; }
throw 1;
const t = this; this;
`),
  one('objects', `
const name = "n";
const o = { name, value: 1, "quoted": 2, 3: 4, method() { return this.value; }, get g() { return 1; }, ["computed"]: 5 };
o.name; o.value; o.quoted; o["quoted"]; o[3]; o.method(); o.computed; o["computed"];
const { name: first, value } = o;
let a: { p: number }, p = 1; ({ p } = a); ({ p: a.p } = a);
[{ p: p }] = [a];
function take(x: { p: number; q?: string }) {} take({ p: 1, q: "" }); take({ p });
`),
  one('strings', `
type Dir = "up" | "down";
let d: Dir = "up"; d = "down"; if (d === "up") {}
function move(to: Dir) {} move("up");
const free = "up"; const other = 'up';
const map = { up: 1 }; map["up"];
const t: \`x\` = \`x\`;
`),
  one('jsx', `
declare namespace JSX { interface Element {} interface IntrinsicElements { div: { id?: string; title?: string; children?: any }; span: {} } }
function Comp(p: { label: string; children?: any }) { return <div title={p.label}>{p.children}</div>; }
const a = <Comp label="x"><span></span></Comp>;
const b = <div id="a"><div /></div>;
const c = <Comp label="y" />;
const d = <></>;
`, { jsx: 1 }, 'tsx'),
  many('modules', [
    ['file:///a.ts', `export const value = 1;
export function fn() {}
export default class Widget {}
export interface Shape { a: number }
const local = 2; export { local as exposed };
export type { Shape as Form };
export namespace Space { export const inner = 1; }
`],
    ['file:///b.ts', `import Widget, { value, fn as renamed, exposed, Shape } from "./a";
import * as all from "./a";
export { value as again } from "./a";
export * from "./a";
export * as bundle from "./a";
value; renamed(); exposed; new Widget(); let s: Shape; all.value; all.fn(); all.default; all.exposed;
const lazy = import("./a"); lazy.then(m => m.value + m.fn.length);
let t: import("./a").Shape; let w: typeof import("./a");
`],
    ['file:///c.ts', `import { again, value, bundle } from "./b";
import type { Form } from "./a";
import Other from "./a";
export { again };
export default again;
again; value; bundle.value; let f: Form; new Other();
`],
    ['file:///d.ts', `import x, * as y from "./c"; x; y.again; y.default;
export * from "./b";
`],
  ]),
  many('export-equals', [
    ['file:///lib.ts', `class Lib { static run() {} }
export = Lib;
`],
    ['file:///use.ts', `import Lib = require("./lib");
import Def from "./lib";
Lib.run(); Def.run(); new Lib();
export import Again = Lib;
`],
  ], { module: 1, esModuleInterop: true }),
  many('ambient', [
    ['file:///types.d.ts', `declare module "pkg" { export const thing: number; export default thing; }
declare const shared: number;
`],
    ['file:///main.ts', `/// <reference path="./types.d.ts" />
import t, { thing } from "pkg";
t; thing; shared;
declare global { interface Array<T> { mine(): T } }
[1].mine(); export {};
`],
  ]),
  many('scripts', [
    ['file:///one.ts', 'var global1 = 1; function shared() {} interface Window { custom: number }'],
    ['file:///two.ts', 'global1; shared(); window.custom; console.log(global1); Math.max(1, 2); "".length;'],
  ]),
];
