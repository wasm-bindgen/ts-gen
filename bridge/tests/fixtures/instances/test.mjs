import { assert, lang, bridge } from "./harness.mjs";

class Shape {}
class MadeError extends Error {
  constructor(...args) {
    super(args[0]);
    this.args = args;
  }
}
let next;
const ret = () => (typeof next === "function" ? next() : next);
Object.assign(globalThis, { Shape, MadeError, outcome: ret, thing: ret, either: ret, sized: ret, cube: ret, square: ret, ok: ret, tagged: ret, message: ret, kinds: ret, placed: ret, lost: ret, risky: ret });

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

// Arms are tested as written: the test of more properties first, and a
// class's ahead of an interface's with none.
const red = shape({ sides: 4, color: "red" });
const sq = shape({ sides: 4, tagged: true });
const sh = shape({ sides: 3 });
const tagged = { tagged: true, sides: 4, color: "red" };
const plain = { sides: 4 };
assert.deepEqual(call("thing()", red), [1, red, 0]);
assert.deepEqual(call("thing()", sq), [2, sq, 0]);
assert.deepEqual(call("thing()", tagged), [4, tagged, 0]);
assert.deepEqual(call("thing()", sh), [3, sh, 0]);
assert.deepEqual(call("thing()", plain), [6, plain, 0]);
assert.deepEqual(call("thing()", 1.5), [7, null, 1.5]);

// An interface that extends a class is told from it by a property it
// adds, which is there whatever it holds and wherever it's declared.
const cube = shape({ volume: 8 });
class Block extends Shape {
  get volume() {
    return 1;
  }
}
const block = new Block();
const hollow = shape({ volume: undefined });
const box = shape({ volume: 8, lid: false, color: "red" });
for (const v of [cube, block, hollow, shape({ volume: 8, lid: true }), { volume: 2 }]) {
  assert.deepEqual(call("sized()", v), [2, v]);
}
assert.deepEqual(call("sized()", box), [1, box]);
assert.deepEqual(call("sized()", sh), [3, sh]);
for (const v of [{}, null, 8, "volume"]) {
  L.throwsType(() => call("sized()", v), /Sized/);
}
// A value of the type is checked by the same test: the class's own
// instance is none.
assert.equal(call("cube()", cube), cube);
L.throwsType(() => call("cube()", sh), /Cube/);
L.throwsType(() => call("cube()", 8), /Cube/);
assert.equal(L.call("instanceof:Cube", block), 1);
assert.equal(L.call("instanceof:Cube", sh), 0);
assert.equal(L.call("instanceof:Cube", 8), 0);

// One that adds none has no test, and is any object: its class's arm,
// tested first, takes each of its values.
const solid = shape({ sides: 6 });
assert.deepEqual(call("either()", solid), [1, solid]);
assert.deepEqual(call("either()", {}), [2, {}]);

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

// A class with no value checks as an interface (§8), so a test it heads
// reads its properties of any object. Its arm never matches.
const ta = { tag: "a" };
assert.equal(call("tagged()", ta), ta);
L.throwsType(() => call("tagged()", { tag: "b" }), /TaggedAbsent/);
L.throwsType(() => call("tagged()", null), /TaggedAbsent/);
assert.deepEqual(call("thing()", ta), [6, ta, 0]);
assert.equal(L.call("instanceof:TaggedAbsent", ta), 0);

// An arm's own test asks a property to be of a kind: with the role both
// interfaces take, a message whose `content` is an array is the arm's,
// and any other is left to the arm after it.
const listed = { role: "user", content: [{ text: "hi" }] };
const easy = { role: "user", content: "hi" };
assert.deepEqual(call("message()", listed), [1, listed]);
assert.deepEqual(call("message()", easy), [2, easy]);
for (const content of [[], new Array(2), Object.assign([1], { extra: true })]) {
  const v = { role: "system", content };
  assert.deepEqual(call("message()", v), [1, v]);
}
// Not an array: another kind, an array-like, `null`, `undefined`, or
// no property at all.
const typed = new Uint8Array(2);
for (const content of ["", 1, true, null, undefined, {}, typed, { length: 0 }, new Set([1])]) {
  const v = { role: "user", content };
  assert.deepEqual(call("message()", v), [2, v]);
}
const bare = { role: "system" };
assert.deepEqual(call("message()", bare), [2, bare]);
// A role the first interface doesn't take is the second's, whatever
// the content, and one neither takes is no arm's.
const reply = { role: "assistant", content: [] };
assert.deepEqual(call("message()", reply), [2, reply]);
L.throwsType(() => call("message()", { role: "tool", content: [] }), /Message/);
// The property is read of an object alone, so a primitive is no arm's
// and nothing is read of it.
for (const v of ["user", 1, null, undefined, true]) {
  L.throwsType(() => call("message()", v), /Message/);
}
// It is read where it's inherited or a getter's, once the literal
// before it passes.
let reads = 0;
class Inherited {
  get content() {
    reads++;
    return [];
  }
}
const inherited = Object.assign(new Inherited(), { role: "user" });
assert.deepEqual(call("message()", inherited), [1, inherited]);
assert.equal(reads, 1);
assert.deepEqual(call("message()", Object.assign(new Inherited(), { role: "assistant" })).length, 2);
assert.equal(reads, 1);
// A read that throws throws from the conversion, as a literal's does.
const thrower = {
  role: "user",
  get content() {
    throw new RangeError("unreadable");
  },
};
assert.throws(() => call("message()", thrower), RangeError);

// Each kind is the test an arm of it runs.
const of = (p) => ({ p });
const big = of(1n);
const kinds = [
  [1, of("")],
  [1, of("text")],
  [2, of(0)],
  [2, of(NaN)],
  [2, of(-1.5)],
  [3, of(false)],
  [4, big],
  [5, of([])],
  [5, of([1, "a"])],
  [6, of(new Shape())],
  [6, of(shape({ sides: 4 }))],
  // A JS global is a class as the head of a test is.
  [8, of(new RangeError("r"))],
  // A class with no value at runtime is no kind's arm.
  [9, of({})],
  [9, of(null)],
  [9, of(undefined)],
  [9, {}],
  // The primitive, not its wrapper object, nor a symbol.
  [9, of(new String("text"))],
  [9, of(new Number(1))],
  [9, of(Symbol("s"))],
  [9, of(() => 1)],
  [9, of(new TypeError("t"))],
];
for (const [arm, v] of kinds) {
  assert.deepEqual(call("kinds()", v), [arm, v], `${arm}: ${String(v.p)}`);
}

// A value of a type whose test asks for a kind is checked by it. A
// class with no value takes any object there, as the head of a test
// does.
const placed = { at: new Shape(), list: [] };
assert.equal(call("placed()", placed), placed);
for (const v of [{ at: {}, list: [] }, { at: new Shape(), list: "x" }, { at: new Shape() }, {}, null, 1]) {
  L.throwsType(() => call("placed()", v), /Placed/);
}
const lost = { at: {} };
assert.equal(call("lost()", lost), lost);
for (const v of [{ at: 1 }, { at: null }, {}, null]) {
  L.throwsType(() => call("lost()", v), /Lost/);
}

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
assert.deepEqual(raise(coded(Error, { kind: "only" })), [5, "m"]);
assert.deepEqual(raise(coded(TypeError, { code: 1 })), [6, "m"]);
// A kind is tested as a literal is, and a read that throws is no match.
assert.deepEqual(raise(coded(Error, { detail: ["a"] })), [8, "m"]);
assert.deepEqual(raise(coded(Error, { detail: "a" })), [-1, "m"]);
const unreadable = coded(Error, {});
Object.defineProperty(unreadable, "detail", {
  get() {
    throw new RangeError("unreadable");
  },
});
assert.deepEqual(raise(unreadable), [-1, "m"]);

// Leaving, an arm is `new <its new>(<its args>)`, `Error` and the message
// where it states neither: what its `instance` tests isn't read.
const left = (arm) => {
  try {
    L.balanced(() => fail(arm));
  } catch (e) {
    return e;
  }
  assert.fail("didn't throw");
};
const made = (arm, C, message) => {
  const e = left(arm);
  assert.equal(Object.getPrototypeOf(e), C.prototype);
  assert.equal(e.message, message);
  assert.deepEqual(Object.keys(e), C === MadeError ? ["args"] : []);
  return e;
};
{
  const e = made(2, DOMException, "gone");
  assert.deepEqual([e.name, e.code], ["AbortError", 20]);
}
made(3, RangeError, "gone");
made(4, Error, "gone");
made(5, Error, "only");
// An interface with no test names no class to make.
made(7, Error, "gone");
// An IR class is made by its JS name.
assert.deepEqual(made(6, MadeError, "fixed").args, ["fixed", undefined, "gone"]);

console.log("ok");
