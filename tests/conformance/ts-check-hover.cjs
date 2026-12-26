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
];
