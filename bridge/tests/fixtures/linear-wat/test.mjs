import { assert, lang, collect, bridge, another, trap } from "./harness.mjs";

class Target {
  on(cb) {
    this.cb = cb;
  }
  fire(x) {
    if (this.boom) throw this.boom;
    return x * 2;
  }
  each(cb) {
    this.fail?.(cb);
    cb(1);
  }
  soon(cb) {
    this.fail?.(cb);
    cb(1);
    return Promise.resolve(7);
  }
}
globalThis.Target = Target;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const drops = () => L.ex["test:drops"]();
const t = new Target();
const start = L.live();

// Closures over environments in the language's memory.
app.listen(t, 10);
assert.equal(t.cb(5), 15);
app.listen(t, 20);
assert.equal(t.cb(1), 21);
assert.equal(L.live().allocations, start.allocations + 2);

// destroy revokes the wrapper; the language frees its environment.
const dead = t.cb;
app.forget();
assert.throws(() => dead(1), /destroyed/);
assert.equal(L.live().allocations, start.allocations + 1);

// The collected first wrapper drops its environment, once.
t.cb = null;
await collect();
assert.equal(drops(), 1);
assert.deepEqual(L.live(), start);

// An exception unwinds through the language's cleanup, which frees its
// argument too.
assert.equal(L.balanced(() => app.guarded(t, "abc")), 6);
t.boom = new RangeError("boom");
L.balanced(() => assert.throws(() => app.guarded(t, "héllo"), (e) => e === t.boom));
t.boom = null;

// An argument belongs to the language once its call is entered: it outlives
// the call, and nothing frees it until the language gives it up.
app.keep("héllo", t);
assert.equal(L.live().allocations, start.allocations + 1);
assert.equal(L.balanced(() => app.guarded(t, "abc")), 6);
assert.equal(app.kept(), "héllo");
assert.deepEqual(L.live(), start);
// Only a call that's never entered leaves them to the bridge.
L.balanced(() => L.throwsType(() => app.keep("x", {}), /Target/));

// A table range is the language's as well, cleared as it's freed: a freed
// slot roots nothing.
const picked = [new Target(), new Target()];
assert.equal(L.balanced(() => app.pick(picked, 1)), picked[1]);
const tab = L.ex["test:table"];
const cleared = () => {
  for (let i = L.ex["test:heap_base"].value; i < tab.length; i++) assert.equal(tab.get(i), null);
};
cleared();
// The bridge clears and frees the range of a call that's never made.
L.balanced(() => L.throwsType(() => app.pick(picked, "x"), /u32/));
cleared();

// What a callback throws under a call with `throws` comes back as the
// call's tag, and the language runs on from its handler: a tag of its own,
// which left it as a JS error, or a JS error that unwound it.
const resumed = () => L.ex["test:resumed"]();
const message = () => L.ex["test:message"]();
assert.equal(app.nested(t, 0), 1);
assert.equal(app.nested(t, 2), 11);
assert.equal(message(), "TypeError");
t.boom = new RangeError("boom");
assert.equal(app.nested(t, 3), 11);
assert.equal(message(), "boom");
t.boom = new DOMException("gone", "AbortError");
assert.equal(app.nested(t, 3), 9);
assert.equal(message(), "gone");
// So does whatever the host throws on its own, with no entry unwound: a
// `RuntimeError` it makes, its own stack exhausted, the trap of a module of
// its own, or one it caught earlier.
t.boom = new WebAssembly.RuntimeError("made");
assert.equal(app.nested(t, 3), 9);
assert.equal(message(), "made");
assert.equal(resumed(), 4);
const deep = () => deep();
let stale;
try {
  trap();
} catch (e) {
  stale = e;
}
t.fail = deep;
assert.equal(app.nested(t, 0), 11);
assert.equal(message(), "Maximum call stack size exceeded");
t.fail = trap;
assert.equal(app.nested(t, 0), 9);
assert.equal(message(), "unreachable");
t.fail = () => {
  throw stale;
};
assert.equal(app.nested(t, 0), 9);
assert.equal(message(), "unreachable");
t.fail = null;
assert.equal(resumed(), 7);
// Without `throws`, a synchronous throw is folded into the future's
// rejection, whatever was thrown.
assert.equal(app.folded(t, 0), 1);
assert.equal(await app.last(), 7);
assert.equal(app.folded(t, 3), 1);
await assert.rejects(app.last(), (e) => e === t.boom);
t.boom = null;
const { proxy, revoke } = Proxy.revocable({}, {});
revoke();
const trapped = (e) => e instanceof WebAssembly.RuntimeError && /unreachable/.test(e.message);
const overflowed = (e) => e instanceof RangeError;
for (const [fail, is] of [[() => { throw proxy; }, (e) => e === proxy], [trap, trapped], [deep, overflowed]]) {
  t.fail = fail;
  assert.equal(app.folded(t, 0), 1);
  assert.ok(await app.last().then(null, is));
}
t.fail = null;
assert.equal(resumed(), 12);

// A callback that traps, or exhausts the stack, unwinds its own entry with
// what Wasm can't catch, which terminates the instance (§15). The call it
// ran under then throws that as it is, neither mapped nor folded, so the
// language doesn't run on from its handler or past the call, and no entry
// is entered again.
const fresh = async () => {
  const m = await another();
  const M = lang(m.instantiate(compile("lang.wasm"), compile("bridge.wasm")), {}, m.tableLive);
  const terminated = () => {
    assert.equal(M.ex["test:resumed"](), 0);
    assert.equal(M.u8()[8], 1);
    assert.throws(() => m.app.nested(t, 0), (e) => e instanceof Error && e.message === "Module terminated");
  };
  assert.equal(M.u8()[8], 0);
  return [m.app, terminated];
};
for (const run of ["nested", "folded"]) {
  for (const [mode, is] of [[1, trapped], [4, overflowed]]) {
    const [app, terminated] = await fresh();
    assert.throws(() => app[run](t, mode), is);
    terminated();
  }
}
// Mapping an error reads it under guards of its own, which swallow what a
// read throws. A read that calls the language back, which traps, terminates
// the instance all the same: the call throws what it threw, unmapped.
{
  const [app, terminated] = await fresh();
  const e = {
    get message() {
      this.cb(1);
      return "x";
    },
  };
  t.fail = (cb) => {
    e.cb = cb;
    throw e;
  };
  assert.throws(() => app.nested(t, 1), (x) => x === e);
  terminated();
  t.fail = null;
}

// Termination: entries refuse, and finalizers skip their drops.
app.listen(t, 1);
app.terminate();
assert.throws(() => t.cb(1), /Module terminated/);
assert.throws(() => app.guarded(t, "x"), /Module terminated/);
t.cb = null;
await collect();
assert.equal(drops(), 1);
console.log("done");
