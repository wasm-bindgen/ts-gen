// The bridge's allocator of `tw:table` (IR.md §14), as the language
// reaches it through its `tw:table` imports.
import { assert, lang, bridge } from "./harness.mjs";

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const tab = L.ex["test:table"];
const alloc = L.ex["test:talloc"];
const free = L.ex["test:tfree"];
const live = () => L.live().slots;
const heap = L.ex["test:heap_base"].value;
const konst = L.ex["test:const_base"].value;

// Slots come from `heap_base` on, and every one is handed out once.
const held = new Set();
const take = (n) => {
  const b = alloc(n);
  assert.ok(b >= heap, `${b} is below heap_base`);
  for (let i = b; i < b + n; i++) {
    assert.ok(!held.has(i), `slot ${i} handed out twice`);
    held.add(i);
  }
  return b;
};
const give = (b, n) => {
  free(b, n);
  for (let i = b; i < b + n; i++) held.delete(i);
};
assert.equal(alloc(0), 0);
assert.equal(live(), 0);

// A slot freed is the next one handed out, cleared.
const s = take(1);
tab.set(s, {});
give(s, 1);
assert.equal(tab.get(s), null);
assert.equal(take(1), s);
give(s, 1);

// A run is consecutive, and freeing it clears it.
const r = take(5);
for (let i = 0; i < 5; i++) tab.set(r + i, i);
give(r, 5);
for (let i = 0; i < 5; i++) assert.equal(tab.get(r + i), null);
assert.equal(live(), 0);

// The table doubles as it grows.
const singles = [];
for (let i = 0; i < 10000; i++) singles.push(take(1));
assert.equal(live(), 10000);
assert.ok(tab.length < 2 * (heap + 10000), `${tab.length} slots for 10000`);
for (const x of singles) give(x, 1);
assert.equal(live(), 0);

// A run freed slot by slot comes back as a run, without growing the table.
const run = take(64);
for (let i = 0; i < 64; i++) give(run + i, 1);
const length = tab.length;
const again = take(64);
assert.equal(tab.length, length);
give(again, 64);

// Part of a run is freed on its own, and the rest stays live.
const part = take(8);
give(part + 2, 3);
tab.set(part, "a");
tab.set(part + 7, "b");
assert.equal(take(3) >= heap, true);
assert.equal(tab.get(part), "a");
assert.equal(tab.get(part + 7), "b");
for (const x of [...held]) give(x, 1);
assert.equal(live(), 0);

// Churn: freeing more than a few hundred slots at once and allocating
// again neither grows the table nor slows down.
const grown = tab.length;
const pool = [];
for (let i = 0; i < 4000; i++) pool.push(take(1));
for (let round = 0; round < 20; round++) {
  for (const x of pool.splice(0, 1500)) give(x, 1);
  for (let i = 0; i < 1500; i++) pool.push(take(i % 7 === 0 ? 3 : 1));
}
assert.ok(tab.length <= 2 * Math.max(grown, heap + 12000), `${tab.length} slots`);
for (const x of [...held]) give(x, 1);
assert.equal(live(), 0);

// Null and the constants are static: freeing them does nothing.
free(0, 1);
free(konst, 4);
assert.deepEqual([0, 1, 2, 3].map((i) => tab.get(konst + i)), [undefined, null, true, false]);
assert.equal(live(), 0);

// Checked, a free traps on a slot that isn't live, past the table, and on a
// range from below `heap_base` into it.
const d = take(1);
give(d, 1);
assert.throws(() => free(d, 1), WebAssembly.RuntimeError);
const e = take(2);
give(e, 2);
assert.throws(() => free(e, 2), WebAssembly.RuntimeError);
assert.throws(() => free(tab.length - 1, 2), WebAssembly.RuntimeError);
assert.throws(() => free(heap - 1, 2), WebAssembly.RuntimeError);
assert.equal(live(), 0);

// An allocation's cost doesn't grow with the live slots: a scan over them
// would be ~200 times slower at 200k than at 1k.
const cost = (n) => {
  const keep = [];
  for (let i = 0; i < n; i++) keep.push(alloc(1));
  // Scatter the free slots, so a run has to look past live ones.
  for (let i = 0; i < n; i += 2) free(keep[i], 1);
  let best = Infinity;
  for (let k = 0; k < 5; k++) {
    const t0 = process.hrtime.bigint();
    for (let j = 0; j < 200; j++) {
      const got = [];
      for (let i = 0; i < 500; i++) got.push(alloc(i % 5 === 0 ? 4 : 1));
      for (let i = 0; i < 500; i++) free(got[i], i % 5 === 0 ? 4 : 1);
    }
    best = Math.min(best, Number(process.hrtime.bigint() - t0));
  }
  for (let i = 1; i < n; i += 2) free(keep[i], 1);
  return best;
};
cost(1000);
const small = cost(1000);
const large = cost(200000);
assert.ok(large < small * 10, `${large} ns at 200k live, ${small} ns at 1k`);
assert.equal(live(), 0);

console.log("ok");
