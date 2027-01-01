'use strict';

// Declaration files of JavaScript sources.
const one = (name, source, options, extra = []) => ({ name: `jsd-${name}`, files: [['file:///main.js', source], ...extra], options: { allowJs: true, declaration: true, ...options } });

const dependency = ['file:///dep.js', 'export class Base {}\nexport const value = 1;\nexport default function make() {}\n/** @typedef {{ x: number }} Point */\n'];
const common = ['file:///lib.js', 'module.exports = { a: 1, b: function () {} };\n'];

// What a declaration file cannot name, which is an error.
const hidden = ['file:///hid.js', 'class Hidden {}\nexports.make = () => new Hidden();\nconst key = Symbol();\nexports.keyed = () => ({ [key]: 1 });\nexports.Base = function () { return class { /** @private */ x = 1; }; };\n'];

const errors = {
  'private-class': 'const { make } = require("./hid");\nexport const h = make();\n',
  'unique-symbol': 'const { keyed } = require("./hid");\nexport const k = keyed();\n',
  'private-member': 'const { Base } = require("./hid");\nexport class A extends Base() {}\n',
  'local-unique': 'export function f() { const s = Symbol(); return { [s]: 1 }; }\n',
  'this-object': 'export const o = { self() { return this; }, n: { m() { return this; } } };\n',
  'recursive': 'export function f() { return f; }\nconst a = { b: null };\na.b = a;\nexport { a };\n',
};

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
  'extends-import': 'import { Base } from "./dep";\nimport * as ns from "./dep";\nexport class A extends Base { a() { return new Base(); } }\nexport class B extends ns.Base {}\n',
  'extends-expression': 'function mixin() { return class { m() {} }; }\nexport class A extends mixin() {}\n',
  'statics': 'export class A {}\nA.count = 0;\nA.make = function () { return new A(); };\nexport class B { static x = 1; static y() {} }\n',
  'default-class': 'export default class Foo {\n  /** @param {Foo} [other] */\n  constructor(other) { this.other = other; }\n}\n',
  'default-anonymous-class': 'export default class { m() {} }\n',
  'default-arrow': 'export default (a) => a;\n',
  'async': 'export async function f() { return 1; }\nexport function* g() { yield "a"; }\nexport class C { async m() {} *n() {} }\n',
  'accessors': 'export class A {\n  get only() { return 1; }\n  /** @param {string} v */\n  set write(v) {}\n  /** @private */\n  hidden = 1;\n  /** @protected */\n  half() {}\n  /** @readonly */\n  fixed = "f";\n  /** @private */\n  secret(a) {}\n}\n',
  'parameters': '/**\n * @param {...number} rest\n */\nexport function sum(...rest) { return 0; }\n/** @param {string=} s */\nexport function opt(s) {}\nexport function destructure({ a, b }, [c]) {}\nexport function defaults(x = 1, y = "s") {}\n',
  'overload': '/**\n * @overload\n * @param {string} a\n * @returns {string}\n */\n/**\n * @overload\n * @param {number} a\n * @returns {number}\n */\n/** @param {any} a */\nexport function id(a) { return a; }\n',
  'reexport-require': 'exports.lib = require("./lib");\nexports.a = require("./lib").a;\n',
  'export-names': 'const x = 1;\nfunction f() {}\nexport { x, x as y, f as default };\nexport { x as "a b" };\n',
  'keyword-names': 'const a = 1;\nexport { a as class };\nconst b = 2;\nexport { b as null };\n',
  'exports-default': 'exports.default = 1;\nexports.other = function () {};\n',
  'object-members': 'export const o = { f() {}, g: { h: 1 }, i: (x) => x, get j() { return 1; } };\n',
  'generic-class': '/** @template T */\nexport class Box {\n  /** @param {T} value */\n  constructor(value) { /** @type {T} */ this.value = value; }\n  /** @returns {T} */\n  get() { return this.value; }\n}\n/** @extends {Box<string>} */\nexport class Named extends Box {}\n',
  'typedef-properties': '/**\n * A point.\n * @typedef {Object} Point\n * @property {number} x The x.\n * @property {number} [y]\n */\n/** @returns {Point} */\nexport function origin() { return { x: 0 }; }\n',
  'typed-function': '/** @type {(a: string) => number} */\nexport const f = (a) => a.length;\n/** @type {number[]} */\nexport let list = [];\n',
  'symbol-members': 'export class A { [Symbol.iterator]() { return [][Symbol.iterator](); } }\nexport const s = Symbol();\n',
  'comments': '// leading\n/** Doc of a. */\nexport const a = 1; // trailing\nexport class C {\n  /** Doc of m. */\n  m() {}\n}\n/** Detached. */\n\n/** Doc of f. */\nexport function f() {}\n',
  'module-exports-object-functions': 'module.exports = {\n  /** Adds. */\n  add(a, b) { return a + b; },\n  sub: function (a) { return a; },\n  nested: { x: 1 },\n};\n',
  'commonjs-typedef': '/** @typedef {{ n: string }} Options */\nclass Server {\n  /** @param {Options} o */\n  constructor(o) { this.o = o; }\n}\nmodule.exports = Server;\n',
  'export-equals-object-class': 'class A {}\nclass B {}\nmodule.exports = { A, B, make() { return new A(); } };\n',
  'export-equals-function-statics': 'function f() {}\nf.x = 1;\nf.g = function () {};\nmodule.exports = f;\n',
  'export-equals-instance': 'class A { constructor() { this.x = 1; } }\nmodule.exports = new A();\n',
  'exports-assigned-twice': 'exports.a = 1;\nexports.a = "two";\n',
  'exports-void': 'exports.a = exports.b = void 0;\nexports.a = 1;\nexports.b = function () {};\n',
  'define-property': 'Object.defineProperty(exports, "x", { value: 1 });\nObject.defineProperty(module.exports, "y", { get() { return "y"; } });\n',
  'require-member': 'const b = require("./dep").Base;\nexport class C extends b {}\n',
  'import-type-tags': '/** @import { Point } from "./dep" */\n/** @param {Point} p */\nexport function use(p) { return p; }\n',
  'typeof-import': '/** @type {typeof import("./dep")} */\nexport let mod;\n/** @type {typeof import("./dep").value} */\nexport let v = 1;\n',
  'inferred-import': 'import { Base } from "./dep";\nexport function make() { return new Base(); }\nexport const list = [new Base()];\n',
  'this-assign-method': 'export class A {\n  init() { this.late = 1; }\n  /** @param {string} n */\n  set(n) { this.name = n; }\n}\n',
  'constructor-function': '/** @constructor */\nfunction Old(a) { this.a = a; }\nOld.prototype = { b: function () {}, c: 1 };\nexport { Old };\n',
  'prototype-methods': 'export function Q() { this.items = []; }\nQ.prototype.push = function (x) { this.items.push(x); return this; };\nQ.prototype.size = 0;\n',
  'nested-namespaces': 'export const ns = {};\nns.inner = {};\nns.inner.value = 1;\n',
  'iife': 'export const counter = (function () { let n = 0; return { next: () => ++n }; })();\n',
  'literal-types': 'export const a = -1;\nexport const b = true;\nexport const c = null;\nexport const d = undefined;\nexport const e = 1n;\nexport const f = `t`;\nexport let g;\n',
  'union-returns': 'export function f(x) { if (x) return "a"; return 1; }\n/** @param {number | null} n */\nexport function g(n) { return n; }\n',
  'satisfies': 'export const a = /** @satisfies {{ x: number }} */ ({ x: 1 });\nexport const b = /** @type {const} */ ({ y: [1, 2] });\n',
  'template-constraints': '/**\n * @template {string} K\n * @template [V=number]\n * @param {K} k\n * @param {V} [v]\n * @returns {Record<K, V>}\n */\nexport function rec(k, v) { return /** @type {any} */ ({}); }\n',
  'type-predicates': '/** @param {unknown} x @returns {x is string} */\nexport function isString(x) { return typeof x === "string"; }\n/** @param {unknown} x @returns {asserts x} */\nexport function ok(x) {}\n',
  'this-types': '/** @this {{ n: number }} */\nexport function n() { return this.n; }\nexport class F { self() { return this; } }\n',
  'implements-interface': '/** @typedef {{ a(): void }} HasA */\n/** @implements {HasA} */\nclass X { a() {} }\nexport const x = new X();\n',
  'default-function-named': 'export default function named(a) { return a; }\nnamed.tag = "t";\n',
  'default-expression': 'export default 1 + 2;\n',
  'default-new': 'class A {}\nexport default new A();\n',
  'module-marker': 'const a = 1;\nexport {};\n',
  'local-references': 'class Hidden {}\nconst made = () => new Hidden();\nexport function get() { return made(); }\n',
};

module.exports = () => {
  const cases = [];
  for (const [name, source] of Object.entries(programs)) {
    const extra = source.includes('"./dep"') ? [dependency] : source.includes('"./lib"') ? [common] : [];
    cases.push(one(name, source, {}, extra));
    cases.push(one(`${name}-strict`, source, { strict: true, target: 99, module: 99 }, extra));
    cases.push(one(`${name}-map`, source, { declarationMap: true, module: 1 }, extra));
  }
  for (const [name, source] of Object.entries(errors)) {
    const extra = source.includes('"./hid"') ? [hidden] : [];
    cases.push(one(name, source, {}, extra));
    cases.push(one(`${name}-strict`, source, { strict: true, target: 99, module: 99 }, extra));
  }
  // Written to another folder, alone, and as one file.
  for (const name of ['classes', 'imports', 'commonjs-object', 'commonjs-require', 'typedefs', 'script', 'extends-import', 'commonjs-class', 'default-name', 'jsdoc-enum']) {
    const source = programs[name] ?? programs.enums;
    const extra = source.includes('"./dep"') ? [dependency] : source.includes('"./lib"') ? [common] : [];
    cases.push(one(`${name}-outdir`, source, { outDir: 'out', declarationMap: true }, extra));
    cases.push(one(`${name}-only`, source, { emitDeclarationOnly: true, checkJs: true }, extra));
    cases.push(one(`${name}-outfile`, source, { outFile: 'all.js', module: 2 }, extra));
  }
  return cases;
};
