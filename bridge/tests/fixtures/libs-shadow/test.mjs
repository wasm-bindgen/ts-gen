import { assert, lang, bridge } from "./harness.mjs";

// The IR and its std lib each declare a `Kind` and a `List`. A member reads
// the one its own IR declares: `Date#kind(Kind)` std's `Kind` and
// `Event#kind(Kind)` the IR's, `List.of(f64)` std's `List`, which is
// `Array`, and `List.one()` the IR's, which isn't.
class Event {}
class List {
  static one() {
    return this.next;
  }
}
Object.assign(globalThis, { Event, List });
for (const c of [Event, Date]) {
  c.prototype.kind = function (k) {
    this.seen = k;
    return this.next;
  };
}

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const d = new Date(0);
d.next = "b";
assert.equal(L.call("Date#kind(Kind)", d, 1), 2);
assert.equal(d.seen, "a");
d.next = "x";
L.throwsType(() => L.call("Date#kind(Kind)", d, 1), /Kind/);
assert.throws(() => L.call("Date#kind(Kind)", d, 3));
const e = new Event();
e.next = "z";
assert.equal(L.call("Event#kind(Kind)", e, 2), 3);
assert.equal(e.seen, "y");
e.next = "a";
L.throwsType(() => L.call("Event#kind(Kind)", e, 1), /Kind/);

assert.deepEqual(L.call("List.of(f64)", 5), [5]);
List.next = new List();
assert.equal(L.call("List.one()"), List.next);
List.next = [5];
L.throwsType(() => L.call("List.one()"), /List/);
console.log("done");
