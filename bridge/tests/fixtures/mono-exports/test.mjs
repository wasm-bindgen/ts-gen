import { assert, bridge } from "./harness.mjs";

const { instantiate, util } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const called = [];
const impl = {
  "util.id<u32>(T)": (x) => (called.push("u32"), x + 1),
  "util.id<str>(T)": (x) => (called.push("str"), x + "!"),
  "util.pick<f64>(T,T)": (a, b) => (called.push("f64"), Math.max(a, b)),
  "util.pick<bool>(T,T)": (a, b) => (called.push("bool"), a & b),
  "util.digit<Digits>(T)": (x) => (called.push("Digits"), x),
  "util.digit<str>(T)": (x) => (called.push("str"), x),
  // Exported erased: one entry for every `T`.
  "util.either(T)": (x) => x,
};
instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl });

// Each variant dispatches on its arguments, in the bound's order.
assert.equal(util.id(4), 5);
assert.equal(util.id("a"), "a!");
assert.throws(() => util.id(true), TypeError);
assert.equal(util.pick(1.5, 2.5), 2.5);
assert.equal(util.pick(true, false), false);
assert.throws(() => util.pick(1, true), TypeError);
assert.deepEqual(called, ["u32", "str", "f64", "bool"]);
// An enum of literals of more than one kind takes its literals, each by
// `===`, ahead of the string after it.
called.length = 0;
assert.deepEqual(["auto", true, 0, "other"].map((v) => util.digit(v)), ["auto", true, 0, "other"]);
assert.throws(() => util.digit(false), TypeError);
assert.deepEqual(called, ["Digits", "Digits", "Digits", "str"]);
const o = {};
assert.equal(util.either(o), o);

console.log("ok");
