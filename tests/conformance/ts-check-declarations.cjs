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
  // Every TypeScript program the other features are compared on.
  for (const c of [...require('./ts-check-cases.cjs')(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-real.cjs')()]) {
    cases.push({ ...c, name: `prog-${c.name}`, options: { ...c.options, declaration: true } });
  }
  return cases;
};
