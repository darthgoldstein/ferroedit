// Generic inference and contextual typing that ordinary TypeScript leans on.
const one = (name, source, options = { strict: true }) => ({ name: `generics-${name}`, options, files: [['file:///main.ts', source]] });

module.exports = () => [
  one('higher-order', `
declare function pipe<A extends any[], B, C>(ab: (...args: A) => B, bc: (b: B) => C): (...args: A) => C;
declare function list<T>(a: T): T[];
declare function box<V>(x: V): { value: V };
const listBox = pipe(list, box);
const x1 = listBox(42).value;
const flipped = pipe(<T>(x: T) => [x] as const, a => a[0]);
const s = flipped("a");
declare function map<T, U>(f: (x: T) => U): (xs: T[]) => U[];
const boxAll = map(box);
const y = boxAll([1, 2]);
declare function compose<A, B, C>(f: (b: B) => C, g: (a: A) => B): (a: A) => C;
const both = compose(box, list);
const z = both("z");
`),
  one('contextual-return', `
declare function f<T>(cb: () => (x: T) => void, v: T): T;
f(() => x => { x.toFixed(); }, 1);
declare function g<T>(v: T): (cb: (x: T) => void) => void;
g("a")(x => x.length);
declare function h<T, R>(make: (v: T) => R): (v: T) => R;
const up: (v: string) => string = h(v => v.toUpperCase());
declare function id<T>(f: T): T;
const id2: <U>(x: U) => U = id(x => x);
declare function wrap<T>(x: T): { then(cb: (v: T) => void): void };
wrap([1]).then(v => v.length);
`),
  one('mapped-contextual', `
type Handlers<T> = { [K in keyof T]: (value: T[K]) => void };
declare function on<T>(source: T, handlers: Handlers<T>): void;
on({ a: 1, b: "x" }, { a: v => v.toFixed(), b: v => v.length });
const h: Handlers<{ n: number }> = { n: v => v.toExponential() };
type Getters<T> = { [K in keyof T]: () => T[K] };
declare function getters<T>(g: Getters<T>): T;
const got = getters({ a: () => 1, b: () => "s" });
const got_a = got.a;
declare function arr<T extends any[]>(x: { [K in keyof T]: (v: T[K]) => void }): T;
const r = arr([(v: number) => {}, (v: string) => {}]);
`),
  one('union-signatures', `
type F = ((x: number) => void) | ((x: number, y: string) => void);
const f: F = (x, y) => { x.toFixed(); };
type G = ((x: string) => void) & ((x: number) => void);
const g: G = x => {};
declare const list: string[] | number[];
list.forEach(v => v.toString());
const mapped = list.map(v => v);
`),
  one('instanceof', `
class Box<T> { constructor(public v: T) {} }
declare function pick<T>(f: (x: unknown) => x is T): T;
const p = pick((x): x is Box<number> => x instanceof Box);
declare function q<T>(v: T, f: (x: T) => boolean): void;
q(new Box(1) as object, x => x instanceof Box);
`),
  one('await', `
declare const t: { then(cb: (v: number) => void): void };
async function a() { const v = await t; return v + 1; }
declare const p: Promise<string>;
async function b() { if (p) {} const x = p + ""; const y = (await p).length; }
`),
  one('reverse-mapped', `
declare function unwrap<T>(boxed: { [K in keyof T]: { v: T[K] } }): T;
const u = unwrap({ a: { v: 1 }, b: { v: "s" } });
u.a; u.b;
let q = unwrap;
`),
  one('variadic', `
declare function tail<T extends any[]>(...args: [...T, string]): T;
const t = tail(1, true, "x");
declare function both<T extends any[], U extends any[]>(a: [...T, ...U]): [T, U];
const b = both([1, "a"]);
declare function lead<T extends unknown[]>(x: [string, ...T, number]): T;
const l = lead(["a", true, 2n, 3]);
function curry<A extends any[], B extends any[]>(f: (...args: [...A, ...B]) => void, ...a: A): (...b: B) => void { return (...b) => f(...a, ...b); }
curry((a: number, b: string) => {}, 1)("x");
`),
  one('expando', `
function widget() {}
widget.defaults = { size: 1 };
widget.kind = "button";
widget.count = 0; widget.count = 2;
widget.tag = Symbol();
const arrow = () => 1;
arrow.label = "a";
arrow["quoted"] = true;
widget.defaults.size; widget.kind; widget.count; arrow.label; arrow.missing;
const annotated: { (): void; extra: number } = () => {};
annotated.extra = 1;
function later() { return later.memo; }
later.memo = [1, 2];
`),
  one('binding-predicates', `
function isPair({ a }: { a: unknown }): a is string { return true; }
declare let v: { a: unknown };
if (isPair(v)) v.a;
const handler: (...args: ["a", number] | ["b", string]) => void = (kind, data) => { if (kind === "a") data.toFixed(); };
`),
];
