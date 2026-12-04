import { assert } from "./harness.mjs";

class Probe {
  name() {
    if (this.thrown) throw this.thrown;
    return this.next;
  }
  get() {
    if (this.thrown) throw this.thrown;
    return this.next;
  }
}
globalThis.Probe = Probe;
const { instantiate, app, scratchUse } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
let ex;
const call = (k, ...a) => ex["call:" + k](...a);
// Exports with GC positions: a pending error replaces the results, which
// the bridge ignores. `one` is the language's string.
let one;
const impl = {
  "app.find(u32)": (k) => {
    if (k === 1) return one;
    call("err:set:KvError", 2, `no ${k}`);
    return one;
  },
  "app.label(Probe)": (p) => {
    const [st, s] = call("Probe#name()", p);
    if (st !== 0) {
      call("err:set:", call("err:get:"));
      return one;
    }
    return s;
  },
};
ex = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }).exports;
const idle = scratchUse();
const p = new Probe();

// A GC import's forwarder reports its status the same way, with scratch
// restored.
p.next = "abc";
let [st, s] = call("Probe#name()", p);
assert.equal(st, 0);
assert.ok(s !== null);
p.next = 42;
[st, s] = call("Probe#name()", p);
assert.deepEqual([st, s], [2, null]);
assert.ok(call("err:get:") instanceof TypeError);
assert.deepEqual(scratchUse(), idle);
const missing = new DOMException("missing", "NotFoundError");
p.thrown = missing;
assert.deepEqual(call("Probe#get(u32)", p, 1), [1, 0, null]);
assert.deepEqual(call("err:KvError"), [2, "missing"]);
assert.deepEqual(scratchUse(), idle);

p.thrown = null;
p.next = "one";
one = call("Probe#name()", p)[1];
assert.equal(app.find(1), "one");
assert.throws(() => app.find(2), (e) => e instanceof DOMException && e.message === "no 2");
p.thrown = null;
p.next = "x";
assert.equal(app.label(p), "x");
const boom = new Error("boom");
p.thrown = boom;
assert.throws(() => app.label(p), (e) => e === boom);
p.thrown = null;
assert.equal(app.find(1), "one");
assert.deepEqual(scratchUse(), idle);
console.log("done");
