import { registerHooks } from "node:module";
import { assert, lang } from "./harness.mjs";
import validation from "./validation.mjs";

registerHooks({
  resolve: (spec, cx, next) =>
    spec === "some-package"
      ? { url: new URL("./package.mjs", import.meta.url).href, shortCircuit: true }
      : next(spec, cx),
});

class Probe {
  bytes() {
    return this.next;
  }
  buf() {
    return this.next;
  }
}
Object.assign(globalThis, { Probe });

const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
let L;
let seen;
const impl = {
  "app.bytes(u8[])": (p, n) => void (seen = [p, n]),
  "app.buf(buffer)": (p, n) => void (seen = [p, n]),
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const { Pkg } = await import("some-package");
const p = new Probe();

// What validates (IR.md §10): a box operation and an untrusted binding
// unless `validation = off`, a trusted binding under `on` alone, and
// `tw:unboxUnchecked` never.
const untrusted = validation !== "off";
const trusted = validation === "on";
const global = (key) => (v) => ((p.next = v), L.call(key, p));
const pkg = (key) => (v) => ((Pkg.next = v), L.call(key));
const exported = (f) => (v) => (f(v), seen);
// Each reads a JS value into the language's memory: [name, read, validated].
const nullable = [
  ["tw:unbox u8[]?", (v) => L.call("unbox:u8[]?", v), untrusted],
  ["tw:unboxUnchecked u8[]?", (v) => L.call("unboxUnchecked:u8[]?", v), false],
  ["tw:arr get<u8[]?>", (v) => L.call("arr:get<u8[]?>", [v], 0), untrusted],
];
const unbox = [
  ["tw:unbox u8[]", (v) => L.call("unbox:u8[]", v), untrusted],
  ["tw:unboxUnchecked u8[]", (v) => L.call("unboxUnchecked:u8[]", v), false],
  ["tw:arr get<u8[]>", (v) => L.call("arr:get<u8[]>", [v], 0), untrusted],
  ...nullable,
];
const buffer = [
  ["a global's buffer", global("Probe#buf()"), trusted],
  ["a package's buffer", pkg("Pkg.buf()"), untrusted],
  ["an export's buffer", exported(app.buf), untrusted],
];
const typed = [
  ["a global's u8[]", global("Probe#bytes()"), trusted],
  ["a package's u8[]", pkg("Pkg.bytes()"), untrusted],
  ["an export's u8[]", exported(app.bytes), untrusted],
];
// The `TypeError` of a value that is no buffer, and of one that is no
// `Uint8Array`.
const noBuffer = /^expected a buffer or view/;
const noTyped = /^expected u8\[\]/;
const check = (name, read, v, want) =>
  L.balanced(() => {
    if (want instanceof RegExp) return L.throwsType(() => read(v), want);
    const what = `${name} of ${v.constructor.name}, validation = ${validation}`;
    assert.deepEqual([...L.take(...read(v))], want, what);
  });

const b = new Uint8Array([9, 8, 7, 6]);
const part = b.subarray(1, 3);
const view = new DataView(b.buffer, 1, 2);
const wide = new Uint16Array([0x0102, 0x0304]);
const detached = new Uint8Array(4);
detached.buffer.transfer();

// `("tw:unbox", u8[])` and a `buffer` read an `ArrayBuffer` or any view as
// its bytes, a view as exactly its window, validated or trusted. Validation
// adds only the `TypeError` for a value that is neither.
for (const [name, read, validated] of [...unbox, ...buffer]) {
  check(name, read, b, [9, 8, 7, 6]);
  check(name, read, part, [8, 7]);
  check(name, read, b.buffer, [9, 8, 7, 6]);
  check(name, read, view, [8, 7]);
  check(name, read, wide, [2, 1, 4, 3]);
  check(name, read, [1, 2], validated ? noBuffer : []);
  check(name, read, {}, validated ? noBuffer : []);
}

// A `u8[]` position is a `Uint8Array` alone. Any other buffer there is a
// wrong value: a `TypeError` validated, and trusted it's copied by its
// `length`, as an Array is.
for (const [name, read, validated] of typed) {
  check(name, read, b, [9, 8, 7, 6]);
  check(name, read, part, [8, 7]);
  check(name, read, b.buffer, validated ? noTyped : []);
  check(name, read, view, validated ? noTyped : []);
  check(name, read, wide, validated ? noTyped : [2, 4]);
  check(name, read, [1, 2], validated ? noTyped : [1, 2]);
  check(name, read, {}, validated ? noTyped : []);
}

// `tw:unbox u8[]` copies a `Uint8Array` as a `u8[]` position does, by its
// `length`: one whose buffer is detached is empty. A `buffer` reads every
// view through its `ArrayBuffer`, which throws once it's detached.
for (const [name, read] of [...unbox, ...typed]) check(name, read, detached, []);
for (const [, read] of buffer) L.balanced(() => L.throwsType(() => read(detached), /detached/));

// A `u8[]?` reads either empty as none, validated or trusted.
for (const [name, read] of nullable) {
  for (const none of [null, undefined]) assert.deepEqual(read(none), [0, -1], name);
}

console.log("ok");
