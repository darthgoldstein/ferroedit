// Sources written to exercise completion: every kind of position.
const one = (name, source, options = {}, ext = 'ts') => ({ name: `completion-${name}`, options, files: [[`file:///main.${ext}`, source]] });
const many = (name, files, options = {}) => ({ name: `completion-${name}`, options, files });

module.exports = () => [
  one('members', `
class Point {
  private secret = 1;
  protected near = 2;
  static origin: Point;
  /** How far across. */
  x = 0;
  /** @deprecated */
  old() {}
  move(dx: number) { this.x += dx; this. }
}
const p = new Point(); p.
p.x.toFixed(); Point.
const maybe: Point | undefined = undefined; maybe?.x; maybe.
const text = "abc"; text.len
[1, 2].ma
const fn = () => 1; fn.
const u: { a: string; common: number } | { b: boolean; common: number } = null!; u.
`),
  one('namespaces', `
namespace Outer { export const value = 1; export function helper() {} export interface Shape {} export namespace Inner { export type Id = string; } const hidden = 2; }
enum Color { Red, Green, Blue }
Outer.
let s: Outer.
let i: Outer.Inner.
Color.
let c: Color = Color.Red; switch (c) { case Color.Red: break; case  }
let k: "a" | "b" | 3 = "a"; switch (k) { case "a": break; case  }
import alias = Outer.
`),
  one('keywords', `
function f(a: number) {
  if (a) { ret }
  const x = a
  for (;;) { brea }
}
class C {  }
interface I {  }
let t: typeof f; type T = key
label: while (true) { break  }
inner: for (;;) { continue inn }
async function g() { aw }
`),
  one('objects', `
interface Options { name: string; size?: number; flag: boolean; nested: { deep: string; other?: number } }
declare function open(o: Options): void;
open({  });
open({ name: "x",  });
open({ nested: {  } });
const base: Partial<Options> = { flag: true };
const merged: Options = { ...base,  };
const { name,  } = {} as Options;
function destructure({ size,  }: Options) {}
type Handlers = { run(input: string): void; stop: () => void };
const h: Handlers = { run(input) { input. }, };
`),
  one('literals', `
type Mode = "read" | "write" | 'append';
let m: Mode = "";
declare function use(mode: Mode, flag?: 1 | 2): void;
use("", ); use("read",  );
const obj = { "with space": 1, plain: 2 };
obj["" ]; obj["pl
let q: Mode | "" = ''
if (m === "") {}
if ("" in obj) {}
interface Events { click: MouseEvent; key: KeyboardEvent }
declare function on<K extends keyof Events>(type: K, listener: (e: Events[K]) => void): void;
on("", e => e.);
let e: Events[""];
let p: Pick<Events, "">;
`),
  one('types', `
interface Animal { legs: number }
type Pet<T extends Animal = Animal> = T;
let a: Ani
let b: Pet<>;
let c: Array<
function g<T extends Animal>(x: T): T { let y: T; return x as  }
let d = {} as
class D implements  {}
class E extends  {}
let f: typeof
let k: keyof
`),
  one('classes', `
abstract class Base { abstract run(): void; stop() {} name = ""; static make() {} private hidden() {} }
class Derived extends Base {
  
  override 
  static 
  constructor(private a: number, pub) { super(); }
}
interface Shape { area(): number; kind: string }
class Square implements Shape {
  ar
}
`),
  one('jsx', `
declare namespace JSX { interface Element {} interface IntrinsicElements { div: { id?: string; className?: string; onClick?: () => void }; span: {} } }
function Button(props: { label: string; kind?: "primary" | "secondary" }): JSX.Element { return <div />; }
const a = <Button label="x" kind="" />;
const b = <div  ></div>;
const c = <
const d = <div><span></ 
const e = <div id={}></div>
`, { jsx: 2 }, 'tsx'),
  one('jsdoc', `
/**
 * @
 * @param  
 */
function one(alpha: number, beta = 2) {}
/** @param {num} al */
function two(al: number, { x, y }: any) {}
/**
 * 
 */
function three(gamma: string) {}
`),
  one('javascript', `
/** @type {number} */
var count = 1;
function add(first, second) { return fir }
const object = { alpha: 1 }; object.al
count.
/**
 * @param  
 */
function doc(value, { inner } = {}) {}
`, { allowJs: true }, 'js'),
  one('imports', `
import {  } from "./other";
declare module "quoted-module" { export const q: number; }
import x from "";
const y = require("");
export {  };
`),
  many('modules', [
    ['file:///other.ts', 'export const alpha = 1; export function beta() {} export default class Gamma {} export type Delta = string;'],
    ['file:///main.ts', 'import {  } from "./other";\nimport * as o from "./other";\no.\nimport Gam, { al } from "./other";\nexport {  } from "./other";\nbet\nlet d: o.\n'],
  ]),
];
