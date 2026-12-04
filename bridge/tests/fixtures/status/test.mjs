import { assert, bridge, another, lang, trap } from "./harness.mjs";

class Probe {
  get() {
    if (this.thrown) throw this.thrown;
    return this.next;
  }
  size() {
    if (this.thrown) throw this.thrown;
    return this.next;
  }
  name() {
    if (this.thrown) throw this.thrown;
    return this.next;
  }
  me() {
    if (this.thrown) throw this.thrown;
    return this;
  }
  touch() {
    if (this.thrown) throw this.thrown;
  }
  on(cb) {
    this.cb = cb;
  }
  later() {
    throw this.thrown;
  }
}
globalThis.Probe = Probe;
globalThis.Base = class Base {
  constructor() {
    if (Base.fail) throw boom;
  }
};

const boom = new Error("boom");
const { instantiate, app, Item, spillEmpty } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));

let L;
const call = (k, ...a) => L.call(k, ...a);
const impl = {
  // A declared error goes through `set:E`, as under `throws = js`.
  "app.lookup(u32)": (k) => {
    if (k === 1) return 10;
    // The last error set is the one thrown.
    if (k === 5) call("err:set:", boom);
    call("err:set:KvError", 2, `no ${k}`);
    if (k === 6) call("err:set:", boom);
    // Reentrant calls, one that fails, leave this call's error pending.
    if (k === 3) {
      assert.deepEqual(call("call:fn(u32)->u32", () => app.lookup(1), 0), [0, 10]);
      assert.deepEqual(call("call:fn(u32)->u32", () => app.lookup(2), 0), [2, 0]);
      assert.equal(call("err:get:").message, "no 2");
    }
    // The error is made when it's thrown: here by a replaced class.
    if (k === 4) globalThis.DOMException = Made;
    return 0;
  },
  // An exception an import reported is rethrown as itself with `set:`.
  "app.run(Probe,u32)": (p, x) => {
    const [st, v] = call("Probe#size()", p);
    if (st !== 0) {
      call("err:set:", call("err:get:"));
      return 0;
    }
    return v + x;
  },
  // Holds the exception `p` reports while a reentrant call handles its
  // own, then rethrows its own.
  "app.keep(Probe,Probe,u32)": (p, q, how) => {
    assert.equal(call("Probe#size()", p)[0], 2);
    call("call:fn(u32)->u32", () => {
      try {
        app.swallow(q, how);
      } catch {}
      return 0;
    }, 0);
    call("err:set:", null);
    return 0;
  },
  // Handles the exception `q` reports, or rethrows it (`how` 1).
  "app.swallow(Probe,u32)": (q, how) => {
    assert.equal(call("Probe#size()", q)[0], 2);
    if (how === 1) call("err:set:", null);
    return 0;
  },
  // Leaves the spill dirty under `results = single`.
  "app.count(u32)": (x) => {
    L.ex["test:push:i32"]?.(x);
    return x;
  },
  // An entry starts with nothing kept.
  "app.fresh()": () => (call("err:get:") === null ? 1 : 0),
  "app.bare()": () => {
    call("err:set:", null);
    return 0;
  },
  // A pending error's ignored result is still the bridge's to free.
  "app.echo(Probe,u32)": (p, fail) => {
    if (fail) call("err:set:KvError", 2, "echo");
    return p;
  },
  "app.pair(Probe)": (p) => [1, p],
  "tw:call:fn(u32)->u32": (env, x) => x + env,
  "tw:drop:fn(u32)->u32": () => {},
  "Item.new(u32)": (self, x) => x,
  "tw:drop:Item": () => {},
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const idle = () => {
  assert.deepEqual(L.live(), { allocations: 0, bytes: 0, slots: 0 });
  if (spillEmpty) assert.equal(spillEmpty(), true);
};
class Made {
  constructor() {
    throw made;
  }
}
const made = new Error("made");
const Original = globalThis.DOMException;
const p = new Probe();
const missing = new DOMException("missing", "NotFoundError");

// A call that returns leads with status 0.
p.next = [3, 1.5];
assert.deepEqual(call("Probe#get(u32)", p, 1), [0, 3, 1.5]);
p.next = 7;
assert.deepEqual(call("Probe#size()", p), [0, 7]);
assert.deepEqual(call("Probe#me()", p), [0, p]);
assert.equal(call("Probe#touch()", p), 0);
idle();

// Status 1: the declared error, read with `("tw:err", E)`. Every other
// result is zero. The exception is kept until the next nonzero status
// replaces it: reading it doesn't.
p.thrown = missing;
assert.deepEqual(call("Probe#get(u32)", p, 1), [1, 0, 0]);
assert.deepEqual(call("err:KvError"), [2, "missing"]);
assert.equal(call("err:get:"), missing);
p.thrown = new TypeError("t");
assert.deepEqual(call("Probe#get(u32)", p, 1), [1, 0, 0]);
assert.deepEqual(call("err:KvError"), [1, "t"]);
// A validation failure is a `TypeError` like any other.
p.thrown = null;
p.next = ["x", 1.5];
assert.deepEqual(call("Probe#get(u32)", p, 1), [1, 0, 0]);
assert.equal(call("err:KvError")[0], 1);
idle();

// An arm's test that throws doesn't match, and falls through to the
// fallback.
p.thrown = Object.create(DOMException.prototype, {
  name: {
    get() {
      throw boom;
    },
  },
});
assert.equal(call("Probe#get(u32)", p, 1)[0], 1);
assert.equal(call("err:KvError")[0], -1);
p.thrown = new Proxy(
  {},
  {
    getPrototypeOf() {
      throw boom;
    },
  },
);
assert.equal(call("Probe#get(u32)", p, 1)[0], 1);
assert.equal(call("err:KvError")[0], -1);
idle();

// Status 2: no `throws`, so the original exception, taken with
// `("tw:err", "")`.
p.thrown = boom;
assert.deepEqual(call("Probe#size()", p), [2, 0]);
assert.equal(call("err:get:"), boom);
p.thrown = null;
p.next = 4;
assert.deepEqual(call("Probe#size()", p), [0, 4]);
assert.equal(call("err:get:"), boom);
p.thrown = boom;
assert.deepEqual(call("Probe#me()", p), [2, null]);
assert.equal(call("err:get:"), boom);
assert.equal(call("Probe#touch()", p), 2);
assert.equal(call("err:get:"), boom);
assert.deepEqual(call("Probe#name()", p), [2, 0, 0]);
assert.equal(call("err:get:"), boom);
p.thrown = null;
p.next = "x";
assert.deepEqual(call("Probe#size()", p), [2, 0]);
assert.ok(call("err:get:") instanceof TypeError);
// A string result that fails validation allocates nothing.
p.next = 42;
assert.deepEqual(call("Probe#name()", p), [2, 0, 0]);
assert.ok(call("err:get:") instanceof TypeError);
p.next = "abc";
const [st, ptr, len] = call("Probe#name()", p);
assert.equal(st, 0);
assert.equal(L.takeStr(ptr, len), "abc");
idle();

// A JS function the language calls, and an unbox, checked or not, report
// a status; a box can't throw, so it doesn't.
assert.deepEqual(call("call:fn(u32)->u32", (x) => x * 2, 4), [0, 8]);
assert.deepEqual(
  call("call:fn(u32)->u32", () => {
    throw boom;
  }, 4),
  [2, 0],
);
assert.equal(call("err:get:"), boom);
assert.deepEqual(call("unbox:u32", 5), [0, 5]);
assert.deepEqual(call("unbox:u32", "x"), [2, 0]);
assert.ok(call("err:get:") instanceof TypeError);
// An unchecked unbox runs a `valueOf`.
const bad = {
  valueOf() {
    throw boom;
  },
};
assert.deepEqual(call("unboxUnchecked:u32", 5), [0, 5]);
assert.deepEqual(call("unboxUnchecked:u32", bad), [2, 0]);
assert.equal(call("err:get:"), boom);
assert.equal(call("box:u32", 5), 5);
// So do an array's reads, a future's, and a construction.
assert.deepEqual(call("arr:len", [1, 2]), [0, 2]);
const proxy = new Proxy([], {
  get() {
    throw boom;
  },
});
assert.deepEqual(call("arr:len", proxy), [2, 0]);
assert.equal(call("err:get:"), boom);
assert.deepEqual(call("arr:get<u32>", [1, 2], 1), [0, 2]);
assert.deepEqual(call("arr:get<u32>", [1, "x"], 1), [2, 0]);
assert.ok(call("err:get:") instanceof TypeError);
// A future read declares `err`: its failures are status 1.
assert.deepEqual(call("future:get<u32>", {}), [1, 0, 0]);
assert.ok(call("err:get:") instanceof TypeError);
const [nst, item] = call("new:Item.new(u32)", 1);
assert.deepEqual([nst, item instanceof Item], [0, true]);
Base.fail = true;
assert.deepEqual(call("new:Item.new(u32)", 2), [2, null]);
assert.equal(call("err:get:"), boom);
Base.fail = false;
// A future-returning import reports nothing: what it throws is its
// future's rejection.
p.thrown = boom;
const [lst, later] = call("Probe#later()", p);
p.thrown = null;
await new Promise((r) => setTimeout(r, 0));
assert.deepEqual([lst, call("future:state", later)], [0, 2]);
// A trampoline is an entry, which the language never throws from.
call("Probe#on(fn(u32)->u32)", p, 100);
assert.equal(p.cb(5), 105);
idle();

// Exports: a pending error replaces the results.
assert.equal(app.lookup(1), 10);
assert.throws(
  () => app.lookup(2),
  (e) => e instanceof DOMException && e.name === "NotFoundError" && e.message === "no 2",
);
assert.equal(app.lookup(1), 10);
p.next = 4;
assert.equal(app.run(p, 1), 5);
p.thrown = boom;
assert.throws(() => app.run(p, 1), (e) => e === boom);
p.thrown = null;
assert.equal(app.run(p, 1), 5);
idle();

// References cross in both directions, a pending error's too.
assert.equal(app.echo(p, 0), p);
assert.throws(() => app.echo(p, 1), (e) => e instanceof DOMException && e.message === "echo");
assert.deepEqual(app.pair(p), [1, p]);
idle();

// A reentrant call keeps the enclosing call's error pending.
assert.throws(() => app.lookup(3), (e) => e instanceof DOMException && e.message === "no 3");
assert.equal(app.lookup(1), 10);
assert.throws(() => app.lookup(5), (e) => e instanceof DOMException && e.message === "no 5");
assert.throws(() => app.lookup(6), (e) => e === boom);
// What making the error throws is thrown in its place.
assert.throws(() => app.lookup(4), (e) => e === made);
globalThis.DOMException = Original;
idle();

// The kept exception is the entry's own: a reentrant call's doesn't
// replace it, and a new entry starts with none.
const foreignF = new WebAssembly.Exception(new WebAssembly.Tag({ parameters: [] }), []);
const b2 = new Error("b2");
for (const how of [0, 1]) {
  p.thrown = foreignF;
  const q = new Probe();
  q.thrown = b2;
  assert.throws(() => app.keep(p, q, how), (e) => e === foreignF);
}
p.thrown = boom;
assert.deepEqual(call("Probe#size()", p), [2, 0]);
assert.equal(app.fresh(), 1);
p.thrown = null;
idle();

// A foreign Wasm exception never reaches the language: it reads as null,
// and `set:` with null rethrows it as itself.
const tag = new WebAssembly.Tag({ parameters: ["i32"] });
const foreign = new WebAssembly.Exception(tag, [7]);
p.thrown = foreign;
assert.deepEqual(call("Probe#size()", p), [2, 0]);
assert.equal(call("err:get:"), null);
assert.throws(() => app.run(p, 1), (e) => e === foreign);
// So is a JS exception, once taken.
p.thrown = boom;
assert.throws(() => app.run(p, 1), (e) => e === boom);
p.thrown = null;
assert.equal(app.run(p, 1), 5);
idle();

// Under `results = single` the spill is checked before the call: a fault
// is a fault, not a status.
if (L.ex["test:push:i32"]) {
  L.ex["test:push:i32"](1);
  assert.throws(() => call("Probe#size()", p), (e) => e instanceof TypeError && /left unread/.test(e.message));
  assert.equal(spillEmpty(), true);
  assert.deepEqual(call("Probe#size()", p), [0, 4]);
  // An entry checks it on its way out too.
  assert.throws(() => app.count(3), (e) => e instanceof TypeError && /left unread/.test(e.message));
  assert.equal(spillEmpty(), true);
} else {
  assert.equal(app.count(3), 3);
}

// The trap of a module of the host's own is its future's rejection like
// any other throw.
p.later = trap;
{
  const [st, f] = call("Probe#later()", p);
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual([st, call("future:state", f)], [0, 2]);
}
delete p.later;

// Terminated, an import that throws traps rather than report.
if (L.ex["tw:terminated"]) {
  assert.deepEqual(call("Probe#size()", p), [0, 4]);
  L.u8()[8] = 1;
  assert.deepEqual(call("Probe#size()", p), [0, 4]);
  p.thrown = boom;
  assert.throws(() => call("Probe#size()", p), WebAssembly.RuntimeError);
  p.thrown = foreign;
  assert.throws(() => call("Probe#size()", p), WebAssembly.RuntimeError);
}

// So it does once an entry has trapped, here rethrowing with none kept:
// that terminates the instance in every profile (§15), and no entry is
// entered again.
{
  const m = await another();
  L = lang(m.instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }), {}, m.tableLive);
  assert.equal(m.app.fresh(), 1);
  assert.throws(() => m.app.bare(), WebAssembly.RuntimeError);
  assert.throws(() => m.app.fresh(), (e) => e instanceof Error && e.message === "Module terminated");
  p.thrown = null;
  assert.deepEqual(call("Probe#size()", p), [0, 4]);
  p.thrown = boom;
  assert.throws(() => call("Probe#size()", p), WebAssembly.RuntimeError);
}

console.log("done");
