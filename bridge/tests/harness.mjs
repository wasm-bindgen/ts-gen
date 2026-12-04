// Test helpers over a language module built from tests/runtime.wat.
import assert from "node:assert/strict";
import fs from "node:fs";

export { assert };

// A trap, of a module of its own: `(func (export "trap") unreachable)`.
const TRAP = [
  ...[0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0],
  ...[7, 8, 1, 4, 116, 114, 97, 112, 0, 0, 10, 5, 1, 3, 0, 0, 11],
];
export const trap = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(TRAP))).exports.trap;

// The fixture's bridge.js, imported once the test has set its globals; its
// `tableLive()` counts the live table slots.
let tableLive = () => 0;
export async function bridge() {
  const m = await import("./bridge.js");
  tableLive = m.tableLive;
  return m;
}

// A further copy of the fixture's bridge.js, a bridge of its own: a test
// that terminates one instance goes on with another. Its `lang` takes the
// copy's `tableLive`.
let copies = 0;
export function another() {
  return import(`./bridge.js?${++copies}`);
}

// A twin's `twin.json` (bridge.rs): each union's spelling, with the name of
// the enum the test was written over.
const renames = fs.existsSync("twin.json") ? JSON.parse(fs.readFileSync("twin.json", "utf8")) : [];
const renamed = (s) => renames.reduce((s, [from, to]) => s.replaceAll(from, to), s);

export function throwsType(f, re) {
  assert.throws(f, (e) => e instanceof TypeError && (!re || re.test(renamed(e.message))));
}

// `names` maps renamed protocol exports (`{ "tw:free": "__free" }`). The
// runtime re-exports the bridge's table as `test:table`, and its allocator
// as `test:talloc` and `test:tfree`. `live` counts the table's live slots.
export function lang(instance, names = {}, live = tableLive) {
  const ex = instance.exports;
  const memory = () => ex[names.memory ?? "memory"];
  const free = (...a) => ex[names["tw:free"] ?? "tw:free"](...a);
  const wide = typeof ex["test:bytes"]() === "bigint";
  const P = (n) => (wide ? BigInt(n) : n);
  const N = (n) => Number(n);
  const te = new TextEncoder();
  const td = new TextDecoder();
  // The bridge fills the table constants at instantiation (IR.md §14).
  const table = ex["test:table"];
  if (table) {
    const c = ex["test:const_base"].value;
    assert.deepEqual([0, 1, 2, 3].map((i) => table.get(c + i)), [undefined, null, true, false]);
  }
  // Under `refs = index` a tag's message is a table slot (IR.md §13).
  const index = ex["test:index"] !== undefined;
  const L = {
    ex,
    wide,
    P,
    // A tag's message, taking its slot when it's in one.
    message(e, tag) {
      const m = e.getArg(tag, 1);
      return index ? ex["test:take"](m) : m;
    },
    // A tag's payload `[arm, message]`, with the message in a new slot.
    payload(arm, m) {
      return [arm, index ? ex["test:put"](m) : m];
    },
    call(key, ...args) {
      const f = ex["call:" + key] ?? ex[Object.keys(ex).find((k) => renamed(k) === "call:" + key)];
      if (!f) throw new Error(`no forwarder for ${key}`);
      return f(...args);
    },
    u8: () => new Uint8Array(memory().buffer),
    dv: () => new DataView(memory().buffer),
    alloc(size, align = 1) {
      return N(ex["test:alloc"](P(align), P(Math.max(size, 1))));
    },
    // A UTF-8 string in memory the language owns: `[ptr, len]` wire values.
    str(s) {
      const b = te.encode(s);
      const p = L.alloc(b.length);
      L.u8().set(b, p);
      return [P(p), P(b.length)];
    },
    bytes(b, align = 1) {
      const u = new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
      const p = L.alloc(u.length, align);
      L.u8().set(u, p);
      return P(p);
    },
    // A UTF-8 string the language allocates and hands over, as a result.
    own(s) {
      const b = te.encode(s);
      if (b.length === 0) return [P(1), P(0)];
      const p = N(ex[names["tw:realloc"] ?? "tw:realloc"](P(0), P(0), P(1), P(b.length)));
      L.u8().set(b, p);
      return [P(p), P(b.length)];
    },
    readStr(p, len) {
      return td.decode(L.u8().slice(N(p), N(p) + N(len)));
    },
    // Takes ownership of a result allocation: reads it and frees it.
    take(p, len, size = 1, align = 1) {
      const n = N(len) * size;
      const out = L.u8().slice(N(p), N(p) + n);
      if (n > 0) free(P(p), P(n), P(align));
      return out;
    },
    takeStr(p, len) {
      return td.decode(L.take(p, len));
    },
    live() {
      return { allocations: ex["test:live"](), bytes: N(ex["test:bytes"]()), slots: live() };
    },
    // Asserts that `f` leaves no allocation behind.
    balanced(f) {
      const before = L.live();
      const r = f();
      assert.deepEqual(L.live(), before);
      return r;
    },
    throwsType,
  };
  return L;
}

// The table allocator's invariants (IR.md §14), on a bridge module whose
// records are exported (a fixture's `introspect`): `[rb + slot * 12, +12)`
// of its `memory`, where `rb` is `test:rb`, is the slot's tag (-1 live, -2
// on the quick list, a free block's size at its first and last slot, 0
// inside one), then `next` and `prev`; class `c`'s free list head is at
// `rb + c * 4`. The records cover `[0, test:tcap)` (`test:rlen` bytes, or
// none), and the memory past them is zero. `live` is the set of slots the
// test holds.
export function checkTable(B, live) {
  const heap = B.heap_base.value;
  const rb = B["test:rb"].value;
  assert.equal(rb % 4, 0);
  const m = new Int32Array(B.memory.buffer);
  const am = m.subarray(rb >>> 2);
  const tab = B.ttable;
  const size = B["test:tcap"].value;
  const rlen = B["test:rlen"].value;
  assert.ok(size <= tab.length);
  assert.ok(rlen === 0 || rlen === size * 12, `${rlen} bytes of records for ${size} slots`);
  const bytes = new Uint8Array(B.memory.buffer);
  assert.ok(rb + rlen <= bytes.length, "the records fit");
  const dirty = bytes.subarray(rb + rlen).findIndex((b) => b !== 0);
  assert.equal(dirty, -1, `byte ${rb + rlen + dirty} past the records isn't zero`);
  const tag = (s) => am[s * 3];
  const blocks = new Map();
  let quick = 0;
  let afterBlock = false;
  for (let s = heap; s < size; ) {
    const t = tag(s);
    if (live.has(s)) {
      assert.equal(t, -1, `live slot ${s}`);
      afterBlock = false;
      s++;
      continue;
    }
    assert.equal(tab.get(s), null, `free slot ${s} holds a value`);
    if (t === -2) {
      quick++;
      afterBlock = false;
      s++;
      continue;
    }
    assert.ok(t > 0 && s + t <= size, `free slot ${s} has tag ${t}`);
    assert.ok(!afterBlock, `free blocks meet at ${s}`);
    assert.equal(tag(s + t - 1), t, `block ${s}'s end`);
    for (let i = s + 1; i < s + t - 1; i++) {
      assert.equal(tag(i), 0, `inside block ${s}`);
      assert.ok(!live.has(i));
      assert.equal(tab.get(i), null);
    }
    blocks.set(s, t);
    afterBlock = true;
    s += t;
  }
  for (const s of live) assert.ok(s < size, `live slot ${s} past the table`);
  const mask = B["test:mask"].value;
  let listed = 0;
  for (let c = 0; c < 32; c++) {
    let s = am[c];
    assert.equal((mask >>> c) & 1, s ? 1 : 0, `mask bit ${c}`);
    let prev = 0;
    while (s) {
      const t = blocks.get(s);
      assert.ok(t !== undefined, `class ${c} lists ${s}, which isn't a block`);
      assert.equal(31 - Math.clz32(t), c, `block ${s} of ${t} in class ${c}`);
      assert.equal(am[s * 3 + 2], prev, `block ${s}'s prev`);
      listed++;
      prev = s;
      s = am[s * 3 + 1];
    }
  }
  assert.equal(listed, blocks.size, "every free block is listed once");
  let q = 0;
  for (let s = B["test:qhead"].value; s; s = am[s * 3 + 1]) {
    assert.equal(tag(s), -2, `quick slot ${s}`);
    assert.ok(++q <= quick, "the quick list cycles");
  }
  assert.equal(q, quick);
  assert.equal(B.tlive(), live.size);
}

// Ticks until finalizers have run after a full GC.
export async function collect() {
  for (let i = 0; i < 4; i++) {
    globalThis.gc();
    await new Promise((r) => setTimeout(r, 0));
  }
}
