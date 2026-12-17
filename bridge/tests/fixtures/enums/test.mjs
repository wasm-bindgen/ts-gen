import { assert, lang, bridge } from "./harness.mjs";

class ReadableStream {}
class Request {}
class Probe {
  constructor() {
    this.seen = [];
    this.next = undefined;
  }
}
for (const m of ["method", "optMethod", "mode", "digits", "optDigits", "ratio", "wrapped", "flags", "optFlags", "small", "body", "optBody", "data", "value", "strict", "maybe", "pick", "wide", "tri", "either", "sized", "count", "index", "bigOrNum", "bigOrAny", "flagsOrName", "numOrFlags", "arg", "unit", "time", "gapped"]) {
  Probe.prototype[m] = function (v) {
    this.seen.push(v);
    return this.next;
  };
}
Object.assign(globalThis, { ReadableStream, Request, Probe });

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const p = new Probe();
const call = (key, next, ...wire) => {
  p.next = next;
  return L.call(key, p, ...wire);
};
const seen = () => p.seen.pop();

// Index enums: implicit indices from 1; literals both ways.
assert.equal(call("Probe#method(Method)", "GET", 2), 1);
assert.equal(seen(), "POST");
assert.equal(call("Probe#method(Method)", "POST", 1), 2);
assert.equal(seen(), "GET");
L.throwsType(() => call("Probe#method(Method)", "PUT", 1), /Method/);
L.throwsType(() => call("Probe#method(Method)", 1, 1), /Method/);
assert.throws(() => call("Probe#method(Method)", "GET", 3));
assert.throws(() => call("Probe#method(Method)", "GET", 0));
// An enum's static member is the enum's value's, not a global's.
globalThis.Method = { parse: (s) => s.toUpperCase(), fallback: "GET" };
assert.equal(L.call("Method.parse(str)", ...L.str("post")), 2);
assert.equal(L.call("Method.get:fallback()"), 1);
// Nullable: 0 is absent.
assert.equal(call("Probe#optMethod(Method?)", null, 0), 0);
assert.equal(seen(), undefined);
assert.equal(call("Probe#optMethod(Method?)", "POST", 1), 2);
assert.equal(seen(), "GET");

// A unit fallback catches unknown literals; outgoing it has no JS value.
assert.equal(call("Probe#mode(Mode)", "no-cors", 1), -1);
assert.equal(call("Probe#mode(Mode)", "same-origin", 1), 2);
L.throwsType(() => call("Probe#mode(Mode)", "cors", -1), /Unknown/);

// A unit arm's literal is a string, a boolean or a number: each is read
// by `===` and written as itself.
for (const [index, literal] of [[1, "auto"], [2, true], [3, 0], [4, -1]]) {
  assert.equal(call("Probe#digits(Digits)", literal, index), index);
  assert.equal(seen(), literal);
}
for (const other of [false, 1, "0", "true", "-1", null]) {
  L.throwsType(() => call("Probe#digits(Digits)", other, 1), /Digits/);
}
assert.throws(() => call("Probe#digits(Digits)", "auto", 5));
// The literal `0` is a value, and no absent one.
assert.equal(call("Probe#optDigits(Digits?)", 0, 0), 3);
assert.equal(seen(), undefined);
assert.equal(call("Probe#optDigits(Digits?)", undefined, 3), 0);
assert.equal(seen(), 0);
// Number literals beside an `F64` fallback: a literal reads by `===`,
// any other number is the fallback's box, unchecked, and each is written
// as itself.
assert.deepEqual(call("Probe#ratio(Ratio)", 0.5, 1, null), [1, null]);
assert.equal(seen(), 0.5);
assert.deepEqual(call("Probe#ratio(Ratio)", 200, 2, null), [2, null]);
assert.equal(seen(), 200);
assert.deepEqual(call("Probe#ratio(Ratio)", 7.25, -1, 3), [-1, 7.25]);
assert.equal(seen(), 3);
// As an arm, its literals are tested ahead of the arms after it.
assert.deepEqual(call("Probe#wrapped(Wrapped)", true, 1, 3, 0), [1, 2, 0]);
assert.equal(seen(), 0);
assert.deepEqual(call("Probe#wrapped(Wrapped)", "auto", 1, 4, 0), [1, 1, 0]);
assert.equal(seen(), -1);
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#wrapped(Wrapped)", "wide", 1, 2, 0);
  assert.equal(seen(), true);
  assert.equal(arm, 2);
  assert.equal(L.takeStr(ptr, len), "wide");
});
L.throwsType(() => call("Probe#wrapped(Wrapped)", false, 1, 1, 0), /Wrapped/);

// Carrier enums: an open set of numbers.
assert.equal(call("Probe#flags(Flags)", 7, 3), 7);
assert.equal(seen(), 3);
assert.equal(call("Probe#flags(Flags)", 4294967295, 0), -1);
L.throwsType(() => call("Probe#flags(Flags)", -1, 0), /u32/);
L.throwsType(() => call("Probe#flags(Flags)", "1", 0));
assert.deepEqual(call("Probe#optFlags(Flags?)", null, 1, 5), [0, 0]);
assert.equal(seen(), 5);
assert.deepEqual(call("Probe#optFlags(Flags?)", 0, 0, 5), [1, 0]);
assert.equal(seen(), undefined);
assert.equal(call("Probe#small(Small)", -128, -1), -128);
assert.equal(seen(), -1);
L.throwsType(() => call("Probe#small(Small)", 128, 0), /i8/);

// Payload enums: (arm, i32, i32, externref) with first-fit slots.
L.balanced(() => {
  const [arm, ptr, len, x] = call("Probe#body(Body)", "hi", 1, 1, 0, null);
  assert.deepEqual([arm, len, x], [1, 2, null]);
  assert.equal(L.takeStr(ptr, len), "hi");
});
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#body(Body)", new Uint8Array([5, 6]), 1, 1, 0, null);
  assert.equal(arm, 2);
  assert.deepEqual([...L.take(ptr, len)], [5, 6]);
});
{
  const s = new ReadableStream();
  assert.deepEqual(call("Probe#body(Body)", s, 1, 1, 0, null), [3, 0, 0, s]);
  call("Probe#body(Body)", s, 3, 0, 0, s);
  assert.equal(seen(), s);
}
L.balanced(() => {
  call("Probe#body(Body)", new ReadableStream(), 1, ...L.str("text"), null);
  assert.equal(seen(), "text");
});
L.throwsType(() => call("Probe#body(Body)", 5, 1, 1, 0, null), /Body/);
L.throwsType(() => call("Probe#body(Body)", new Request(), 1, 1, 0, null), /Body/);
assert.deepEqual(call("Probe#optBody(Body?)", null, 0, 0, 0, null), [0, 0, 0, null]);
// A `buffer` arm takes an `ArrayBuffer` or any view, as its bytes.
for (const [v, bytes] of [[new ArrayBuffer(2), 2], [new Float64Array(1), 8], [new DataView(new ArrayBuffer(4), 1), 3]]) {
  L.balanced(() => {
    const [arm, ptr, len] = call("Probe#data(Data)", v, 1, 1, 0);
    assert.equal(p.seen.pop(), "");
    assert.equal(arm, 2);
    assert.equal(L.take(ptr, len).length, bytes);
  });
}
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#data(Data)", "s", 1, 1, 0);
  assert.equal(p.seen.pop(), "");
  assert.equal(arm, 1);
  assert.equal(L.takeStr(ptr, len), "s");
});
L.throwsType(() => call("Probe#data(Data)", 5, 1, 1, 0), /Data/);
p.seen.pop();
assert.equal(seen(), undefined);

// Discrimination order, nested enums, multi-payload arms, and a payload fallback.
const value = (v) => {
  const w = call("Probe#value(Value)", v, 1, 0, 0, 0n, 0, 0, null);
  return w;
};
const req = new Request();
assert.deepEqual(value(1.5).slice(0, 2), [1, 1.5]);
assert.deepEqual(value(true), [2, 0, 1, 0n, 0, 0, null]);
assert.deepEqual(value(-5n), [3, 0, 0, -5n, 0, 0, null]);
assert.deepEqual(value("POST"), [5, 0, 2, 0n, 0, 0, null]);
L.balanced(() => {
  const w = value([7, "seven"]);
  assert.deepEqual(w.slice(0, 2), [4, 0]);
  assert.equal(w[2], 7);
  assert.equal(L.takeStr(w[4], w[5]), "seven");
});
{
  const w = value([req]);
  assert.equal(w[0], 6);
  assert.equal(w[4], 1);
  assert.equal(L.ex["test:table"].get(w[2]), req);
  L.ex["test:tfree"](w[2], 1);
}
const other = { any: true };
assert.deepEqual(value(other), [-1, 0, 0, 0n, 0, 0, other]);
assert.deepEqual(value("not a method"), [-1, 0, 0, 0n, 0, 0, "not a method"]);
// Outgoing: each arm reads its own slots.
call("Probe#value(Value)", 0, 1, -0.5, 0, 0n, 0, 0, null);
assert.equal(seen(), -0.5);
call("Probe#value(Value)", 0, 2, 0, 1, 0n, 0, 0, null);
assert.equal(seen(), true);
call("Probe#value(Value)", 0, 5, 0, 1, 0n, 0, 0, null);
assert.equal(seen(), "GET");
L.balanced(() => {
  const [ptr, len] = L.str("x");
  call("Probe#value(Value)", 0, 4, 0, 9, 0n, ptr, len, null);
  assert.deepEqual(seen(), [9, "x"]);
});
call("Probe#value(Value)", 0, -1, 0, 0, 0n, 0, 0, other);
assert.equal(seen(), other);

// No fallback: an unmatched value is a TypeError, and arm failures propagate.
L.throwsType(() => call("Probe#strict(Strict)", true, 1, 0, 0), /Strict/);
L.throwsType(() => call("Probe#strict(Strict)", 300, 1, 0, 0), /u8/);
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#strict(Strict)", "n", 1, 0, 0);
  assert.equal(arm, 2);
  assert.equal(L.takeStr(ptr, len), "n");
});

// Stated indices: combined bases keep theirs, so widening is free.
assert.equal(call("Probe#time(TimeUnit)", "minute", 3), 4);
assert.equal(seen(), "hour");
assert.throws(() => call("Probe#time(TimeUnit)", "hour", 1));
assert.equal(call("Probe#unit(AnyUnit)", "minute", 2), 4);
assert.equal(seen(), "day");
assert.equal(call("Probe#unit(AnyUnit)", "week", 3), 5);
assert.equal(seen(), "hour");
assert.equal(call("Probe#unit(AnyUnit)", "year", 5), 1);
assert.equal(seen(), "week");
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#gapped(Gapped)", "n", 5, 7, 0);
  assert.equal(seen(), 7);
  assert.equal(arm, 6);
  assert.equal(L.takeStr(ptr, len), "n");
});
assert.deepEqual(call("Probe#gapped(Gapped)", 9, 5, 7, 0).slice(0, 2), [5, 9]);
assert.throws(() => call("Probe#gapped(Gapped)", 9, 1, 7, 0));

// str?!: null, undefined and a value are three states.
assert.deepEqual(call("Probe#maybe(str?!)", null, 1, 0, 0).slice(0, 1), [1]);
assert.deepEqual(call("Probe#maybe(str?!)", undefined, 1, 0, 0), [2, 0, -1]);
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#maybe(str?!)", "v", 1, 0, 0);
  assert.equal(arm, 2);
  assert.equal(L.takeStr(ptr, len), "v");
});
call("Probe#maybe(str?!)", undefined, 1, 0, 0);
assert.equal(seen(), null);
call("Probe#maybe(str?!)", undefined, 2, 0, -1);
assert.equal(seen(), undefined);

// Arms are tested as declared: a thenable is a future ahead of the
// interface, which takes any object.
assert.equal(call("Probe#arg()", { url: "u" })[0], 3);
assert.equal(call("Probe#arg()", Promise.resolve(1))[0], 1);
assert.equal(call("Probe#arg()", { then() {} })[0], 1);
L.balanced(() => {
  const [arm, , ptr, len] = call("Probe#arg()", "x");
  assert.equal(arm, 2);
  assert.equal(L.takeStr(ptr, len), "x");
});
L.throwsType(() => call("Probe#arg()", 5), /Arg/);
L.throwsType(() => call("Probe#arg()", null), /Arg/);

// A `!` tests for `null` alone, so `undefined` is another arm's, or the
// enum's own under its `!`.
assert.deepEqual(call("Probe#pick()", null), [1, null]);
assert.deepEqual(call("Probe#pick()", undefined), [-1, undefined]);
assert.deepEqual(call("Probe#wide()", null), [0, 0, 0, null]);
assert.deepEqual(call("Probe#wide()", undefined), [-1, 0, 0, undefined]);

// A `T?!` arm takes its two nones and a `T`, and leaves the rest to the
// arms after it.
assert.deepEqual(call("Probe#tri()", null), [1, 1, 0, 0]);
assert.deepEqual(call("Probe#tri()", undefined), [1, 2, 0, -1]);
assert.deepEqual(call("Probe#tri()", 5), [2, 5, 0, 0]);
L.throwsType(() => call("Probe#tri()", true), /Tri/);

// Two interfaces run the same test, a non-null object, so the first arm
// takes every object and the second is never read.
const named = { name: "n" };
assert.deepEqual(call("Probe#either()", named), [1, named]);
L.throwsType(() => call("Probe#either()", "n"), /Either/);

// A literal is its own arm's.
assert.equal(call("Probe#sized()", "auto")[0], 2);
assert.deepEqual(call("Probe#sized()", 5).slice(0, 2), [1, 5]);
L.balanced(() => {
  const [arm, , ptr, len] = call("Probe#sized()", "wide");
  assert.equal(arm, 3);
  assert.equal(L.takeStr(ptr, len), "wide");
});

// Two numbers run the same test, so the arm listed first takes every
// number, and the other is never read.
assert.deepEqual(call("Probe#count()", 7), [1, 7, 0]);
assert.deepEqual(call("Probe#count()", 1.5), [1, 1.5, 0]);
assert.deepEqual(call("Probe#index()", 7), [1, 7, 0]);
L.throwsType(() => call("Probe#index()", 1.5), /u32/);

// An `i64` or `u64` arm takes a bigint alone, so a number is a later
// arm's, or the fallback's.
assert.deepEqual(call("Probe#bigOrNum(BigOrNum)", 1, 2, 0n, 7), [2, 0n, 1]);
assert.equal(seen(), 7);
assert.deepEqual(call("Probe#bigOrNum(BigOrNum)", 1n, 1, -7n, 0), [1, 1n, 0]);
assert.equal(seen(), -7n);
L.throwsType(() => call("Probe#bigOrNum(BigOrNum)", 65536, 1, 0n, 0), /u16/);
assert.deepEqual(call("Probe#bigOrAny()", 1.5), [-1, 0n, 1.5]);
assert.deepEqual(call("Probe#bigOrAny()", 1), [-1, 0n, 1]);
assert.deepEqual(call("Probe#bigOrAny()", 5n), [1, 5n, null]);

// A carrier enum arm takes every number, and its carrier validates it.
assert.deepEqual(call("Probe#flagsOrName(FlagsOrName)", 1, 1, 6, 0), [1, 1, 0]);
assert.equal(seen(), 6);
L.balanced(() => {
  const [arm, ptr, len] = call("Probe#flagsOrName(FlagsOrName)", "n", 1, 0, 0);
  assert.equal(arm, 2);
  assert.equal(L.takeStr(ptr, len), "n");
});
L.throwsType(() => call("Probe#flagsOrName(FlagsOrName)", -1, 1, 0, 0), /u32/);
L.throwsType(() => call("Probe#flagsOrName(FlagsOrName)", true, 1, 0, 0), /FlagsOrName/);
// Its test is a number's, so beside a number arm the first declared reads.
assert.deepEqual(call("Probe#numOrFlags()", 1.5), [1, 1.5, 0]);
assert.deepEqual(call("Probe#numOrFlags()", 1), [1, 1, 0]);

console.log("ok");
