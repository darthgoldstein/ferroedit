// Code fixes that write a type from another file, and so must import its name.
const dep = 'export class A {}\nexport class B<T> { t!: T }\nexport default class D {}\nexport interface I { a(x: A): B<D>; b: A | D; c?: B<A> }\nexport const make = () => new A();\nexport const makeB = () => new B<D>();\nexport const makeD = () => new D();\nexport abstract class Base { abstract f(x: A): B<A>; abstract g: D; }\nexport enum E { x }\nexport const e = () => E.x;\n';
const more = 'export class Z {}\nexport interface Y<T extends Z = Z> { y: T }\nexport type U = { u: 1 };\nexport interface J { m<T extends Z>(t: T, u?: U): asserts t is T & Y; get g(): Y; set g(v: Y); n: typeof make; o: Z.Missing }\nexport const make = () => new Z();\nexport const makeY = () => null! as Y;\n';
const fix = (name, main, options = { strict: true, module: 99 }, ext = 'ts') => ({
  name: `gap-import-${name}`,
  files: [['file:///lib/dep.ts', dep], ['file:///lib/more.ts', more], [`file:///main.${ext}`, main]],
  options,
});

module.exports = () => [
  fix('implements', "import { I } from './lib/dep';\nclass C implements I {}\n"),
  fix('abstract', "import { Base } from './lib/dep';\nclass C extends Base {}\n"),
  fix('property', "import { make, makeB, makeD, e } from './lib/dep';\nclass C { m() { this.p = make(); this.q(makeB()); this.r = [makeD()]; this.s = e(); } }\n"),
  fix('infer', "import { make, makeB, makeD } from './lib/dep';\nfunction f(x) { return x; }\nf(make());\nlet v;\nv = makeB();\nfunction g(a, b) {}\ng(makeD(), make());\n", { noImplicitAny: true, module: 99 }),
  fix('function', "import { make, makeB } from './lib/dep';\ncreate(make(), makeB());\nconst o: { x: number } = { x: 1 }; o.y = make(); o.z(makeB());\n"),
  fix('commonjs', "import { I, makeD } from './lib/dep';\nclass C implements I {}\nclass K { m() { this.z = makeD(); } }\n", { strict: true, module: 1 }),
  fix('script-js', "import { make } from './lib/dep';\nfunction f(x) { return x; }\nf(make());\n", { allowJs: true, checkJs: false, noImplicitAny: true, module: 99 }),
  fix('generics', "import { J } from './lib/more';\nclass C implements J {}\n"),
  fix('namespace', "import * as dep from './lib/dep';\nclass C implements dep.I {}\ncreate(dep.makeD(), dep.make());\n"),
  fix('type-only', "import type { I } from './lib/dep';\nclass C implements I {}\n"),
  fix('default-there', "import D, { I } from './lib/dep';\nclass C implements I {}\n"),
  fix('unsorted', "import { make, I, E } from './lib/dep';\nclass C implements I {}\n"),
  fix('verbatim', "import type { I } from './lib/dep';\nimport { makeD } from './lib/dep';\nexport class C implements I {}\ncreate(makeD());\n", { strict: true, module: 99, verbatimModuleSyntax: true }),
  fix('new-declarations', "declare const x: import('./lib/dep').I;\nclass C implements import('./lib/dep').I {}\nfunction f(a) {}\nf(x.a(null!));\nf(x.b);\n", { strict: true, module: 99 }),
  fix('parameter', "import { make, makeD } from './lib/dep';\nfunction f(a: number) {}\nf(1, make(), makeD());\n"),
];
