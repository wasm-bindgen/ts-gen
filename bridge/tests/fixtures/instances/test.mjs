import { assert, lang, bridge } from "./harness.mjs";

class Shape {}
let next;
const ret = () => (typeof next === "function" ? next() : next);
Object.assign(globalThis, { Shape, outcome: ret, thing: ret, square: ret, ok: ret, risky: ret });

const { instantiate, take, fail } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(
  instantiate(compile("lang.wasm"), compile("bridge.wasm"), {
    "test:impl": {
      "take(Ok)": () => 7,
      "fail(u32)": (arm) => {
        throw new WebAssembly.Exception(L.ex["tag:Fault"], L.payload(arm, "gone"));
      },
    },
  }),
);
const call = (key, v) => {
  next = v;
  return L.call(key);
};
const shape = (props) => Object.assign(new Shape(), props);

// An interface with an `instance` is told from another by its properties.
const okv = { kind: "ok" };
assert.deepEqual(call("outcome()", okv), [1, okv]);
for (const v of [{ kind: "fail" }, { kind: "fatal", code: 1 }]) {
  assert.deepEqual(call("outcome()", v), [2, v]);
}
for (const v of [{ kind: "fatal" }, { kind: "fatal", code: "1" }, {}, null, "ok"]) {
  L.throwsType(() => call("outcome()", v), /Outcome/);
}

// The test of more properties runs first, a class's ahead of an
// interface's with none, whatever order the arms are written in.
const red = shape({ sides: 4, color: "red" });
const sq = shape({ sides: 4, tagged: true });
const sh = shape({ sides: 3 });
const tagged = { tagged: true, sides: 4, color: "red" };
const plain = { sides: 4 };
assert.deepEqual(call("thing()", red), [4, red, 0]);
assert.deepEqual(call("thing()", sq), [3, sq, 0]);
assert.deepEqual(call("thing()", tagged), [5, tagged, 0]);
assert.deepEqual(call("thing()", sh), [2, sh, 0]);
assert.deepEqual(call("thing()", plain), [1, plain, 0]);
assert.deepEqual(call("thing()", 1.5), [6, null, 1.5]);

// A value of the type is checked by the same test.
assert.equal(call("square()", sq), sq);
assert.equal(call("square()", red), red);
L.throwsType(() => call("square()", sh), /Square/);
L.throwsType(() => call("square()", plain), /Square/);
assert.equal(call("ok()", null), null);
assert.equal(call("ok()", okv), okv);
L.throwsType(() => call("ok()", {}), /Ok/);
assert.equal(take(okv), 7);
assert.throws(() => take({ kind: "fail" }), TypeError);

assert.equal(L.call("instanceof:Shape", sh), 1);
assert.equal(L.call("instanceof:Square", sh), 0);
assert.equal(L.call("instanceof:Square", sq), 1);
assert.equal(L.call("instanceof:Square", plain), 0);
assert.equal(L.call("instanceof:RedSquare", sq), 0);
assert.equal(L.call("instanceof:RedSquare", red), 1);
assert.equal(L.call("instanceof:Ok", okv), 1);
assert.equal(L.call("instanceof:Ok", 5), 0);
assert.equal(L.call("instanceof:Fail", { kind: "fatal", code: 1 }), 1);

// A thrown value picks its arm by the arm's `instance`.
const tag = L.ex["tag:Fault"];
const raise = (thrown) => {
  let caught;
  let message;
  L.balanced(() => {
    try {
      call("risky()", () => {
        throw thrown;
      });
    } catch (e) {
      caught = e;
    }
    assert.ok(caught instanceof WebAssembly.Exception && caught.is(tag), `${caught}`);
    message = L.message(caught, tag);
  });
  return [caught.getArg(tag, 0), message];
};
const coded = (C, props) => Object.assign(new C("m"), props);
assert.deepEqual(raise(new DOMException("m", "AbortError")), [2, "m"]);
assert.deepEqual(raise(new DOMException("m", "DataError")), [-1, "m"]);
assert.deepEqual(raise(coded(RangeError, { coded: true, code: 7 })), [3, "m"]);
assert.deepEqual(raise(coded(RangeError, { code: 7 })), [1, "m"]);
assert.deepEqual(raise({ kind: "soft", message: "m" }), [4, "m"]);
assert.deepEqual(raise(coded(Error, { kind: "hard" })), [5, "m"]);
assert.deepEqual(raise(coded(TypeError, { code: 1 })), [6, "m"]);

// Leaving, `args` are the constructor's; without them it takes the
// message and the properties tested are defined on what it makes.
const left = (arm) => {
  try {
    L.balanced(() => fail(arm));
  } catch (e) {
    return e;
  }
  assert.fail("didn't throw");
};
const own = (e, k) => Object.getOwnPropertyDescriptor(e, k)?.value;
{
  const e = left(2);
  assert.ok(e instanceof DOMException);
  assert.deepEqual([e.name, e.message, e.code], ["AbortError", "gone", 20]);
  assert.equal(Object.hasOwn(e, "name"), false);
}
{
  const e = left(3);
  assert.equal(Object.getPrototypeOf(e), RangeError.prototype);
  assert.deepEqual([e.message, own(e, "coded"), own(e, "code")], ["gone", true, 7]);
}
{
  const e = left(4);
  assert.equal(Object.getPrototypeOf(e), Error.prototype);
  assert.deepEqual([e.message, own(e, "kind")], ["gone", "soft"]);
}
{
  const e = left(5);
  assert.equal(Object.getPrototypeOf(e), RangeError.prototype);
  assert.deepEqual([e.message, own(e, "kind")], ["gone", "hard"]);
}
{
  const e = left(6);
  assert.equal(Object.getPrototypeOf(e), RangeError.prototype);
  assert.equal(e.message, "fixed");
  assert.equal(Object.hasOwn(e, "code"), false);
}

console.log("ok");
