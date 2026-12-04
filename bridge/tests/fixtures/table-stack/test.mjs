// The table allocator's records and the scratch stack share the bridge's
// memory (IR.md §14): the stack reserves room with `sreserve`, which moves
// the records up past it, and the records grow at the memory's end. Each
// bridge module is instantiated fresh and on its own, with its records
// exported (see `checkTable`).
import fs from "node:fs";
import { assert, checkTable } from "./harness.mjs";

const load = (f) => new WebAssembly.Module(fs.readFileSync(f));
const module = load("bridge.wasm");
const none = new Proxy({}, { get: () => () => assert.fail("an import was called") });
const fresh = (m = module) => new WebAssembly.Instance(m, new Proxy({}, { get: () => none })).exports;
const pages = (B) => B.memory.buffer.byteLength / 65536;

// With no records, the memory grows by exactly what the stack needs.
{
  const B = fresh();
  const end = B["test:rb"].value + 10;
  assert.equal(B.sreserve(end) >>> 0, 2 * 65536);
  assert.equal(pages(B), 2);
}

// Past 64 KiB of records, a move grows the memory by twice their size more
// than it needs, or by what it needs when that won't fit under a maximum.
for (const [m, capped] of [
  [module, false],
  [load("bridge-max.wasm"), true],
]) {
  const B = fresh(m);
  const live = new Set();
  for (let i = 0; i < 100_000; i++) live.add(B.talloc(1));
  const rlen = B["test:rlen"].value;
  const have = pages(B);
  const slack = Math.min(have, rlen >>> 15);
  assert.ok(rlen >= 65536 && have + 1 <= 32 && have + slack > 32, `${have} pages, ${rlen} bytes of records`);
  const end = have * 65536 - rlen + 1;
  assert.equal(B.sreserve(end) >>> 0, B["test:rb"].value >>> 0);
  assert.equal(pages(B), capped ? have + 1 : have + slack);
  assert.ok(B["test:rb"].value >>> 0 >= end);
  checkTable(B, live);
}

// Random scratch frames pushed through `sreserve` and popped, among
// allocations, frees and table growth.
function random(seed) {
  let x = seed;
  const rand = (n) => {
    x = (x + 0x6d2b79f5) | 0;
    let t = Math.imul(x ^ (x >>> 15), 1 | x);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) % n;
  };
  const B = fresh();
  const hdr = B.hdr.value >>> 2;
  const u8 = () => new Uint8Array(B.memory.buffer);
  const setSp = (v) => (new Int32Array(B.memory.buffer)[hdr] = v);
  let sp = new Int32Array(B.memory.buffer)[hdr];
  let limit = 0;
  let rb = B["test:rb"].value >>> 0;
  const frames = [];
  const fill = (b, e, f) => {
    const m = u8();
    for (let a = b; a < e; a++) m[a] = (a * 7 + f) & 255;
  };
  const frameOk = ([b, e, f]) => {
    const m = u8();
    for (let a = b; a < e; a++) if (m[a] !== ((a * 7 + f) & 255)) return false;
    return true;
  };
  const live = new Set();
  const slots = [];
  const at = new Map();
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
  for (let step = 1; step <= 8000; step++) {
    const k = rand(10);
    if (k < 2) {
      const size = rand(4) === 0 ? 1 + rand(300_000) : 1 + rand(2000);
      const end = sp + size;
      if (end > limit) limit = B.sreserve(end) >>> 0;
      assert.ok(limit >= end, `limit ${limit} below the stack's end ${end}`);
      const f = rand(256);
      fill(sp, end, f);
      frames.push([sp, end, f]);
      sp = end;
      setSp(sp);
    } else if (k < 3 && frames.length) {
      sp = frames.splice(frames.length - 1 - rand(frames.length))[0][0];
      setSp(sp);
    } else if (k < 7 || slots.length === 0) {
      const n = rand(3) ? 1 : 1 + rand(300);
      const b = B.talloc(n);
      for (let s = b; s < b + n; s++) {
        assert.ok(!live.has(s), `slot ${s} handed out twice`);
        at.set(s, slots.length);
        slots.push(s);
        live.add(s);
      }
    } else {
      const s = slots[rand(slots.length)];
      let n = 1;
      const max = 1 + rand(50);
      while (n < max && live.has(s + n)) n++;
      free(s, n);
    }
    const now = B["test:rb"].value >>> 0;
    assert.ok(now >= rb, "the records moved down");
    rb = now;
    assert.ok(limit <= rb, "the cached limit is past the records");
    assert.ok(rb >= sp, "the stack reaches the records");
    if (step % 400 === 0) {
      checkTable(B, live);
      assert.ok(frames.every(frameOk), "a scratch frame changed");
    }
  }
  checkTable(B, live);
  assert.ok(frames.every(frameOk), "a scratch frame changed");
}
for (let seed = 1; seed <= 8; seed++) random(seed);

console.log("ok");
