// Sources written to exercise inlay hints.
const one = (name, source, options = {}, ext = 'ts') => ({ name: `inlay-${name}`, options, files: [[`file:///main.${ext}`, source]] });

module.exports = () => [
  one('variables', `
const a = 1; let b = 2; var c = "x"; const d = [1, 2]; const e = { p: 1, q: "" }; const f = new Map<string, number>();
let g = [d, e] as const; const h = null; let i = undefined; const j = Math.random(); let k = j; const string = String(1);
const fn = (x: number) => x; const arr = d.map(v => v * 2); const { p, q } = e; const [first] = d; let later: number; let l;
const big = { alpha: 1, beta: "two", gamma: true, delta: [1, 2, 3], epsilon: { zeta: 1n, eta: null }, theta: () => 1, iota: Symbol(), kappa: 12345678 }; let m = big;
declare const u: unique symbol; let n = u; const t = \`a\${a}\`; let un: string | number; const o = 1 as number; const s = Symbol();
namespace N { export const v = 1; } const ns = N;
class Self { field = 1; other; inferred = [this]; declare d: string; static s = () => this; typed: number = 2; }
`, { strict: true }),
  one('parameters', `
function take(alpha: number, beta: string, ...rest: boolean[]) {}
declare function tuple(...args: [first: string, second?: number, ...others: boolean[]]): void;
declare function plain(...args: [string, number]): void;
const alpha = 1, beta = "";
take(1, "", true, false); take(alpha, beta); take(/* alpha */ 1, /** beta */ "");
take(
  /* alpha */ 1,
  /** beta */ "",
);
tuple("a", 2, true); plain("", 1); const pair = [1, ""] as const; take(...pair); tuple(...["a", 1] as const);
const o = { alpha, beta: { beta } }; take(o.alpha, o.beta.beta); take((1), -1, !true); take(Infinity, \`x\`, undefined as any);
new Set([1]); new Array(3); class C { constructor(public width: number, height?: number) {} } new C(1, 2); new C;
[1].forEach(x => x); console.log(1, 2); parseInt("1", 10); JSON.stringify({}, null, 2);
function over(a: string): void; function over(b: number): void; function over(c: any) {} over(1); over(""); over(true);
`, { strict: true }),
  one('returns', `
function a() { return 1; } function b(x: number) { if (x) return "s"; return null; } const c = () => {}; const d = (x: string) => x.length;
const e = async x => x; function* f() { yield 1; return ""; } async function g() {} const h = function () { return this; };
class K { method() { return this; } get size() { return 1; } static make() { return new K(); } empty(): void {} is(x: unknown) { return typeof x === "string"; } }
function guard(x: string | number) { return typeof x === "number"; }
function asserted(x: unknown): asserts x {} const obj = { m() { return [1, "a"] as const; }, n: () => ({ a: 1 }) };
declare function later(cb: (a: number, b: string) => void): void; later((a, b) => {}); later(function (a, b) { return a; });
const contextual: (a: number, b?: string) => void = (a, b) => {};
[1, 2].reduce((acc, v, i) => acc + v + i, 0); ["a"].map((s, _) => s);
const withThis: { n: number; f(this: { n: number }, x: number): void } = { n: 1, f: function (this, x) {} };
const x = y => y;
`, { strict: true }),
  one('enums', `
enum A { x, y, z = 10, w, v = "s", u = "t".length, t }
const enum B { one = 1 << 0, two = 1 << 1, both = one | two, half = 0.5, big = 1e21, neg = -1, nan = NaN, inf = Infinity }
declare enum C { q, r = 2, s }
`),
  one('jsx', `
declare namespace JSX { interface Element {} interface IntrinsicElements { div: { onClick?: (e: { x: number }) => void } } }
const el = <div onClick={e => e.x} />;
const list = [1].map(n => <div key={n} />);
function Comp(props: { a: number }) { return <div />; }
`, { jsx: 1 }, 'tsx'),
];
