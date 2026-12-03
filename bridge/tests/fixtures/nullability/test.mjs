import { assert, lang } from "./harness.mjs";

class Probe {
  constructor() {
    this.seen = [];
    this.next = undefined;
  }
  get missing() {
    return this.next;
  }
  get loose() {
    return this.next;
  }
  get count() {
    return this.next;
  }
  get held() {
    return this.next;
  }
}
for (const m of ["flags", "pair", "maybe", "boxed", "any", "anyNull", "anyOpt"]) {
  Probe.prototype[m] = function (...args) {
    this.seen.push(args);
    return this.next;
  };
}
globalThis.Probe = Probe;

const { instantiate } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const p = new Probe();
const call = (key, next, ...wire) => {
  p.next = next;
  return L.call(key, p, ...wire);
};
const seen = () => p.seen.pop();

// A `T!` node's absence crosses as null, a `T?` node's as undefined.
call("Probe#flags(bool!,bool?)", undefined, 2, 2);
assert.deepEqual(seen(), [null, undefined]);
call("Probe#flags(bool!,bool?)", undefined, 1, 0);
assert.deepEqual(seen(), [true, false]);
call("Probe#pair((f64!,f64?))", undefined, 0, 0, 0, 0);
assert.deepEqual(seen(), [[null, undefined]]);
call("Probe#pair((f64!,f64?))", undefined, 1, 1.5, 1, 2.5);
assert.deepEqual(seen(), [[1.5, 2.5]]);

// JS → Wasm, a `T!` takes null alone as absence: undefined isn't a `T`.
assert.deepEqual(call("Probe#get:missing()", null), [0, -1]);
L.throwsType(() => call("Probe#get:missing()", undefined), /str!/);
assert.deepEqual(call("Probe#get:count()", null), [0, 0]);
L.throwsType(() => call("Probe#get:count()", undefined), /u32!/);
assert.equal(call("Probe#get:held()", null), null);
L.throwsType(() => call("Probe#get:held()", undefined), /Str!/);
// A `T?` takes both.
assert.deepEqual(call("Probe#get:loose()", null), [0, -1]);
assert.deepEqual(call("Probe#get:loose()", undefined), [0, -1]);

// `str?!`: the outer absence is null and the inner undefined.
assert.deepEqual(call("Probe#maybe(str?!)", null, 1, 0, 0).slice(0, 1), [1]);
assert.deepEqual(call("Probe#maybe(str?!)", undefined, 1, 0, 0), [2, 0, -1]);
call("Probe#maybe(str?!)", undefined, 1, 0, 0);
assert.deepEqual(seen(), [null]);
call("Probe#maybe(str?!)", undefined, 2, 0, -1);
assert.deepEqual(seen(), [undefined]);

// Under `box-none = null`, the box `Str?!` is `Str?`, with a warning: both
// empties enter as ref.null, which leaves as undefined.
assert.equal(call("Probe#boxed(Str?!)", undefined, null), null);
assert.deepEqual(seen(), [undefined]);
assert.equal(call("Probe#boxed(Str?!)", null, undefined), null);
assert.deepEqual(seen(), [undefined]);
assert.equal(call("Probe#boxed(Str?!)", "s", "t"), "s");
assert.deepEqual(seen(), ["t"]);

// `Any` holds both empties, so they cross as they are. At an `Any!` null
// is the absence and undefined still a value, on the same wire.
for (const v of [null, undefined, 0, "s"]) {
  for (const key of ["Probe#any(Any)", "Probe#anyNull(Any!)"]) {
    assert.equal(call(key, v, v), v);
    assert.deepEqual(seen(), [v]);
  }
}
// An `Any?` takes both as its absence, and writes undefined.
for (const v of [null, undefined]) {
  assert.equal(call("Probe#anyOpt(Any?)", v, v), null);
  assert.deepEqual(seen(), [undefined]);
}
assert.equal(call("Probe#anyOpt(Any?)", 0, "s"), 0);
assert.deepEqual(seen(), ["s"]);

// Unboxed as `str?`, undefined is absent.
assert.deepEqual(L.call("unbox:str?", undefined), [0, -1]);
L.throwsType(() => L.call("unbox:str?", 5), /str/);

console.log("ok");
