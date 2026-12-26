// Sources written to exercise signature help: calls of every kind, type arguments and parameters of
// functions written where a signature is expected.
const one = (name, source, options = {}, ext = 'ts') => ({ name: `signature-${name}`, options, files: [[`file:///main.${ext}`, source]] });

module.exports = () => [
  one('calls', `
/** Adds numbers.
 * @param a the first
 * @param b the second
 */
function add(a: number, b?: number, c = 3): number { return a; }
add(1, 2, 3); add(); add(1,); add( /* c */ 1 , "x" ); add(1
function over(a: string): void;
/** Second. */
function over(a: number, b: string): number;
function over(a: any, b?: any) { return a; }
over(1, "a"); over("s"); over(true); over(1, 2, 3);
declare function many(first: string, ...rest: number[]): void;
many("a", 1, 2, 3);
declare const nothing: () => void; nothing();
const s = "a(b, c)"; // add(1, 2)
`),
  one('rest', `
declare function pair(...args: [string, number?]): void;
pair("a", 1); pair(
declare function either(...args: [a: string] | [b: number, c: boolean]): void;
either("a"); either(1, true);
declare function labeled(x: number, ...rest: [y: string, ...z: boolean[]]): void;
labeled(1, "a", true, false);
declare function mixed(...args: [string, ...number[], boolean]): void;
mixed("a", 1, 2, true);
const tuple: [number, number] = [1, 2];
declare function four(a: number, b: number, c: number, d: number): void;
four(...tuple, 3, 4);
declare function middle(...a: number[], ): void; middle(1, 2);
`),
  one('generic', `
function identity<T extends string | number = string>(value: T): T { return value; }
identity<string>("a"); identity(1); identity<>(); identity<number, string>(1);
declare function map<T, U>(items: T[], f: (item: T, index: number) => U): U[];
map([1, 2], (x) => x + 1); map<string, number>(["a"], x => x.length);
interface Box<T, U = T> { value: T; other: U }
let b: Box<string, number>; let c: Box<
class Holder<K extends keyof any> { constructor(public key: K) {} }
new Holder("a"); new Holder<number>(1); let h: Holder<
type Alias<A, B extends A[]> = [A, B];
let al: Alias<string, string[]>;
function outer<V>(v: V) { function inner<W extends V>(w: W): [V, W] { return [v, w]; } inner(v); }
const open = identity<
`),
  one('members', `
class Shape {
  /** Moves it.
   * @param dx across
   */
  move(dx: number, dy: number): this { return this; }
  static create(name: string): Shape { return new Shape(); }
}
class Square extends Shape {
  constructor(public size: number) { super(); }
  move(dx: number, dy: number) { return super.move(dx, dy); }
}
new Square(2).move(1, 2); Shape.create("x"); new Shape;
const maybe: Square | undefined = undefined; maybe?.move(1, 1);
const obj = { go(this: Shape, speed: number): void {}, run: (distance: number) => distance };
obj.run(1); obj.go.call(obj as any, 1);
declare function isText(value: unknown): value is string; isText(1);
declare function ensure(value: unknown): asserts value; ensure(true);
declare let anything: any; anything(1, 2);
declare let ctor: { new (a: string): object; new (a: string, b: number): object }; new ctor("a", 1);
`),
  one('contextual', `
type Handler = (event: string, code: number) => void;
const h: Handler = (event, code) => {};
function on(handler: Handler) {} on((e, c) => { on((x, y) => {}) });
interface Listener { handle(name: string, count: number): void }
const l: Listener = { handle(name, count) {} };
const many: { cb: (a: number, b: string, c: boolean) => void } = { cb: function (a, b, c) {} };
let fn: (value: number) => number = (v) => v;
[1, 2].map((item, index, all) => item);
`),
  one('templates', `
declare function tag(parts: TemplateStringsArray, a: number, b: string): string;
tag\`\`; tag\`a\${1}b\${"x"}c\`; tag\`only\`; tag\`x\${1}\`;
tag\`open \${2
`),
  one('jsx', `
declare namespace JSX { interface Element {} interface IntrinsicElements { div: { id?: string } } }
function Button(props: { label: string }): JSX.Element { return <div />; }
const a = <Button label="x" />; const b = <div id="y">text</div>;
`, { jsx: 2 }, 'tsx'),
  one('nested', `
declare function f(a: number, b: number): number;
declare function g(x: string): number;
f(g("a"), f(1, g(""))); f(f(f(
`),
  one('long', `
interface Options { first: string; second: number; third: boolean; fourth: string[]; fifth: { nested: number; other: string } }
declare function configure(options: Options, extra: { alpha: string; beta: number; gamma: boolean; delta: string; epsilon: number; zeta: boolean; eta: string }): Promise<Map<string, Options[]>>;
configure({} as Options, {} as any);
declare function destructured({ a, b }: { a: number; b: string }, [c, d]: [number, number], ...{ length }: any[]): void;
destructured({ a: 1, b: "" }, [1, 2]);
`),
];
