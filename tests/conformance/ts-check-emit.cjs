// Cases of the JavaScript a file is written as: the constructs that are more than removed types,
// and the programs of the other checks under the options that change what is written.
const one = (name, source, options, ext = 'ts') => ({ name, files: [[`file:///main.${ext}`, source]], options });

const written = {
  'types': 'interface I { a: string }\ntype T = I | null;\nlet v: T = null;\nfunction f<U>(this: I, a?: U, b: number = 1, ...c: any[]): asserts a is U {}\nconst x = <any>v as unknown satisfies object;\nconst y = v!!.a!;\nconst z = (v as any).a, w = (<I>v).a;\nabstract class A<T> extends Array<T> implements I { private a!: string; protected b?: number; public readonly c = 1; declare d: string; abstract e(): void; static override f(): void; }\nexport type { T };\ndeclare const q: number;\ndeclare function g(): void;\ndeclare class H {}\ndeclare enum K { a }\ndeclare namespace L { const m: number }\ndeclare module "n" {}\nexport as namespace Lib;\n',
  'overloads': 'function f(a: string): void;\nfunction f(a: any) {}\nclass C {\n  constructor(a: string);\n  constructor(a: any) {}\n  m(a: string): void;\n  m(a: any) {}\n  get g(): string { return ""; }\n}\n',
  'comments': '// leading\n/** doc */\ninterface I {} // trailing\n\n// before let\nlet a: number /* inner */ = 1; // after\n\n/* before type */\ntype T = string;\n\nfunction f(/* p */ a: string /* q */) {\n  // only a comment\n}\n',
  'enum': 'enum E { a, b = 5, c, "d e" = -1, f = "x", g = f, h = a << 2, i = "a" + "b", j = Math.random(), k }\nexport enum F { x }\nenum E { more = 100 }\nfunction f() { enum G { y = `z` } return G.y; }\nconst enum H { a = 1, b }\nlet v = [H.a, H.b, H["b"], E.b];\ndeclare let q: any;\n',
  'const-enum-comments': 'const enum C { a = -1, b = "s" }\nconst x = C.a + C["b"];\nC.a.toString();\n',
  'enum-references': 'enum E { a, b = a + 1, c = E.b * 2, d = c }\n',
  'namespace': 'namespace N {\n  export const a = 1, b = a;\n  export let c: number;\n  export function f() { return a + b; }\n  export class C { m() { return f(); } }\n  const hidden = 2;\n  export const o = { a, hidden };\n  export namespace M { export const d = a; }\n  export enum E { x }\n  interface I {}\n}\nnamespace N { export const e = a; }\nnamespace Outer.Inner.Deep { export var v = 1; }\nnamespace Types { interface I {} export type T = I; }\nexport namespace X { export import Y = N.M; import Z = N.E; export const y = [Y.d, Z.x]; }\n',
  'namespace-merge': 'class C {}\nnamespace C { export const a = 1; }\nfunction f() {}\nnamespace f { export const b = 2; }\nnamespace A { export const A = 1; export const x = A; }\n',
  'parameter-properties': 'class B {}\nclass C extends B {\n  p = 1;\n  constructor(private a: string, public b = 2, readonly c?: boolean) {\n    "use strict";\n    super();\n    this.p = b;\n  }\n}\nclass D { constructor(protected a: number) {} }\nclass E { constructor(private a: number) { console.log(a); } }\nclass F extends B { constructor(private a: number) { try { super(); } catch {} } }\nconst G = class { constructor(override x: number) {} };\n',
  'imports': 'import def, { T, v, type U } from "./m";\nimport * as ns from "./m";\nimport type X from "./m";\nimport "./m";\nimport { T as T2 } from "./m";\nimport unused from "./m";\nlet a: T = v;\nlet b: ns.T;\nlet c: typeof def;\nexport { v, T2 };\nexport type { U };\nexport * from "./m";\nexport * as all from "./m";\nexport { x, type y } from "./m";\n',
  'import-equals': 'namespace N { export namespace M { export const a = 1; } export interface I {} }\nimport A = N.M;\nimport B = N.M;\nimport I = N.I;\nexport import C = N.M;\nlet v: I = A.a;\n',
  'export-equals': 'const a = 1;\nexport = a;\n',
  'export-default': 'interface I {}\nexport default I;\n',
  'export-default-value': 'const a = 1;\nexport default a;\nexport {};\n',
  'only-types': 'import { T } from "./m";\nexport interface I { t: T }\n',
  'strict': 'var a = 1;\n',
  'strict-prologue': '"use strict";\nvar a = 1;\n',
};

module.exports = () => {
  const dependency = ['file:///m.ts', 'export default function def() {}\nexport interface T {}\nexport interface U {}\nexport const v: T = {};\nexport const x = 1;\nexport type y = string;\n'];
  const cases = [];
  for (const [name, source] of Object.entries(written)) {
    const files = source.includes('"./m"') ? [[`file:///main.ts`, source], dependency] : [[`file:///main.ts`, source]];
    for (const [suffix, options] of [['', {}], ['-strict', { alwaysStrict: true }], ['-preserve', { preserveConstEnums: true }], ['-isolated', { isolatedModules: true }],
      ['-verbatim', { verbatimModuleSyntax: true }], ['-nocomments', { removeComments: true }], ['-crlf', { newLine: 0 }]]) {
      cases.push({ name: `${name}${suffix}`, files, options });
    }
  }
  const decorated = {
    'class': 'declare function d(x: any): any;\n@d class A {}\n@d export class B {}\n@d export default class C {}\n',
    'members': 'declare function d(...x: any[]): any;\nconst k = "k";\nexport class A {\n  @d p?: string;\n  @d static s = 1;\n  @d get g() { return 1; }\n  set g(v) {}\n  @d m(@d a: number, @d b?: string) {}\n  @d [k]() {}\n  @d [1 + 1]: number;\n  @d "lit" = 1;\n  @d 5() {}\n}\n',
    'self-reference': 'declare function d(x: any): any;\n@d class A {\n  static make() { return new A(); }\n  next?: A;\n}\nnew A();\n',
    'in-namespace': 'declare function d(x: any): any;\nnamespace N {\n  @d export class A {}\n  export class B { @d m() {} }\n}\n',
    'parameter-property': 'declare function d(...x: any[]): any;\nclass A { constructor(@d private a: number, @d() b = 1) {} }\n',
    'comments': 'declare function d(x: any, y?: any): any;\n// on the class\n@d // after\nclass A {\n  // on the member\n  @d\n  m() {} // trailing\n}\n',
  };
  for (const [name, source] of Object.entries(decorated)) {
    cases.push(one(`decorators-${name}`, source, { experimentalDecorators: true }));
    cases.push(one(`decorators-off-${name}`, source, {}));
  }
  const jsx = 'declare const React: any;\ndeclare namespace JSX { interface IntrinsicElements { [n: string]: any } }\nexport const C = (p: any) => (\n  <div className="a" data-x=\'b\' {...p} key="k">\n    text &amp; more &nbsp;&#65;\n    {p.x} {...p.y}\n    <span />\n    <>\n      <C a={<b/>} b />\n    </>\n    {/* comment */}\n  </div>\n);\n';
  for (const [name, options] of [['classic', { jsx: 2 }], ['automatic', { jsx: 4 }], ['dev', { jsx: 5 }], ['source', { jsx: 4, jsxImportSource: 'preact' }], ['factory', { jsx: 2, jsxFactory: 'h.make', jsxFragmentFactory: 'Frag' }], ['preserve', { jsx: 1 }]]) {
    cases.push(one(`jsx-${name}`, jsx, options, 'tsx'));
  }
  const commonjs = {
    'imports': 'import d, { a, b as c } from "./m";\nimport * as ns from "./m";\nimport "./side";\nimport x = require("./m");\nimport e, * as all from "./m";\nd(a, c, ns.a, ns, x, e, all);\nd();\nns.a();\nc`t`;\nconst o = { a, c, d };\n',
    'exports': 'export const a = 1, b = [a];\nexport let c: number;\nexport var f = () => f();\nexport function g() { return a + g(); }\nexport class H { m() { return new H(); } }\nconst i = 2, j = 3;\nexport { i, j as k, j as "l m" };\nfunction n() {}\nclass O {}\nexport { n, O as P };\nc = 1; c++; ++c; const q = c++ + --c;\n',
    'default-expression': 'const a = 1;\nexport default a + 1;\n',
    'default-function': 'export default function () {}\n',
    'default-class': 'export default class {}\n',
    'default-named': 'export default function f() {}\nf();\n',
    'assigned': 'let n = 0;\nexport { n, n as m };\nn = 1;\nn += 2;\nn++;\nfor (let i = 0; i < 3; i++) n = i;\n',
    'reexports': 'export * from "./m";\nexport { x, v as w, default as z } from "./m";\nexport * as all from "./m";\nexport { y as default } from "./m";\n',
    'reexport-imported': 'import { x, v } from "./m";\nimport d from "./m";\nimport * as ns from "./m";\nexport { x, v as w, d, ns };\n',
    'export-equals': 'import m = require("./m");\nconst a = m;\nexport = a;\n',
    'enum-namespace': 'export enum E { a }\nexport namespace N { export const x = E.a; }\nenum F { b }\nexport { F };\nF.b; E.a; N.x;\n',
    'dynamic': 'export const load = () => import("./m");\n',
    'dynamic-script': 'const p = import("./m");\n',
    'script': 'var a = 1;\nfunction f() { return a; }\n',
    'nested': 'export const a = 1;\nif (a) { const b = a; function f() { return a; } f(); }\nfor (const k of [a]) { k; a; }\n',
    'shadow': 'export const a = 1;\nfunction f(a: number) { return a; }\n{ const a = 2; a; }\nconst o = { a: a, [a]: a };\no.a;\n',
    'prologue-comments': '// head\n"use client";\n/** about a */\nexport const a = 1; // tail\n\n// about f\nexport function f() {}\n',
  };
  for (const [name, source] of Object.entries(commonjs)) {
    const files = [[`file:///main.ts`, source], dependency, ['file:///side.ts', 'export {};\n']];
    for (const [suffix, options] of [['', { module: 1 }], ['-interop', { module: 1, esModuleInterop: true }]]) {
      cases.push({ name: `commonjs-${name}${suffix}`, files, options });
    }
  }
  const more = {
    'collisions': 'import { a } from "./m";\nimport { x } from "./side/m";\nconst m_1 = 1;\na; x; m_1;\n',
    'heritage': 'import { B } from "./m";\nimport d from "./m";\nexport class C extends B { m(x: typeof d) { return new d(); } }\nexport class D extends C {}\n',
    'comments': 'import { a } from "./m"; // about a\n\n/** doc */\nexport const b = a; /* after */\n// last\nexport * from "./m";\n// end\n',
    'templates': 'import { t } from "./m";\nt`a${t(1)}b`;\nnew t();\n(t)();\nt.u?.(1);\nlet s = { t, u: t };\ns = [t, ...t] as any;\n',
    'unused': 'import { a, b } from "./m";\nimport c from "./m";\nimport * as ns from "./m";\nlet v: typeof a;\nexport {};\n',
    'decorated': 'import { d } from "./m";\n@d export class A { @d m() {} }\n@d export default class B {}\n',
  };
  for (const [name, source] of Object.entries(more)) {
    const files = [[`file:///main.ts`, source], dependency, ['file:///side/m.ts', 'export const x = 1;\n']];
    for (const [suffix, options] of [['', { module: 1, experimentalDecorators: true }], ['-interop', { module: 1, esModuleInterop: true, alwaysStrict: true }], ['-es', { experimentalDecorators: true }]]) {
      cases.push({ name: `commonjs-${name}${suffix}`, files, options });
    }
  }
  cases.push(one('commonjs-javascript', 'const a = require("./m");\nmodule.exports = a;\n', { module: 1, allowJs: true }, 'js'));
  cases.push({ name: 'commonjs-jsx', files: [['file:///main.tsx', 'import React from "react";\nexport const a = <div />, b = <></>;\n'], ['file:///react.d.ts', 'declare module "react" { const React: any; export default React; }\ndeclare namespace JSX { interface IntrinsicElements { div: any } }\n']], options: { module: 1, jsx: 2 } });
  cases.push(one('commonjs-jsx-automatic', 'export const a = <div><span /></div>;\n', { module: 1, jsx: 4 }, 'tsx'));
  cases.push(one('tsx', 'const a: number = 1;\nexport const b = <div id={a as any}>x</div>;\n', { jsx: 1 }, 'tsx'));
  // Programs of the other checks: mostly types, classes and expressions.
  cases.push(...require('./ts-check-cases.cjs')(), ...require('./ts-check-snippets.cjs')(), ...require('./ts-check-stress.cjs')(), ...require('./ts-check-real.cjs')());
  return cases;
};
