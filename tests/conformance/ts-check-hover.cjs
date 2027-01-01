// Sources written to exercise hover: every kind of symbol, doc comments and tags.
const one = (name, source, options = {}, ext = 'ts') => ({ name: `hover-${name}`, options, files: [[`file:///main.${ext}`, source]] });

module.exports = () => [
  one('functions', `
/** Adds two numbers.
 * @param a the first
 * @param b - the second
 * @returns their sum
 * @see add
 */
function add(a: number, b = 2): number { return a + b; }
add(1); const total = add(2, 3);
function over(a: string): string;
function over(a: number): number;
function over(a: any) { return a; }
over(1); over("x");
const arrow = async <T extends object>(value: T, ...rest: T[]) => value;
arrow({ a: 1 });
function local() { function inner(this: Window, x?: string) {} let v = inner; var w = 1; return v; }
`),
  one('classes', `
/** A point. */
class Point<T = number> {
  /** The x. */
  readonly x: number = 0;
  private y?: T;
  protected static origin = new Point();
  static #count = 0;
  constructor(x?: number) { this.x = x ?? 0; Point.#count++; }
  /** @deprecated use length */
  get size() { return this.x; }
  set size(v: number) {}
  abs(): this { return this; }
}
const p = new Point<string>(1); p.x; p.size; p.abs().abs;
abstract class Shape { abstract area(): number; toString() { return "s"; } }
class Square extends Shape { area() { return 1; } toString() { super.toString(); return ""; } }
const s: Shape = new Square(); s.area; const E = class Named {}; new E();
`),
  one('types', `
/** Options of a run.
 * @example
 * const o: Options = { name: "a" };
 */
interface Options { name: string; size?: number; run(x: number): void; readonly [key: string]: unknown }
type Pair<A, B = A> = [first: A, second: B];
type Deep = { a: { b: { c: string; d: number[] } }; fn: (x: number) => void };
const d: Deep = null!; d.a.b.c; d.fn;
const o: Options = { name: "a", run(x) { x; } }; o.name; o.run(1); o["size"];
let pair: Pair<string> = ["a", "b"]; pair[0];
type Keys = keyof Options; let key: Keys;
function f<K extends keyof Options>(k: K): Options[K] { return o[k]; }
enum Color { Red, Green = "g", Blue = 4 }
const enum Bits { A = 1 << 0, B }
Color.Red; Color.Green; Bits.B;
`),
  one('namespaces', `
namespace Outer { export namespace Inner { export const value = 1; export interface Item { id: number } } export function make(): Inner.Item { return { id: Inner.value }; } }
const item = Outer.make(); item.id; Outer.Inner.value;
import Alias = Outer.Inner; Alias.value;
declare module "virtual" { export function v(): void; }
const { id: renamed = 2, ...others } = item; renamed; others;
const [first, second] = [1, "two"]; first; second;
let u: string | number | undefined; if (typeof u === "string") { u.length; } u;
const fixed = "abc" as const; const widened = "abc"; let n = 1n; const re = /x/;
for (const [k, val] of Object.entries({ a: 1 })) { k; val; }
export default function () {}
`),
  // A method of a union of classes: the return type is written from the first one's `return`.
  one('union-single-return', `
class A { m() { const a = 1; return { a }; } n() { return 1; } o() { return "x"; } p() { return { q: 1 }; } r() { return [1]; } s() { return null; } t() { return true; } u() { return () => 1; } v() { const c = 1; return c; } w() { return \`t\${1}\`; } x() { return -1; } y() { return void 0; } z() { return undefined; } }
class B { m() { const b = 1; return { b }; } n() { return "s"; } o() { return 2; } p() { return { r: "" }; } r() { return ["a"]; } s() { return 1; } t() { return 1; } u() { return () => "a"; } v() { const c = "c"; return c; } w() { return 1; } x() { return "n"; } y() { return 1; } z() { return 1; } }
declare const x: A | B;
x.m(); x.n(); x.o(); x.p(); x.r(); x.s(); x.t(); x.u(); x.v(); x.w(); x.x(); x.y(); x.z();
`, { strict: true }),
  // A tuple written as rest parameters, long enough to be cut off.
  one('rest-tuple-truncation', `
interface Current { a?: number; b?: string }
interface Deprecated { ignoreKeywordsWithRef?: boolean; jsPropertySyntax?: boolean }
interface Removed { errorDataPath?: boolean; nullable?: boolean }
type Info<T extends Removed | Deprecated> = { [key in keyof Required<T>]: string };
declare class Base { go(): void }
declare function check(this: Base, opts: Info<Removed | Deprecated>, options: Current & Deprecated & Removed, message: string, log?: "warn" | "error"): void;
declare const removed: Info<Removed>;
export class B extends Base { m(o: Current & Deprecated & Removed) { check.call(this, removed, o, "y"); check.apply(this, [removed, o, "y"]); check.bind(this, removed); } }
`, { strict: true, strictBindCallApply: true }),
  // An imported generic namespace: signatures name it without its type parameters.
  { name: 'hover-imported-generic-namespace', options: {}, files: [
    ['file:///s.ts', `export interface S<I = unknown, O = I> { p: number }
export declare namespace S { interface Seg { k: string } }
`],
    ['file:///main.ts', `import type { S } from './s';
declare const a: ReadonlyArray<string | S.Seg>;
a.map((s) => 1);
a.sort;
declare const b: S.Seg[];
b.map((s) => 1);
b.sort((x, y) => 0);
declare function g<T>(x: T, cb: (v: T, w: S.Seg) => T): S.Seg;
g(b[0], (v) => v);
declare const c: Array<(v: S.Seg) => S.Seg>;
c.indexOf;
`]] },
  // A contextual object literal: hovering its names makes literal types, which orders unions.
  one('union-discriminant-order', `
type Kind = "first" | "enum" | "success" | "any";
interface Ok { type: "success"; value: number }
interface Any { type: "any"; value: string }
declare function take(x: Ok | Any): void;
take({ type: "any", value: "" });
declare const k: { kind: "string" | "number" | "nonoptional" | "success" | "any" };
k.kind;
`),
  // Types too long for one answer: each is written until it passes the writer's limit.
  one('deep', `const nested = ${'[{ a: '.repeat(30)}1${' }]'.repeat(30)};\nnested;\nfunction give() { return nested; }\nfunction take(value: typeof nested, other = nested) {}\ntake(nested);\n`),
  // Past what a hover writes too.
  one('deeper', `const nested = ${'[{ a: '.repeat(70)}1${' }]'.repeat(70)};\nnested;\ndeclare function give(value: typeof nested, ...rest: typeof nested[]): typeof nested;\ngive;\n`),
  one('long', `const wide = { ${Array.from({ length: 90 }, (_, i) => `property${i}: ${i}`).join(', ')} };\nwide;\ndeclare function many<T>(${Array.from({ length: 90 }, (_, i) => `argument${i}: T`).join(', ')}): void;\nmany;\n`),
];
