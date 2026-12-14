import { assert, lang, bridge } from "./harness.mjs";
import mode from "./mode.mjs";

class Probe {}
const probes = [
  "i8", "u8", "i16", "u16", "i32", "u32", "i53", "u53", "i64", "u64",
  "optU8", "optI53", "optU32", "optI64", "small", "optSmall",
];
for (const m of probes) {
  Probe.prototype[m] = function () {
    return this.next;
  };
}
globalThis.Probe = Probe;

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const p = new Probe();

// JS → Wasm under `numbers = <mode>` (IR.md §10): the host's return value
// becomes the wire value, or a TypeError. Wire values are as `scalars`
// reads them: a `u32` is its `i32` bits, a `u64` its `i64`'s.
const TE = Symbol("TypeError");
const MAX53 = 2n ** 53n - 1n;
const I64_MIN = -(2n ** 63n);
const I64_MAX = 2n ** 63n - 1n;
// Columns: probe, value, then trap, saturate, wrap and saturate-wrap.
// saturate-wrap differs from saturate only for `i8` … `u16`, which saturate
// to `i32` and keep its low bits; a row without it reads saturate's.
const cases = [
  ["i8", 1.5, 1, 1, 1, 1],
  ["i8", -1.5, -1, -1, -1, -1],
  ["i8", 127.9, 127, 127, 127, 127],
  ["i8", 128, TE, 127, -128, -128],
  ["i8", -129, TE, -128, 127, 127],
  ["i8", 300, TE, 127, 44, 44],
  ["i8", NaN, TE, 0, 0, 0],
  ["i8", Infinity, TE, 127, 0, -1],
  ["i8", -Infinity, TE, -128, 0, 0],
  ["i8", 1e10, TE, 127, 0, -1],
  ["u8", 1e10, TE, 255, 0, 255],
  ["u8", 300, TE, 255, 44, 44],
  ["u8", -1, TE, 0, 255, 255],
  ["u8", -0.5, 0, 0, 0, 0],
  ["u8", 255.5, 255, 255, 255, 255],
  ["i16", 32768, TE, 32767, -32768, -32768],
  ["u16", 70000, TE, 65535, 4464, 4464],
  ["u16", -1, TE, 0, 65535, 65535],
  ["i32", -2.5, -2, -2, -2],
  ["i32", 2 ** 31, TE, 2 ** 31 - 1, -(2 ** 31)],
  ["i32", 1e10, TE, 2 ** 31 - 1, 1410065408],
  ["u32", 4294967295.5, -1, -1, -1],
  ["u32", 2 ** 32, TE, -1, 0],
  ["u32", -1, TE, 0, -1],
  ["i53", 1.5, 1n, 1n, 1n],
  ["i53", 2 ** 53, TE, MAX53, 0n],
  ["i53", 2 ** 53 + 2, TE, MAX53, 2n],
  ["i53", -(2 ** 53) - 2, TE, -MAX53, -2n],
  ["i53", NaN, TE, 0n, 0n],
  ["i53", Infinity, TE, MAX53, 0n],
  ["u53", -1, TE, 0n, MAX53],
  ["u53", 2 ** 53, TE, MAX53, 0n],
  ["u53", 2.5, 2n, 2n, 2n],
  ["i64", 1.5, 1n, 1n, 1n],
  ["i64", -1.5, -1n, -1n, -1n],
  ["i64", 2 ** 63, TE, I64_MAX, I64_MIN],
  ["i64", 2n ** 63n, TE, I64_MAX, I64_MIN],
  ["i64", -(2n ** 63n) - 1n, TE, I64_MIN, I64_MAX],
  ["i64", NaN, TE, 0n, 0n],
  ["i64", -Infinity, TE, I64_MIN, 0n],
  ["u64", 1.5, 1n, 1n, 1n],
  ["u64", -1, TE, 0n, -1n],
  ["u64", -1n, TE, 0n, -1n],
  ["u64", 2n ** 64n, TE, -1n, 0n],
  ["optU8", null, -(2 ** 31), -(2 ** 31), -(2 ** 31), -(2 ** 31)],
  ["optU8", 300, TE, 255, 44, 44],
  ["optI53", undefined, I64_MIN, I64_MIN, I64_MIN],
  ["optI53", 2 ** 53, TE, MAX53, 0n],
  // A presence pair: the wire is `[present, value]`.
  ["optU32", null, [0, 0], [0, 0], [0, 0]],
  ["optU32", 2 ** 32, TE, [1, -1], [1, 0]],
  ["optI64", 2 ** 63, TE, [1, I64_MAX], [1, I64_MIN]],
  ["optI64", -1.5, [1, -1n], [1, -1n], [1, -1n]],
  // A carrier enum converts as its carrier, `i8`.
  ["small", 300, TE, 127, 44, 44],
  ["small", -1.5, -1, -1, -1, -1],
  ["optSmall", 128, TE, [1, 127], [1, -128], [1, -128]],
  ["optSmall", undefined, [0, 0], [0, 0], [0, 0], [0, 0]],
];
const column = { trap: 2, saturate: 3, wrap: 4, "saturate-wrap": 5 }[mode];
// Each probe's key, the type its values are named as in a TypeError, and
// the zero wire arguments it takes.
const probe = {
  optU8: ["Probe#optU8(u8?)", "u8", [0]],
  optI53: ["Probe#optI53(i53?)", "i53", [0n]],
  optU32: ["Probe#optU32(u32?)", "u32", [0, 0]],
  optI64: ["Probe#optI64(i64?)", "i64", [0, 0n]],
  small: ["Probe#small(Small)", "i8", [0]],
  optSmall: ["Probe#optSmall(Small?)", "i8", [0, 0]],
};
const of = (m) => probe[m] ?? [`Probe#${m}(${m})`, m, [/53|64/.test(m) ? 0n : 0]];

function got(m, value) {
  p.next = value;
  const [key, , wire] = of(m);
  return L.call(key, p, ...wire);
}

for (const c of cases) {
  const [m, value] = c;
  const want = column === 5 && c.length < 6 ? c[3] : c[column];
  const label = `${mode}: ${m} ${typeof value === "bigint" ? `${value}n` : value}`;
  if (want === TE) L.throwsType(() => got(m, value), new RegExp(`expected ${of(m)[1]}`));
  else assert.deepEqual(got(m, value), want, label);
}

// A value that isn't a number is a TypeError in every mode: the setting is
// how a number converts, not whether a value is one.
for (const m of ["i8", "u32", "i53", "i64", "u64"]) {
  L.throwsType(() => got(m, "1"));
  L.throwsType(() => got(m, true));
  L.throwsType(() => got(m, undefined));
}
for (const m of ["i8", "u32", "i53", "u53"]) L.throwsType(() => got(m, 1n));

console.log("ok");
