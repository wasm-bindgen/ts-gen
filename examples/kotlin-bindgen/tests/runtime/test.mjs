// Calls the probe's Kotlin exports through the bridge: a spilled tuple
// result, an error set through set:ProbeError, a future that rejects
// through reject<ProbeError>, `undefined` read as none, either empty
// passed as an `Any`, a `str?!` read and written, the box helpers,
// a box's none, ref.null, written as each node's default, a suspend lambda
// as a callback's and a parameter's future, arrays copied each way, a
// hinted view written into, a spread parameter as a vararg, host type
// arguments kept typed, a future whose value is no `T`, a cancelled
// future awaited to its rejection, an enum's function arm that returns a
// future called each way, a function read under a `?!`, and a Kotlin
// lambda given where no parameter takes it: as an arm of an enum's box,
// in a callback's result, in an `Arr` and as the value an export's future
// resolves with.
// Prints one line per call.
import { readFileSync } from 'node:fs';
const seen = [];
const pairs = [];
const tailed = [];
globalThis.Shelf = class {
  constructor(...items) { this.items = items; }
  first() { return this.items[0]; }
};
globalThis.random = (buf) => { buf.fill(7); };
// (module (import "env" "answer" (func (result i32))) (func (export "run") (result i32) call 0))
const answering = new WebAssembly.Module(Uint8Array.from([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f,
  0x02, 0x0e, 0x01, 0x03, 0x65, 0x6e, 0x76, 0x06, 0x61, 0x6e, 0x73, 0x77, 0x65, 0x72, 0x00, 0x00,
  0x03, 0x02, 0x01, 0x00, 0x07, 0x07, 0x01, 0x03, 0x72, 0x75, 0x6e, 0x00, 0x01,
  0x0a, 0x06, 0x01, 0x04, 0x00, 0x10, 0x00, 0x0b,
]));
globalThis.ext = {
  shelf: () => new Shelf('word'),
  stock: async (item) => new Shelf(item),
  size: (s) => s.items.length,
  none: () => undefined, seen: (v) => seen.push(v), seenNull: (v) => seen.push(v),
  pair: (v) => [null, undefined, 'y'][pairs.push(v) - 1],
  later: async (f, x) => (await f(x)) + 1,
  settle: async (p) => (await p) + '!',
  bytes: (v) => v.map((b) => b + 1),
  words: (xs) => xs.map((x) => x.toUpperCase()),
  join: (sep, ...parts) => parts.join(sep),
  pick: (x) => x,
  soon: (f) => { setTimeout(f, 1); },
  listen: (l, x) => (typeof l === 'function' ? l(x) : l + x),
  attempt: async (f) => await f(),
  wrong: async () => 7,
  wrongBusy: async () => 7,
  hang: (signal) => new Promise((_, reject) => signal.addEventListener('abort', () => reject(new RangeError('stopped')))),
  imports: () => ({}),
  instantiate: (env) => String(new WebAssembly.Instance(answering, { env }).exports.run()),
  ask: (f, x) => { const r = f(x); return typeof r === 'function' ? String(r(20)) : r; },
  each: (fs, x) => fs.map((f) => f(x, 'b')).join(','),
  tail: async (handler, event) => { const p = handler(event); await p; return String(p instanceof Promise); },
  tailHandler: (awaits) => (event) => {
    if (!awaits) return void tailed.push(event);
    return new Promise((done) => setTimeout(() => { tailed.push(event); done(); }, 1));
  },
  tailed: () => tailed.join(''),
  ontouchstart: (n) => [(event) => event + '!', null, undefined][n],
};
import { importObject } from './probe.import-object.mjs';
import { instantiate, probe, spillEmpty, Counter } from './bridge.js';

const load = (f) => new WebAssembly.Module(readFileSync(new URL(f, import.meta.url)));
instantiate(load('./probe.wasm'), load('./bridge.wasm'), importObject).exports._start();

const show = (e) => `${e.constructor.name}: ${e.message}`;
const lines = [];
for (const [label, f] of [
  ['split(7)', () => probe.split(7)],
  ['split(8)', () => probe.split(8)],
  ['check(3)', () => probe.check(3)],
  ['check(0)', () => probe.check(0)],
  ['check(1)', () => probe.check(1)],
]) {
  try {
    lines.push(`${label} = ${JSON.stringify(f())}`);
  } catch (e) {
    lines.push(`${label} threw ${show(e)}`);
  }
}
for (const ok of [true, false]) {
  try {
    lines.push(`settle(${ok}) = ${await probe.settle(ok)}`);
  } catch (e) {
    lines.push(`settle(${ok}) rejected ${show(e)}`);
  }
}
lines.push(`absent: ${[undefined, null, "x"].map((v) => probe.absent(v)).join(",")}`);
lines.push(`any nones: ${[undefined, null, 1].map((v) => probe.anyNone(v)).join(",")}`);
lines.push(`pairs: ${probe.pairs()} ${pairs.map(String).join(",")}`);
lines.push(`imported: ${probe.imported()}`);
const c = probe.counter();
lines.push(`counter: ${c instanceof Counter} ${probe.count(c)}`);
lines.push(`modes: ${JSON.stringify([probe.mode(0), probe.mode(5)])} ${probe.modeOf("off")} ${probe.modeOf(9)}`);
lines.push(`digits: ${JSON.stringify([1, 2, 3, 4].map((n) => probe.digits(n)))} ${["auto", true, 0, -1].map((v) => probe.digitsOf(v)).join(",")}`);
const add = probe.adder();
lines.push(`adder: ${typeof add} ${add(41)} ${probe.callBoxed(add, 1)}`);
probe.writeNones();
lines.push(`box nones: ${String(probe.none())} ${seen.map(String).join(",")}`);
lines.push(`async callback: ${await probe.asyncCallback(7)}`);
lines.push(`made: ${await probe.made()}`);
lines.push(`bytes: ${probe.bytes()}`);
lines.push(`hinted: ${probe.hinted()}`);
lines.push(`words: ${probe.words()}`);
lines.push(`join: ${probe.join()}`);
lines.push(`callback: ${await probe.soon()}`);
lines.push(`listen: ${probe.listen()}`);
lines.push(`attempt: ${await probe.attempt()}`);
lines.push(`generic: ${await probe.generic()}`);
lines.push(`mistaken: ${await probe.mistaken()}`);
lines.push(`cancelled: ${await probe.cancelled()}`);
lines.push(`imports: ${probe.imports()}`);
lines.push(`reply: ${probe.reply()}`);
lines.push(`boxed callbacks: ${probe.boxedCallbacks()}`);
lines.push(`resolved callback: ${(await probe.resolvedCallback())(4)}`);
lines.push(`tail: ${await probe.tail()}`);
lines.push(`touch: ${probe.touch()}`);
lines.push(`enum statics: ${probe.Hue.pick(1)} ${probe.Tint.pick(1)}`);
lines.push(`spill empty: ${spillEmpty()}`);
process.stdout.write(lines.join('\n') + '\n');
