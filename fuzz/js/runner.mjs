// The runtime oracle's JS half. Each line of stdin is a case: an echo IR's
// bridge under some profiles, the shape of its type's values, and a seed.
// For each profile it instantiates the bridge over the language module,
// sends values through `echo` and `make`, and checks that each comes back
// as it went, that the language saw the same, and that no allocation is
// left; then a value that isn't of the type, which is a `TypeError`. Where
// the language's imports are element access, it sees a value as the element
// of `Slots` at the case's index, reads one there, and deletes what it read.
// It answers `ok`, or `fail` and what differed.

import { createInterface } from "node:readline";

function prng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const pick = (rng, xs) => xs[Math.floor(rng() * xs.length)];

const INTS = {
  i8: [-128, 127],
  u8: [0, 255],
  i16: [-32768, 32767],
  u16: [0, 65535],
  i32: [-2147483648, 2147483647],
  u32: [0, 4294967295],
  i53: [-(2 ** 53 - 1), 2 ** 53 - 1],
  u53: [0, 2 ** 53 - 1],
};
const BIGS = { i64: [-(2n ** 63n), 2n ** 63n - 1n], u64: [0n, 2n ** 64n - 1n] };
const FLOATS = [0, -0, 1.5, -1.5, NaN, Infinity, -Infinity, 1e-7, 123456.789, Number.MAX_VALUE, Number.MIN_VALUE];
const ROUND = { f16: Math.f16round, f32: Math.fround, f64: (x) => x };
const ARRAYS = {
  i8: Int8Array,
  u8: Uint8Array,
  i16: Int16Array,
  u16: Uint16Array,
  i32: Int32Array,
  u32: Uint32Array,
  i64: BigInt64Array,
  u64: BigUint64Array,
  f16: Float16Array,
  f32: Float32Array,
  f64: Float64Array,
};
const STRINGS = ["", "a", "hello", "été", "\u{1f980}", "a\u0000b", "ÿĀ￿", "x".repeat(300)];
const ANYS = [1.5, "s", true, {}, Symbol("s"), 10n, () => 1, -0, NaN, null, undefined];

function scalar(s, rng) {
  if (s === "bool") return rng() < 0.5;
  if (INTS[s]) {
    const [lo, hi] = INTS[s];
    const span = Math.min(hi - lo, 2 ** 53 - 1);
    return pick(rng, [lo, hi, 0, lo === 0 ? 1 : -1, lo + Math.floor(rng() * span)]);
  }
  if (BIGS[s]) {
    const [lo, hi] = BIGS[s];
    return pick(rng, [lo, hi, 0n, lo === 0n ? 1n : -1n, lo + BigInt(Math.floor(rng() * 2 ** 52))]);
  }
  return ROUND[s](pick(rng, [...FLOATS, rng() * 1000 - 500]));
}

function value(shape, rng) {
  switch (shape.k) {
    case "scalar":
      return scalar(shape.s, rng);
    case "str":
      return pick(rng, STRINGS);
    case "bigint":
      return pick(rng, [0n, -1n, 2n ** 64n, -(2n ** 200n), BigInt(Math.floor(rng() * 2 ** 52))]);
    case "any":
      return pick(rng, ANYS);
    case "vec": {
      const n = pick(rng, [0, 1, 3, 17, 300]);
      return ARRAYS[shape.s].from({ length: n }, () => scalar(shape.s, rng));
    }
    case "arr":
      return Array.from({ length: pick(rng, [0, 1, 2, 5]) }, () => value(shape.e, rng));
    case "tuple":
      return shape.es.map((e) => value(e, rng));
    case "box":
      return value(shape.e, rng);
    case "opt":
      return rng() < 0.3 ? pick(rng, shape.null ? [null] : [undefined, null]) : value(shape.e, rng);
    case "opt2":
      return pick(rng, [undefined, null, value(shape.e, rng), value(shape.e, rng)]);
    case "enum": {
      const arm = pick(rng, shape.arms);
      if ("lit" in arm) return arm.lit;
      // The fallback's are the values no other arm takes.
      if (arm.rest) return pick(rng, ANYS.filter((v) => armOf(shape, v) === arm));
      return arm.es.length === 1 ? value(arm.es[0], rng) : arm.es.map((e) => value(e, rng));
    }
  }
  throw new Error(`no values for ${shape.k}`);
}

// Whether a value passes the test of an arm holding `shape` (IR.md §8):
// what it is, and not whether it's valid.
function takes(shape, v) {
  switch (shape.k) {
    case "scalar":
      if (shape.s === "bool") return typeof v === "boolean";
      if (BIGS[shape.s]) return typeof v === "bigint";
      return typeof v === "number";
    case "str":
      return typeof v === "string";
    case "bigint":
      return typeof v === "bigint";
    case "any":
      return true;
    case "vec":
      return v instanceof ARRAYS[shape.s];
    case "arr":
      return Array.isArray(v);
    case "tuple":
      return Array.isArray(v) && v.length === shape.es.length;
    case "box":
      return takes(shape.e, v);
    case "opt":
      return (shape.null ? v === null : v == null) || takes(shape.e, v);
    case "opt2":
      return v == null || takes(shape.e, v);
    case "enum":
      return armOf(shape, v) !== undefined;
  }
  throw new Error(`no test for ${shape.k}`);
}

// Whether `v` is the string of a literal arm `shape` reaches.
function literal(shape, v) {
  if (shape.k === "enum") return shape.arms.some((a) => ("lit" in a ? a.lit === v : a.es?.length === 1 && literal(a.es[0], v)));
  return shape.e !== undefined && shape.k !== "arr" && literal(shape.e, v);
}

// The arm of an enum that takes `v`: a literal's before any other, and the
// fallback's what is left. The generator writes no two that take one value.
function armOf(shape, v) {
  const one = (test) => {
    const arms = shape.arms.filter(test);
    if (arms.length > 1) throw new Error(`two arms take ${show(v)}`);
    return arms[0];
  };
  const payload = (a, v) => (a.es.length === 1 ? takes(a.es[0], v) : Array.isArray(v) && v.length === a.es.length);
  return (
    one((a) => "lit" in a && a.lit === v) ??
    one((a) => a.es?.length === 1 && literal(a.es[0], v)) ??
    one((a) => a.es && payload(a, v)) ??
    shape.arms.find((a) => a.rest)
  );
}

// What a value of `shape` comes back as under the profile `p`. An empty is
// the one its type writes (IR.md §9): `undefined` for a `T?`, `null` for a
// `T!`, which an `undefined` it doesn't hold reads as where it's trusted
// (§10). A box is the value it was (§13), and so are its empties under
// `box-none = unit`; under `null` a box's `T?!` is its `T?`. A host array
// is the value it was too (§12).
function back(shape, v, p) {
  switch (shape.k) {
    case "arr":
      return p.host ? v : v.map((x) => back(shape.e, x, p));
    case "tuple":
      return v.map((x, i) => back(shape.es[i], x, p));
    case "opt":
      if (shape.null) return v === null || (v === undefined && !takes(shape.e, v)) ? null : back(shape.e, v, p);
      if (shape.e.k === "box" && p.unit) return v;
      return v == null ? undefined : back(shape.e, v, p);
    case "opt2":
      if (shape.e.k === "box") return p.unit || v != null ? v : undefined;
      return v == null ? v : back(shape.e, v, p);
    case "enum": {
      const arm = armOf(shape, v);
      if (!arm?.es) return v;
      return arm.es.length === 1 ? back(arm.es[0], v, p) : v.map((x, i) => back(arm.es[i], x, p));
    }
  }
  return v;
}

// A value that isn't of `shape`, in one element: an `undefined` where a
// `T!` holds none (IR.md §10).
function wrong(shape, rng, p) {
  switch (shape.k) {
    case "opt":
      if (shape.null && !takes(shape.e, undefined)) return [undefined];
      return wrong(shape.e, rng, p);
    case "opt2":
      return wrong(shape.e, rng, p);
    case "arr": {
      const w = wrong(shape.e, rng, p);
      return w && [w];
    }
    case "tuple": {
      const ws = shape.es.map((e) => wrong(e, rng, p));
      const at = ws.findIndex((w) => w);
      return at < 0 ? undefined : [shape.es.map((e, i) => (i === at ? ws[i][0] : value(e, rng)))];
    }
  }
  return undefined;
}

// The same value: a typed array and an array by their elements, anything
// else as `Object.is` has it.
function same(a, b) {
  if (Object.is(a, b)) return true;
  if (ArrayBuffer.isView(a) && ArrayBuffer.isView(b)) {
    return a.constructor === b.constructor && a.length === b.length && a.every((x, i) => Object.is(x, b[i]));
  }
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((x, i) => same(x, b[i]));
  }
  return false;
}

function show(v) {
  if (typeof v === "bigint") return `${v}n`;
  if (typeof v === "string") return JSON.stringify(v.length > 40 ? v.slice(0, 40) + "…" : v);
  if (Object.is(v, -0)) return "-0";
  if (ArrayBuffer.isView(v)) return `${v.constructor.name}[${Array.from(v.slice(0, 8), show)}${v.length > 8 ? ",…" : ""}]`;
  if (Array.isArray(v)) return `[${v.map(show)}]`;
  if (typeof v === "object" && v !== null) return "{}";
  return String(v);
}

// A bridge is one module instance, and a `data:` module is cached by its
// text, so each import is told apart.
let imported = 0;

async function run(variant, shape, at, seed, rounds) {
  const js = `${variant.js}\n// ${imported++}\n`;
  const mod = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
  let seen = [];
  let next;
  globalThis.observe = (x) => void seen.push(x);
  globalThis.produce = () => next;
  // The class whose value the imports index (IR.md §6), where `at` is one.
  const slots = (globalThis.Slots = class {});
  const held = () => at !== null && Object.hasOwn(slots, at);
  const wasm = (hex) => new WebAssembly.Module(Buffer.from(hex, "hex"));
  const ex = mod.instantiate(wasm(variant.lang), wasm(variant.bridge)).exports;
  const live = () => [ex["test:live"](), ex["test:bytes"](), mod.tableLive()].join(" ");
  const rng = prng(seed);
  // Sends `v`, which comes back as `want`, or where it isn't of the type
  // is a `TypeError` when validated: what the export takes unless
  // validation is off, and what the import gives while it's on (IR.md §10).
  const send = (v, want, valid) => {
    const before = live();
    const step = (what, validated, call) => {
      const fails = !valid && validated;
      let got;
      try {
        got = call();
      } catch (e) {
        if (fails && e instanceof TypeError) return false;
        throw e;
      }
      if (fails) throw new Error(`${what} of ${show(v)} is ${show(got)}, not a TypeError`);
      if (!same(got, want)) throw new Error(`${what} of ${show(v)} is ${show(got)}, not ${show(want)}`);
      return true;
    };
    seen = [];
    if (at !== null) delete slots[at];
    if (step("the echo", variant.validation !== "off", () => mod.echo(v))) {
      if (held()) seen.push(slots[at]);
      if (seen.length !== 1) throw new Error(`the language observed ${seen.length} values`);
      if (!same(seen[0], want)) throw new Error(`the language observed ${show(seen[0])} of ${show(v)}, not ${show(want)}`);
    }
    next = v;
    if (at !== null) slots[at] = v;
    if (step("the value made", variant.validation === "on", () => mod.make()) && held()) {
      throw new Error(`the language left element ${at}, which it read ${show(v)} at`);
    }
    if (live() !== before) {
      throw new Error(`${show(v)} left allocations, slots: ${before} before, ${live()} after`);
    }
  };
  for (let i = 0; i < rounds; i++) {
    const v = value(shape, rng);
    send(v, back(shape, v, variant), true);
  }
  const w = wrong(shape, rng, variant);
  if (w) send(w[0], back(shape, w[0], variant), false);
}

for await (const line of createInterface({ input: process.stdin })) {
  const { variants, shape, at, seed, rounds } = JSON.parse(line);
  let answer = "ok";
  for (const variant of variants) {
    try {
      await run(variant, shape, at, seed, rounds);
    } catch (e) {
      const text = `under ${variant.name}\n${e instanceof Error ? `${e.name}: ${e.message}` : String(e)}`;
      answer = `fail ${JSON.stringify(text)}`;
      break;
    }
  }
  process.stdout.write(answer + "\n");
}
