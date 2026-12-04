// The table allocator's records share the scratch memory, past its stack
// (IR.md §14): scratch growing past them moves them up, and they grow with
// the table while the stack holds a conversion, keeping every slot.
import { assert, bridge, checkTable, lang } from "./harness.mjs";

let next;
let during;
class Probe {
  makeBytes() {
    return next;
  }
  seeBytes(v) {
    during?.(v);
  }
  makeReqs() {
    return next;
  }
}
class Request {}
Object.assign(globalThis, { Probe, Request });

const mod = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(mod.instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const B = mod.$B;
const tab = L.ex["test:table"];
const alloc = L.ex["test:talloc"];
const free = L.ex["test:tfree"];
const p = new Probe();

// Slots on both sides: the language's own, a run the bridge allocates for
// an `arr<Request>`, and gaps freed among them.
const live = new Set();
const value = new Map();
const own = (b, n) => {
  for (let s = b; s < b + n; s++) {
    live.add(s);
    if (!value.has(s)) value.set(s, { s });
    tab.set(s, value.get(s));
  }
};
for (let i = 0; i < 3000; i++) own(alloc(i % 9 === 0 ? 5 : 1), i % 9 === 0 ? 5 : 1);
for (const s of [...live]) if (s % 3 === 0) {
  free(s, 1);
  live.delete(s);
  value.delete(s);
}
next = Array.from({ length: 2000 }, () => new Request());
const [base, len] = L.call("Probe#makeReqs()", p).slice(-2);
assert.equal(len, 2000);
for (let i = 0; i < len; i++) {
  live.add(base + i);
  value.set(base + i, next[i]);
}
const slots = () => {
  for (const [s, v] of value) assert.equal(tab.get(s), v, `slot ${s}`);
};
checkTable(B, live);
slots();

// A large conversion through scratch, each way, moves the records up.
const rb = B["test:rb"].value;
const big = new Uint8Array(rb + (1 << 20)).map((_, i) => i & 255);
next = big;
const gc = L.call("Probe#makeBytes()", p);
assert.ok(B["test:rb"].value > rb + (1 << 20), "the records moved up");
checkTable(B, live);
slots();
let seen;
during = (v) => (seen = v);
next = null;
const rb2 = B["test:rb"].value;
const twice = new Uint8Array(rb2 + 4096);
twice.set(big);
L.call("Probe#seeBytes(u8[])", p, L.call("Probe#makeBytes()", (next = twice, p)));
assert.ok(B["test:rb"].value > rb2, "the records moved up again");
assert.equal(seen.length, twice.length);
assert.ok(seen.every((b, i) => b === twice[i]));
checkTable(B, live);
slots();
assert.ok(gc);

// The records grow with the table while the scratch stack holds a
// conversion: it stays where it is, and so do its bytes.
during = (v) => {
  const [sp] = mod.scratchUse();
  const at = sp - v.length;
  const bytes = () => new Uint8Array(B.memory.buffer, at, v.length);
  assert.ok(bytes().every((b, i) => b === v[i]));
  const rb = B["test:rb"].value;
  const size = tab.length;
  for (let i = 0; i < 4 * size; i++) own(alloc(1), 1);
  assert.ok(tab.length > size, "the table grew");
  assert.equal(B["test:rb"].value, rb, "the records grew in place");
  assert.deepEqual(mod.scratchUse()[0], sp);
  assert.ok(bytes().every((b, i) => b === v[i]));
  checkTable(B, live);
};
next = new Uint8Array(100_000).map((_, i) => (i * 7) & 255);
L.call("Probe#seeBytes(u8[])", p, L.call("Probe#makeBytes()", p));
during = null;
checkTable(B, live);
slots();

for (const s of live) free(s, 1);
live.clear();
value.clear();
checkTable(B, live);
assert.equal(mod.tableLive(), 0);
console.log("ok");
