import { assert, lang, bridge } from "./harness.mjs";

class Zoned {}
class Day {}
let next;
Object.assign(globalThis, { Zoned, Day, relativeTo: () => next, level: () => next });

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const pick = (v) => {
  next = v;
  return L.call("relativeTo()");
};
const head = (v) => pick(v).slice(0, 3);

// A nested enum's arms are tested where the arm holding it is declared,
// so the dictionary `ZonedFields` takes a `Day`, a class of the enum
// after it: `[outer, inner, ...slots]`.
const day = new Day();
assert.deepEqual(head(day), [1, 2, day]);
const fields = { zone: "UTC" };
assert.deepEqual(head(fields), [1, 2, fields]);
// `ZonedLike.Zoned` before `DayLike.Zoned`.
const zoned = new Zoned();
assert.deepEqual(head(zoned), [1, 1, zoned]);
L.balanced(() => {
  const [outer, inner, ref, p, len] = pick("2020-01-01");
  assert.deepEqual([outer, inner, ref], [1, 3, null]);
  assert.equal(L.takeStr(p, len), "2020-01-01");
});
L.throwsType(() => pick(5), /ZonedLikeOrDayLike/);

// A literal is its arm's in declaration order, a nested enum's too.
const level = (v) => {
  next = v;
  return L.call("level()");
};
assert.deepEqual(level("low"), [1, 1]);
assert.deepEqual(level("off"), [2, 0]);
assert.deepEqual(level("high"), [1, 2]);
L.throwsType(() => level("mid"), /LevelOrOff/);

console.log("ok");
