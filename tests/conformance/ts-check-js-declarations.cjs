'use strict';

// Declaration files of JavaScript sources.
const one = (name, source, options, extra = []) => ({ name: `jsd-${name}`, files: [['file:///main.js', source], ...extra], options: { allowJs: true, declaration: true, ...options } });

const dependency = ['file:///dep.js', 'export class Base {}\nexport const value = 1;\nexport default function make() {}\n/** @typedef {{ x: number }} Point */\n'];
const common = ['file:///lib.js', 'module.exports = { a: 1, b: function () {} };\n'];

const programs = {
  'variables': 'export const a = 1;\nexport let b = "x";\nexport var c = [1, 2];\nconst d = { e: 1 };\nexport { d };\n/** @type {string | null} */\nexport let f = null;\nconst hidden = 2;\nexport const g = hidden;\n',
  'functions': '/**\n * Adds.\n * @param {number} a\n * @param {number} [b]\n * @returns {number}\n */\nexport function add(a, b) { return a + b; }\nexport const arrow = (x) => x;\nexport default function () {}\nfunction local() { return "s"; }\nexport { local as renamed };\n/** @template T @param {T} t @returns {T[]} */\nexport function box(t) { return [t]; }\n',
  'classes': 'export class A {\n  /** @type {number} */\n  x = 1;\n  static y = "s";\n  #z = 1;\n  constructor(v) { this.v = v; }\n  get g() { return 1; }\n  set g(v) {}\n  m(/** @type {string} */ s) { return s; }\n  static n() {}\n}\nclass B extends A {}\nexport default B;\n/** @implements {I} */\nexport class C { i() {} }\n/** @typedef {{ i(): void }} I */\n',
  'typedefs': '/** @typedef {{ a: number, b?: string }} Options */\n/** @typedef {Options | null} Maybe */\n/**\n * A callback.\n * @callback Done\n * @param {Options} o\n * @returns {void}\n */\n/** @template T @typedef {T[]} List */\n/** @param {Done} d */\nexport function run(d) {}\n',
  'namespaces': 'export function f() {}\nf.a = 1;\nf.b = function () { return 2; };\nexport const o = {};\no.p = "p";\nfunction g() {}\ng.inner = class {};\nexport { g };\n',
  'commonjs-object': 'const a = 1;\nfunction b() {}\nclass C {}\nmodule.exports = { a, b, C, d: "x" };\n',
  'commonjs-names': 'exports.a = 1;\nexports.b = function () {};\nexports.c = class {};\nmodule.exports.d = [1];\n',
  'commonjs-class': 'class A { constructor() { this.p = 1; } }\nmodule.exports = A;\nmodule.exports.extra = 2;\n',
  'commonjs-function': 'module.exports = function make(/** @type {number} */ n) { return n; };\n',
  'commonjs-value': 'module.exports = 42;\n',
  'commonjs-require': 'const lib = require("./lib");\nconst { a } = require("./lib");\nmodule.exports = { lib, a, c: a };\n',
  'imports': 'import make, { Base, value } from "./dep";\nimport * as all from "./dep";\nexport class D extends Base {}\nexport { make, value, all };\nexport * from "./dep";\nexport * as ns from "./dep";\nexport { Base as Other } from "./dep";\n/** @type {import("./dep").Point} */\nexport const p = { x: 1 };\n/** @typedef {import("./dep").Point} Point */\n',
  'enums': '/** @enum {number} */\nexport const E = { A: 1, B: 2 };\n/** @param {E} e */\nexport function f(e) {}\n',
  'script': 'var a = 1;\nfunction b() {}\nclass C {}\n/** @typedef {number} T */\n',
  'this-properties': 'export function Point(x) { this.x = x; }\nPoint.prototype.len = function () { return this.x; };\nexport class S { constructor() { /** @type {number | undefined} */ this.y = undefined; this.z = [this]; } }\n',
  'defaults': 'export default { a: 1, b: "2" };\n',
  'default-name': 'const x = { y: 1 };\nexport default x;\n',
};

module.exports = () => {
  const cases = [];
  for (const [name, source] of Object.entries(programs)) {
    const extra = source.includes('"./dep"') ? [dependency] : source.includes('"./lib"') ? [common] : [];
    cases.push(one(name, source, {}, extra));
    cases.push(one(`${name}-strict`, source, { strict: true, target: 99, module: 99 }, extra));
    cases.push(one(`${name}-map`, source, { declarationMap: true, module: 1 }, extra));
  }
  return cases;
};
