import { assert, lang, bridge, another, collect, trap } from "./harness.mjs";
import { env } from "./env.mjs";

// Each import does what the host's `act` says: call the language back, or
// fail on its own.
class Host {}
for (const m of ["each", "soon", "chain", "name"]) {
  Host.prototype[m] = function (cb) {
    return this.act(cb);
  };
}
globalThis.Host = Host;
const KEYS = ["Host#each(fn(u32))", "Host#soon(fn(u32))", "Host#chain(fn(u32)->future<u32>)", "Host#name()"];

const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
let L;
let callback = () => {};
let dropping = () => {};
let after = 0;
const impl = {
  "tw:call:fn(u32)": () => callback(),
  "tw:drop:fn(u32)": () => dropping(),
  "tw:call:fn(u32)->future<u32>": () => callback(),
  "tw:drop:fn(u32)->future<u32>": () => {},
  // Calls the import `how` names, and counts running on past it.
  "app.run(Host,u32)": (h, how) => {
    L.call(KEYS[how], h, ...(how < 3 ? [env] : []));
    after++;
    return 1;
  },
  "app.ping()": () => 7,
  "app.all(arr<str>)": () => 0,
  "app.both(str,u32)": () => 0,
};
// A language instance over a bridge of its own.
const start = async (m) => {
  L = lang(m.instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }), {}, m.tableLive);
  callback = () => {};
  after = 0;
  return m.app;
};

let app = await start(await bridge());
const h = new Host();
const back = (cb) => cb(1);
// The profile: a tag under `throws = tag`, a leading status under
// `throws = status`, and the termination flag where it's on.
const tag = L.ex["tag:err"];
h.act = back;
const status = L.call(KEYS[0], h, env) === 0;
const flag = L.ex["tw:terminated"] !== undefined;
// With a memory the flag is the address of a state byte (8, in the test
// runtime), without one the state itself.
const state = () => {
  const g = L.ex["tw:terminated"];
  return g.value === 8 ? L.u8()[8] : g.value;
};
const terminated = () => {
  assert.throws(() => app.ping(), (e) => e instanceof Error && e.message === "Module terminated");
  if (flag) assert.equal(state(), 1);
};
const deep = () => deep();
let stale;
try {
  trap();
} catch (e) {
  stale = e;
}

// What the host itself throws is an error like any other, whatever it is:
// its own stack exhausted, a `RuntimeError` it makes, the trap of a module
// of its own, or one it caught earlier. An import with `throws` maps it to
// its tag. Under `throws = js` and `throws = status` the handler is Wasm's:
// what it can't catch (`uncatchable`) unwinds, and the rest is the
// language's to read.
const maps = (act, arm, message, raw, uncatchable) => {
  h.act = act;
  L.balanced(() => {
    if (status && !uncatchable) return assert.equal(L.call(KEYS[0], h, env), 1);
    let caught;
    try {
      L.call(KEYS[0], h, env);
    } catch (e) {
      caught = e;
    }
    if (!tag) return assert.ok(raw(caught), `${caught}`);
    assert.ok(caught instanceof WebAssembly.Exception && caught.is(tag), `${caught}`);
    assert.deepEqual([caught.getArg(tag, 0), L.message(caught, tag)], [arm, message]);
  });
};
maps(deep, 1, "Maximum call stack size exceeded", (e) => e instanceof RangeError, true);
maps(trap, -1, "unreachable", (e) => e instanceof WebAssembly.RuntimeError, true);
const made = new WebAssembly.RuntimeError("made");
const throws = (e) => () => {
  throw e;
};
maps(throws(made), -1, "made", (e) => e === made, false);
maps(throws(stale), -1, "unreachable", (e) => e === stale, true);
// One without `throws` folds it into its future, a revoked Proxy too.
const { proxy, revoke } = Proxy.revocable({}, {});
revoke();
for (const act of [deep, trap, throws(made), throws(stale), throws(proxy)]) {
  h.act = act;
  const r = L.balanced(() => L.call(KEYS[1], h, env));
  if (status) assert.equal(r[0], 0);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(L.call("future:state", status ? r[1] : r), 2);
}
// The instance is as it was.
assert.equal(flag ? state() : 0, 0);
assert.equal(app.ping(), 7);
h.act = back;
assert.equal(L.balanced(() => app.run(h, 0)), 1);
assert.equal(after, 1);

// A callback that traps, or exhausts the stack, unwinds its own entry with
// what Wasm can't catch, which terminates the instance. The import it was
// called under then rethrows it as it is, with `throws` or folding, so the
// export that called the import doesn't run on, and no entry is entered
// again.
let thrown;
const keeping = (f) => () => {
  try {
    f();
  } catch (e) {
    thrown = e;
    throw e;
  }
};
for (const how of [0, 1]) {
  for (const fails of [trap, deep]) {
    app = await start(await another());
    callback = keeping(fails);
    assert.throws(() => app.run(h, how), (e) => e === thrown);
    assert.equal(after, 0);
    terminated();
  }
}

// A callback returning a future folds what unwinds it into its promise,
// and the instance is terminated all the same.
app = await start(await another());
callback = trap;
assert.equal(app.run(h, 2), 1);
assert.equal(after, 1);
terminated();

// An entry refused writes the flag again: the bridge's own state stands
// where that write was lost.
if (flag) {
  const g = L.ex["tw:terminated"];
  if (g.value === 8) L.u8()[8] = 0;
  else g.value = 0;
  terminated();
}

// Mapping an error reads it under guards of its own, which swallow what a
// read throws. A read that calls the language back, which traps, terminates
// the instance, so the import throws what its call threw, unmapped.
if (tag) {
  app = await start(await another());
  callback = trap;
  const e = {
    get message() {
      this.cb(1);
      return "x";
    },
  };
  h.act = (cb) => {
    e.cb = cb;
    throw e;
  };
  assert.throws(() => app.run(h, 0), (x) => x === e);
  assert.equal(after, 0);
  terminated();
}

// So does a trap in the language's `tw:realloc`, as a result lowers.
app = await start(await another());
h.act = () => "v";
const before = L.live().allocations;
const lowered = L.call(KEYS[3], h);
const trapped = (e) => e instanceof WebAssembly.RuntimeError && e.message === "unreachable";
if (L.live().allocations > before) {
  assert.equal(L.takeStr(...lowered.slice(-2)), "v");
  L.ex["test:failing"].value = 1;
  assert.throws(() => app.run(h, 3), trapped);
  assert.equal(after, 0);
  terminated();

  // And in the one the bridge module calls for a list's strings, the
  // second allocation here.
  app = await start(await another());
  assert.equal(app.all(["a", "b"]), 0);
  L.ex["test:failing"].value = 2;
  assert.throws(() => app.all(["a", "b"]), trapped);
  terminated();

  // A trap in `tw:free` is swallowed where a failed conversion's
  // allocations are released: the instance is terminated all the same.
  app = await start(await another());
  L.ex["test:failing:free"].value = 1;
  assert.throws(() => app.both("abc", "x"), TypeError);
  terminated();
}

// And a trap in a finalizer's drop.
if (L.ex["tw:drop:fn(u32)"]) {
  await collect();
  app = await start(await another());
  h.act = () => {};
  L.call(KEYS[0], h, env);
  // Any instance's handle may be finalized here, each drop trapping.
  const uncaught = [];
  const seen = (e) => uncaught.push(e);
  process.on("uncaughtException", seen);
  dropping = trap;
  await collect();
  dropping = () => {};
  process.off("uncaughtException", seen);
  assert.ok(uncaught.length > 0 && uncaught.every(trapped));
  terminated();
}

// An export called before its bridge is instantiated unwinds nothing of
// the language's.
{
  const m = await another();
  assert.throws(() => m.app.ping(), TypeError);
  app = await start(m);
  assert.equal(app.ping(), 7);
  assert.equal(flag ? state() : 0, 0);
}

console.log("ok");
