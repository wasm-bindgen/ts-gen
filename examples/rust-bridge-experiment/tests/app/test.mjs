import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const logged = [];
class Point {
  constructor(x, y) {
    this.x = x;
    this.y = y;
    this.label = "p";
    this.next = null;
  }
  scale(by) {
    return new Point(this.x * by, this.y * by);
  }
  static origin() {
    return new Point(0, 0);
  }
  parse(text) {
    if (text === "") throw new TypeError("empty");
    if (!/^\d+$/.test(text)) throw new Error(`not a number: ${text}`);
    return Number(text);
  }
}
globalThis.Point = Point;
globalThis.host = {
  greet: (name, loud) => (loud ? `HELLO ${name}!` : `hello ${name}`),
  log: (v) => logged.push(v),
  total: (a, b, c, d, e) => a + b + c + Number(d) + e,
};

const b = await import(new URL("./bridge.js", import.meta.url));
const wasm = (name) => new WebAssembly.Module(readFileSync(new URL(name, import.meta.url)));
b.instantiate(wasm("language.wasm"), wasm("bridge.wasm"), {});

const p = new Point(1.5, 2);
p.label = "héllo";
assert.equal(b.describe(p), "HELLO héllo! at 3, next none");
assert.equal(logged.length, 1);
assert.equal(logged[0].label, "HELLO héllo!");

// `total` is 2 ** 40 + 3.5, which crosses as an `f64`.
assert.equal(b.add(2, 3), 8);

assert.equal(b.parse(p, "42"), "ok 42");
assert.equal(b.parse(p, ""), "arm 1: empty");
assert.equal(b.parse(p, "x"), "arm -1: not a number: x");

const [a, c] = [new Point(0, 0), new Point(9, 9)];
p.next = a;
assert.equal(b.util.far(p), a);
a.next = c;
assert.equal(b.util.far(p), c);
// The empty of a `T?` result is `undefined`.
assert.equal(b.util.far(null), undefined);
assert.equal(b.util.far(new Point(0, 0)), undefined);

assert.equal(b.util.shout("abc"), "ABC");
assert.equal(b.util.shout(""), "");
assert.equal(b.util.shout(null), undefined);

assert.throws(() => b.describe({}), TypeError);
assert.equal(b.tableLive(), 0);
assert.ok(b.spillEmpty());
console.log("done");
