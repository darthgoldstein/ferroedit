// JavaScript as Monaco's javascript defaults check it (allowJs), and with checkJs.
const defaults = { allowJs: true };
const one = (name, source, options = defaults, file = 'main.js') => ({ name: `js-${name}`, options, files: [[`file:///${file}`, source]] });
const checked = { ...defaults, checkJs: true, strict: true };

module.exports = () => [
  one('plain', `
const greeting = 'hi';
let count = 1, list = [];
list.push(count);
function add(a, b) { return a + b; }
const sum = add(1, 2);
class Point {
  constructor(x, y) { this.x = x; this.y = y; }
  length() { return Math.sqrt(this.x * this.x + this.y * this.y); }
}
const p = new Point(1, 2);
p.length();
p.x.toFixed();
const obj = { a: 1, b: { c: greeting } };
obj.b.c.toUpperCase();
`),
  one('jsdoc-types', `
/**
 * @param {string} name the name
 * @param {number} [times] how often
 * @returns {string[]}
 */
function repeat(name, times) { return Array(times ?? 1).fill(name); }
repeat('a', 2).length;
/** @type {Map<string, number>} */
const ages = new Map();
ages.set('a', 1).get('a');
/** @type {(n: number) => boolean} */
const positive = n => n > 0;
/**
 * @typedef {Object} User
 * @property {string} id
 * @property {number=} age
 */
/** @param {User} user */
function show(user) { return user.id + user.age; }
/** @callback Visitor
 * @param {User} u
 * @return {void}
 */
/** @type {Visitor} */
const visit = u => { u.id; };
/** @template T
 * @param {T} x
 * @returns {T} */
const identity = x => x;
identity(1).toFixed();
const cast = /** @type {HTMLInputElement} */ (document.getElementById('i'));
cast.value;
`, checked),
  one('commonjs', `
const fs = require('fs');
module.exports.helper = function (x) { return x * 2; };
exports.value = 3;
module.exports.helper(exports.value);
`),
  one('expando', `
function Widget(name) { this.name = name; }
Widget.prototype.greet = function () { return 'hi ' + this.name; };
Widget.create = () => new Widget('w');
const w = Widget.create();
w.greet().toUpperCase();
const ns = ns || {};
ns.items = [];
ns.items.push(1);
`),
  one('classes', `
class Base {
  /** @type {string[]} */
  items = [];
  #secret = 1;
  /** @protected */
  hidden() { return this.#secret; }
}
class Derived extends Base {
  constructor() { super(); this.extra = 'e'; }
  show() { return this.items.join(this.extra) + this.hidden(); }
}
new Derived().show();
`, checked),
  one('this-and-narrowing', `
const counter = {
  n: 0,
  inc() { this.n++; return this; },
};
counter.inc().inc().n;
function f(x) {
  if (typeof x === 'string') return x.length;
  return x;
}
/** @param {string | number | null} v */
function g(v) {
  if (v === null) return 0;
  return typeof v === 'string' ? v.length : v.toFixed();
}
`, checked),
  one('jsdoc-classes', `
/**
 * @template T
 */
class Stack {
  constructor() {
    /** @type {T[]} */
    this.items = [];
  }
  /** @param {T} item */
  push(item) { this.items.push(item); return this; }
  /** @returns {T | undefined} */
  pop() { return this.items.pop(); }
}
/** @type {Stack<number>} */
const s = new Stack();
s.push(1).push('2').pop();
/** @enum {number} */
const Color = { Red: 1, Green: 2, Blue: 'x' };
Color.Red.toFixed();
/** @class */
function Legacy() { this.id = 0; }
Legacy.prototype.bump = function () { this.id++; };
new Legacy().bump();
/**
 * @constructor
 * @param {string} label
 */
function Tag(label) { this.label = label; }
Tag.prototype = {
  /** @this {Tag} */
  show() { return this.label.toUpperCase(); },
};
new Tag('a').show();
/** @extends {Array<string>} */
class Names extends Array {}
new Names().join();
`, checked),
  one('commonjs-exports', `
const path = require('path');
const { join } = require('path');
const config = {
  name: 'app',
  /** @type {string[]} */
  plugins: [],
};
module.exports = config;
module.exports.extra = join('a', 'b');
config.plugins.push(path.resolve('.'));
`, checked),
  one('patterns', `
(function (root) {
  root.lib = { version: '1.0' };
})(this);
var app = window.app || {};
app.start = function (opts) {
  opts = opts || {};
  return opts.port || 80;
};
app.start({ port: 1 }).toFixed();
const state = {};
Object.defineProperty(state, 'ready', { value: true });
state.ready;
document.getElementById('x')?.addEventListener('click', (e) => e.preventDefault());
const list = [1, 2, 3].map(n => n * 2).filter(Boolean);
list.forEach(function (n) { console.log(n, this); });
async function load() {
  const res = await fetch('/data');
  const data = await res.json();
  return data.items.length;
}
load().then(n => n.toFixed(2));
function sum() { let t = 0; for (const a of arguments) t += a; return t; }
sum(1, 2, 3);
let later;
later = 5;
later = 'now';
later.toUpperCase();
`, checked),
  one('unchecked-patterns', `
function Queue() { this.jobs = []; this.running = null; }
Queue.prototype.add = function (job) { this.jobs.push(job); this.run(); };
Queue.prototype.run = function () { if (!this.running) this.running = this.jobs.shift(); };
const q = new Queue();
q.add(() => 1);
q.jobs.length;
exports.Queue = Queue;
let cache;
function get(key) { cache = cache || {}; return cache[key]; }
get('a');
`),
];
