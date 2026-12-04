import { assert, lang } from "./harness.mjs";

class Probe {}
globalThis.Probe = Probe;
const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));

class Made {
  constructor() {
    throw made;
  }
}
const made = new Error("made");
const Original = globalThis.DOMException;
let L;
const call = (k, ...a) => L.call(k, ...a);
const impl = {
  "app.lookup(u32)": (k) => {
    if (k === 1) return 10;
    call("err:set:KvError", 2, `no ${k}`);
    // Reentrant calls, one that throws, leave this call's error set.
    if (k === 3) {
      assert.equal(call("call:fn(u32)->u32", () => app.lookup(1), 0), 10);
      assert.throws(() => call("call:fn(u32)->u32", () => app.lookup(2), 0), (e) => e.message === "no 2");
    }
    // The error is made when it's thrown: here by a replaced class.
    if (k === 4) globalThis.DOMException = Made;
    return 0;
  },
  "tw:call:fn(u32)->u32": (env, x) => x + env,
  "tw:drop:fn(u32)->u32": () => {},
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));

assert.equal(app.lookup(1), 10);
assert.throws(() => app.lookup(2), (e) => e instanceof DOMException && e.message === "no 2");
assert.throws(() => app.lookup(3), (e) => e instanceof DOMException && e.message === "no 3");
assert.equal(app.lookup(1), 10);
// What making the error throws is thrown in its place.
assert.throws(() => app.lookup(4), (e) => e === made);
globalThis.DOMException = Original;

// A mapping test that throws doesn't match: the error reads as the
// fallback.
const boom = new Error("boom");
const nameThrows = Object.create(DOMException.prototype, {
  name: {
    get() {
      throw boom;
    },
  },
});
const protoThrows = new Proxy(
  {},
  {
    getPrototypeOf() {
      throw boom;
    },
  },
);
assert.equal(call("err:KvError", nameThrows)[0], -1);
assert.equal(call("err:KvError", protoThrows)[0], -1);
// So does an `instanceof` that throws.
assert.equal(call("instanceof:Probe", new Probe()), 1);
assert.equal(call("instanceof:Probe", protoThrows), 0);
console.log("done");
