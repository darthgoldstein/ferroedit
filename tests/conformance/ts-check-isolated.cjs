// `isolatedDeclarations` errors, for the quick fixes that write the types they ask for.
const one = (name, source, options = {}) => ({ name: `isolated-${name}`, options: { declaration: true, isolatedDeclarations: true, target: 99, module: 99, ...options }, files: [['file:///main.ts', source]] });

const programs = {
  variables: 'declare function make(): { a: number; b: string };\nexport const a = make();\nexport let b = 1 + 2;\nexport const c = `x${a.a}`, d = make().a;\nexport var e = Math.random() > 0.5 ? "yes" : "no";\n',
  functions: 'declare function make(): number;\nexport function f() { return make(); }\nexport const g = () => make();\nexport const h = function (x: number) { return x + make(); };\nexport class C {\n  m() { return make(); }\n  get n() { return make(); }\n  p = make();\n  static readonly q = make();\n}\n',
  parameters: 'declare function make(): number;\nexport function f(a = make(), b = make()): void {}\nexport function g(a = 1 + 1, b?: number, c = make()): void {}\nexport class C { constructor(public x = make()) {} }\n',
  defaults: 'declare function make(): number;\nexport default make() + 1;\n',
  'default-object': 'declare function make(): number;\nexport default { a: make() };\n',
  objects: 'declare function make(): number;\ndeclare const other: { z: boolean };\nexport const o = { a: make(), b: { c: make() }, d: [make()] };\nexport const s = { ...other, e: 1 };\nexport const n = make();\nexport const sh = { n };\n',
  arrays: 'declare function make(): number;\nexport const a = [1, 2, 3];\nexport const b = [make(), "x"];\nconst rest = [1, 2] as const;\nexport const c = [...rest, 3] as const;\nexport const d = { x: [...rest] } as const;\n',
  spreads: 'declare function make(): { q: number };\nconst base = { a: 1 };\nexport const o = { ...base, ...make(), b: 2 };\nexport const p = { x: { ...make() } };\n',
  expando: 'declare function make(): number;\nexport function f() {}\nf.a = make();\nf.b = "text";\nf["c"] = 1;\nexport const g = () => {};\ng.d = 2;\n',
  classes: 'declare function Base(n: number): new () => { a: number };\nexport class C extends Base(1) {}\nexport class D extends Base(2) /* kept */ { m(): void {} }\n',
  destructuring: 'declare function make(): { a: number; b: { c: string; d?: number }; e: number[] };\nexport const { a, b: { c, d = 5 } } = make();\nexport const [f, , g] = [1, 2, 3];\nconst source = make();\nexport const { e: [h], a: i } = source;\n',
  predicates: 'export const isString = (x: unknown) => typeof x === "string";\nexport function isNumber(x: unknown) { return typeof x === "number"; }\n',
  generics: 'interface Box<T, U = string> { t: T; u: U }\ndeclare function box<T>(t: T): Box<T>;\nexport const a = box(1);\nexport const m = new Map<string, number>();\nexport const s = Symbol();\nexport const p = Promise.resolve(1);\n',
  literals: 'declare function make(): number;\nexport let a = make() as const;\nexport const u = undefined, n = null;\nexport let w = 1 as 1 | 2;\nexport let v = [1, make()] as const;\n',
  nested: 'declare function make(): number;\nexport namespace N {\n    export const a = make();\n    export class C {\n        m(x = make()) {\n            return x;\n        }\n    }\n}\n',
  'multiline-types': 'declare function make(): {\n    a: number;\n    b: { c: string; d: number };\n\n    e: boolean };\nexport const a = make();\ndeclare function Base(n: number): new () => {\n    a: number };\nexport class C extends Base(1) {}\ndeclare function pick(\n    x: number): (first: string,\n    second: { g: number }) => string |\n    number;\nexport const p = pick(1);\n',
  'copied-lists': 'interface Held {\n    pair: [string,\n        number];\n    either: { a: 1 } |\n        { b: 2 };\n    call: (first: string,\n        second: number) => void;\n    both: { c: 3 } &\n\n        { d: 4 };\n}\ndeclare const held: Held;\nexport const pair = held.pair;\nexport const all = { p: held.pair, e: held.either, c: held.call, b: held.both };\n',
  'nested-values': 'declare function make(): { a: number };\ndeclare function either(): { a: 1 } | { b: 2 };\nexport const o = { p: make(), e: either() };\nexport const q = [make()] as const;\nfunction f() {\n    return { r: either() };\n}\nexport const s = f();\n',
  tuples: 'interface Held { pair: [string, number] }\ndeclare const held: Held;\nexport const pair = held.pair;\ndeclare function make(): [a: number, b?: string];\nexport const made = make();\ndeclare function box<T>(t: T): [T, T];\nexport const boxed = box(1);\nexport const o = { held };\n',
  documented: 'declare function make(n?: number): number;\nexport const o = {\n    /** documented */\n    a: make(),\n    // a line\n    b: make(), // trailing\n    c: make(\n        1,\n    ),\n};\nexport default {\n    d: make() /* last */\n};\nexport const /* before */ e = /* value */ make(); // after\n',
  'trailing-comments': 'declare function make(): number;\nexport const o = {\n    a: make(), /* after a */\n    b: make() /* before the comma */, // after it\n    c: make(), // at the end\n};\nexport const p = { d: make(), /* e next */ e: make() /* last */ };\n',
  methods: 'export class C {\n    a = [make()];\n    get b() {\n        return make();\n    }\n    static c = { d: make };\n    #e = make();\n    private f = make();\n}\ndeclare function make(): { g: (h: number) => void };\nexport function i(j = make(), ...k: number[]) {\n    return { j, k };\n}\n',
  comments: 'declare function Base(n: number): new () => object;\nexport class C extends Base(1) // end\n{\n}\nexport class D extends /* before */ Base(2) {}\nexport default Base(3) /* default */;\nexport const o = { a: Base(4) /* member */, b: Base(5) };\nexport const c = Base(6) /* value */ ;\n',
  'no-semicolons': 'declare function make(): number\nexport const a = make()\nexport const o = {\n\tb: make(),\n}\n',
};

module.exports = () => Object.entries(programs).flatMap(([name, source]) => [one(name, source), one(`${name}-strict`, source, { strict: true })]);
