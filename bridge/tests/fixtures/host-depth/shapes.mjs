// The values the host-depth fixtures cross, by export name.
import { assert } from "./harness.mjs";

export class Headers {}
export const h = new Headers();
export const Keys = { of: () => Keys.next };
const errors = [new DOMException("gone", "AbortError"), new TypeError("no"), "s", 5];

// No array of `mine`, at any depth, is the caller's; anything else is the
// caller's own value.
export function owned(mine, theirs, path) {
  if (Array.isArray(theirs)) {
    assert.ok(Array.isArray(mine) && mine !== theirs, `${path} is the caller's array`);
    assert.equal(mine.length, theirs.length, path);
    theirs.forEach((t, i) => owned(mine[i], t, `${path}[${i}]`));
  } else if (ArrayBuffer.isView(theirs)) {
    assert.ok(mine instanceof theirs.constructor && mine !== theirs, `${path} is the caller's typed array`);
  } else {
    assert.equal(mine, theirs, path);
  }
}

// Each shape: a value, a write into the arrays it holds, and wrong values:
// `loose` ones, wrong only in what an array inside them holds, which a
// trusted crossing copies as they are, and `broken` ones, wrong in an
// array's own shape.
export const shapes = {
  grid: {
    type: "arr<arr<f64>>",
    of: "AiTextEmbeddingsOutput",
    prop: "data",
    value: () => [[1, 2.5], [3], []],
    poke: (v) => (v[0][0] = 9) && v[1].push(4),
    loose: [[[1, "2"]], [[1n]]],
    broken: [[[1], [[2]]]],
  },
  pairs: {
    type: "arr<(str,str)>",
    value: () => [["accept", "text/html"], ["x-id", "7"]],
    poke: (v) => (v[0][1] = "*/*") && v[1].reverse(),
    loose: [[["accept", 1]], [["accept", undefined]]],
    broken: [[["accept"]], [["a", "b", "c"]]],
  },
  cube: {
    type: "arr<arr<arr<u8>>>",
    value: () => [[[1, 2], [3]], [[]], []],
    poke: (v) => (v[0][0][0] = 9) && v[0][1].push(4) && v[1].push([5]),
    loose: [[[[300]]], [[[1], [1.5]]]],
    broken: [[[1]], [[[1], "x"]]],
  },
  rows: {
    type: "arr<(str,arr<u8>)>",
    value: () => [["a", [1, 2]], ["b", []]],
    poke: (v) => (v[0][1][0] = 9) && v[1][1].push(3) && (v[1][0] = "c"),
    loose: [[["a", [300]]], [["a", ["1"]]], [[1, [1]]]],
    broken: [[["a", 5]]],
  },
  // An enum is its arm's payload, converted as the payload's own type is.
  inits: {
    type: "arr<HeadersInit>",
    value: () => [[["accept", "text/html"]], h, []],
    poke: (v) => (v[0][0][1] = "*/*") && v[2].push(["x-id", "7"]),
    loose: [[[["accept", 1]]]],
    broken: [[[["accept"]]], [["accept"]]],
  },
  // A `T[]` is a fresh copy under every carrier.
  chunks: {
    type: "arr<u8[]>",
    value: () => [new Uint8Array([1, 2]), new Uint8Array(0)],
    poke: (v) => v[0].fill(9),
    loose: [],
    broken: [[[1, 2]], [new Uint16Array(1)]],
  },
  // An empty stays the one it is, at any depth.
  gaps: {
    type: "arr<arr<str?>?>",
    value: () => [["a", null, undefined], null, undefined, []],
    poke: (v) => (v[0][0] = "b") && v[3].push("c"),
    loose: [[["a", 1]]],
    broken: [[["a"], "b"]],
  },
  // A `T!` holds `null` alone.
  nulls: {
    type: "arr<arr<str!>>",
    value: () => [["a", null], []],
    poke: (v) => (v[0][1] = "b") && v[1].push(null),
    loose: [[["a", undefined]], [[1]]],
    broken: [[null]],
  },
  // An arm with several payloads is an array of them.
  cells: {
    type: "arr<Cell>",
    value: () => [[1, [2, 3]], "t", [4, []]],
    poke: (v) => (v[0][0] = 9) && v[0][1].push(4) && v[2][1].push(5),
    loose: [[[300, [1]]], [[1, [300]]]],
    broken: [[[1]], [[1, 2]], [5]],
  },
  // A carrier enum is its carrier, and a tuple's empty the one it is.
  marks: {
    type: "arr<(Mode,str?)?>",
    value: () => [[1, null], null, undefined, [2, "s"], [1, undefined]],
    poke: (v) => (v[0][1] = "w") && v[3].reverse(),
    loose: [[[1.5, null]], [[300, "s"]], [[1, 2]]],
    broken: [[[1]], [1]],
  },
  // An arm a `@js` entry or the `@fallback` takes is the value itself.
  reasons: {
    type: "arr<Reason>",
    value: () => [...errors],
    poke: (v) => v.reverse(),
    loose: [],
    broken: [],
  },
  parts: {
    type: "arr<Part>",
    value: () => [[["a", "b"]], h, null, 5],
    poke: (v) => (v[0][0][1] = "c") && v[0].push(["d", "e"]),
    loose: [[[["a", 1]]]],
    broken: [[[["a"]]]],
  },
  opts: {
    type: "arr<str?>",
    value: () => ["a", null, undefined],
    poke: (v) => (v[0] = "b"),
    loose: [["a", 1]],
    broken: [],
  },
};

// The accessors of a shape's property, as the language's imports.
export function accessors(name) {
  const s = shapes[name];
  const of = s.of ?? "Shapes";
  const prop = s.prop ?? name;
  return { prop, get: `${of}#get:${prop}()`, set: `${of}#set:${prop}(${s.type})` };
}

// The language echoes each argument, and `got()` is what it received.
export function language() {
  let got;
  const impl = { "app.init(HeadersInit)": (arm, v) => [arm, (got = v)] };
  for (const [name, s] of Object.entries(shapes)) impl[`app.${name}(${s.type})`] = (v) => (got = v);
  return { impl, got: () => got };
}
