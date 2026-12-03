// The runtime oracle's JS half. Each line of stdin is a case: an echo IR's
// bridge under some profiles, the shape of its type's values, and a seed.
// For each profile it instantiates the bridge over the language module,
// sends values through `echo` and `make`, and checks that each comes back
// as it went, that the language saw the same, and that no allocation is
// left. It answers `ok`, or `fail` and what differed.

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
    case "opt":
      return rng() < 0.3 ? (shape.null ? null : undefined) : value(shape.e, rng);
    case "opt2":
      return pick(rng, [undefined, null, value(shape.e, rng), value(shape.e, rng)]);
    case "literals":
      return pick(rng, shape.ls);
  }
  throw new Error(`no values for ${shape.k}`);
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

async function run(variant, shape, seed, rounds) {
  const js = `${variant.js}\n// ${imported++}\n`;
  const mod = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
  let seen = [];
  let next;
  globalThis.observe = (x) => void seen.push(x);
  globalThis.produce = () => next;
  const wasm = (hex) => new WebAssembly.Module(Buffer.from(hex, "hex"));
  const ex = mod.instantiate(wasm(variant.lang), wasm(variant.bridge)).exports;
  const live = () => [ex["test:live"](), ex["test:bytes"](), ex["test:tlive"]()].join(" ");
  const rng = prng(seed);
  for (let i = 0; i < rounds; i++) {
    const v = value(shape, rng);
    const before = live();
    const step = (what, got) => {
      if (!same(got, v)) throw new Error(`${what} of ${show(v)} is ${show(got)}`);
    };
    seen = [];
    step("the echo", mod.echo(v));
    if (seen.length !== 1) throw new Error(`the language observed ${seen.length} values`);
    step("what the language observed", seen[0]);
    next = v;
    step("the value made", mod.make());
    if (live() !== before) {
      throw new Error(`${show(v)} left allocations, slots: ${before} before, ${live()} after`);
    }
  }
}

for await (const line of createInterface({ input: process.stdin })) {
  const { variants, shape, seed, rounds } = JSON.parse(line);
  let answer = "ok";
  for (const variant of variants) {
    try {
      await run(variant, shape, seed, rounds);
    } catch (e) {
      const text = `under ${variant.name}\n${e instanceof Error ? `${e.name}: ${e.message}` : String(e)}`;
      answer = `fail ${JSON.stringify(text)}`;
      break;
    }
  }
  process.stdout.write(answer + "\n");
}
