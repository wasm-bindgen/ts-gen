// The allocator's structure (IR.md §14) under random use, checked against
// a model. Each bridge module is instantiated fresh and on its own, with
// its records exported (see `checkTable`).
import fs from "node:fs";
import { assert, checkTable } from "./harness.mjs";

const module = new WebAssembly.Module(fs.readFileSync("bridge.wasm"));
const none = new Proxy({}, { get: () => () => assert.fail("an import was called") });
const fresh = () => new WebAssembly.Instance(module, new Proxy({}, { get: () => none })).exports;
const heap = fresh().heap_base.value;

// A run freed slot by slot is found again after the quick list merges,
// without growing the table.
{
  const B = fresh();
  const r = B.talloc(132);
  const size = B.ttable.length;
  for (let i = 0; i < 132; i++) B.tfree(r + i, 1);
  assert.equal(B.talloc(132), r);
  assert.equal(B.ttable.length, size);
}

// Random runs of 1 to 300 slots, freed whole, in parts, a slot at a time,
// and in spans across runs.
function random(seed) {
  let x = seed;
  const rand = (n) => {
    x = (x + 0x6d2b79f5) | 0;
    let t = Math.imul(x ^ (x >>> 15), 1 | x);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) % n;
  };
  const B = fresh();
  const tab = B.ttable;
  const live = new Set();
  const slots = [];
  const at = new Map();
  const runs = [];
  const own = (s) => {
    at.set(s, slots.length);
    slots.push(s);
    live.add(s);
  };
  const free = (b, n) => {
    B.tfree(b, n);
    for (let s = b; s < b + n; s++) {
      const i = at.get(s);
      const last = slots.pop();
      if (last !== s) {
        slots[i] = last;
        at.set(last, i);
      }
      at.delete(s);
      live.delete(s);
    }
  };
  const allLive = (b, n) => {
    for (let s = b; s < b + n; s++) if (!live.has(s)) return false;
    return true;
  };
  for (let step = 1; step <= 20000; step++) {
    if (live.size === 0 || rand(100) < (live.size < 3000 ? 55 : 40)) {
      const k = rand(10);
      const n = k < 5 ? 1 : k < 8 ? 1 + rand(8) : 1 + rand(300);
      const b = B.talloc(n);
      assert.ok(b >= heap && b + n <= tab.length, `alloc(${n}) = ${b}`);
      for (let s = b; s < b + n; s++) {
        assert.ok(!live.has(s), `slot ${s} handed out twice`);
        assert.equal(tab.get(s), null, `slot ${s} handed out holding a value`);
        own(s);
        tab.set(s, { s });
      }
      runs.push([b, n]);
    } else {
      const kind = rand(4);
      if (kind === 0 && runs.length) {
        const [b, n] = runs.splice(rand(runs.length), 1)[0];
        if (allLive(b, n)) free(b, n);
      } else if (kind === 1 && runs.length) {
        const [b, n] = runs[rand(runs.length)];
        const i = rand(n);
        const len = 1 + rand(n - i);
        if (allLive(b + i, len)) free(b + i, len);
      } else if (kind === 2) {
        free(slots[rand(slots.length)], 1);
      } else {
        const s = slots[rand(slots.length)];
        const max = 1 + rand(400);
        let n = 1;
        while (n < max && live.has(s + n)) n++;
        free(s, n);
      }
    }
    if (step % 500 === 0) checkTable(B, live);
  }
  // Freed, everything is one run again.
  for (const s of [...live]) free(s, 1);
  checkTable(B, live);
  const size = tab.length;
  assert.equal(B.talloc(size - heap), heap);
  assert.equal(tab.length, size);
}
for (const seed of [1, 2, 3, 4]) random(seed);

console.log("ok");
