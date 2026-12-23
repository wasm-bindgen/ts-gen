import { assert, bridge } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
    this.rejecters = [];
    this.pokes = 0;
  }
  later() {
    return (
      this.shared ??
      new Promise((resolve, reject) => {
        this.resolvers.push(resolve);
        this.rejecters.push(reject);
      })
    );
  }
  poke() {
    return this.onPoke?.(this.pokes++) ?? 0;
  }
  fail() {
    throw new Error("failed");
  }
}
globalThis.Api = Api;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const instance = instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const sp = instance.exports.__stack_pointer;
const top = sp.value;
// What `work(id)` returns when its frame is as it wrote it.
const intact = (id, state = 1) => id * 4096 * 10 + state;
const settle = (api, i = 0) => api.resolvers[i](0);

// Calls parked at once resume in the order their futures settle, each on
// the frames it left: a parked call's are off the stack, so each call
// starts from the top.
{
  const apis = [new Api(), new Api(), new Api()];
  const calls = apis.map((api, i) => app.work(i + 1, api, 1));
  assert.equal(sp.value, top);
  for (const i of [1, 2, 0]) {
    settle(apis[i]);
    assert.equal(await calls[i], intact(i + 1));
    assert.equal(sp.value, top);
  }
}

// Calls resumed in one microtask checkpoint, on futures settled together
// and on one future.
{
  const apis = [new Api(), new Api(), new Api(), new Api()];
  const calls = apis.map((api, i) => app.work(i + 1, api, 2));
  for (const api of apis.toReversed()) settle(api);
  await new Promise((r) => setTimeout(r));
  for (const api of apis) settle(api, 1);
  assert.deepEqual(await Promise.all(calls), [1, 2, 3, 4].map((id) => intact(id)));
  const shared = new Api();
  let resolve;
  shared.shared = new Promise((r) => (resolve = r));
  const parked = [5, 6, 7].map((id) => app.work(id, shared, 1));
  resolve(0);
  assert.deepEqual(await Promise.all(parked), [5, 6, 7].map((id) => intact(id)));
  assert.equal(sp.value, top);
}

// A call entered under a synchronous one, which returns while it's
// parked: a later call writes where its frames were, and it resumes on
// them all the same. Its first suspension leaves the stack to its
// caller, and a later one leaves it empty.
{
  const outer = new Api();
  const inner = new Api();
  let call;
  outer.onPoke = () => {
    call = app.work(8, inner, 2);
    assert.equal(sp.value, top - 1024);
  };
  assert.equal(app.outer(outer), 0x11 * 1024);
  assert.equal(sp.value, top);
  app.dirty();
  settle(inner);
  await new Promise((r) => setTimeout(r));
  assert.equal(inner.resolvers.length, 2);
  assert.equal(sp.value, top);
  app.dirty();
  settle(inner, 1);
  assert.equal(await call, intact(8));
  assert.equal(sp.value, top);
}

// A call that never suspends leaves the stack where it found it, with
// its caller's frames under it or none, and so does one that's unwound
// before it suspends.
{
  const outer = new Api();
  const calls = [];
  outer.onPoke = () => {
    calls.push(app.work(9, new Api(), 0), app.leak(new Api(), 0));
    assert.equal(sp.value, top - 1024);
  };
  assert.equal(app.outer(outer), 0x11 * 1024);
  assert.equal(await calls[0], intact(9, 0));
  await assert.rejects(calls[1]);
  await assert.rejects(app.leak(new Api(), 0));
  assert.equal(sp.value, top);
}

// A call entered by a resumed one, which is parked again first.
{
  const outer = new Api();
  const inner = new Api();
  let call;
  outer.onPoke = (n) => {
    if (n === 1) call = app.work(10, inner, 1);
  };
  const first = app.work(11, outer, 2);
  settle(outer);
  await new Promise((r) => setTimeout(r));
  assert.equal(sp.value, top);
  settle(inner);
  assert.equal(await call, intact(10));
  settle(outer, 1);
  assert.equal(await first, intact(11));
  assert.equal(sp.value, top);
}

// A resumed call that returns leaves the stack empty, though it was
// entered under a caller and another call was entered and parked in it
// since.
{
  const outer = new Api();
  const api = new Api();
  const inner = new Api();
  let first;
  let call;
  outer.onPoke = () => {
    first = app.work(17, api, 1);
  };
  api.onPoke = (n) => {
    if (n === 1) call = app.work(18, inner, 1);
  };
  assert.equal(app.outer(outer), 0x11 * 1024);
  settle(api);
  assert.equal(await first, intact(17));
  assert.equal(sp.value, top);
  settle(inner);
  assert.equal(await call, intact(18));
  assert.equal(sp.value, top);
}

// A rejected future resumes its suspension as a fulfilled one does.
{
  const api = new Api();
  const call = app.work(12, api, 1);
  api.rejecters[0](new Error("no"));
  assert.equal(await call, intact(12, 2));
  assert.equal(sp.value, top);
}

// A suspension that throws leaves the stack as it was: outside a
// promising call, and in one reached through JS.
{
  assert.equal(app.stuck(new Api()), 0x22 * 1024);
  assert.equal(sp.value, top);
  const api = new Api();
  let stuck;
  api.onPoke = (n) => {
    if (n === 1) stuck = app.stuck(new Api());
  };
  const call = app.work(13, api, 1);
  settle(api);
  assert.equal(await call, intact(13));
  assert.equal(stuck, 0x22 * 1024);
  assert.equal(sp.value, top);
}

// A call unwound once it has resumed empties the stack.
{
  const api = new Api();
  const call = app.leak(api, 1);
  settle(api);
  await assert.rejects(call);
  assert.equal(sp.value, top);
}

// A callback returning a future is such a call too.
{
  const api = new Api();
  const call = app.cb(14)(api);
  assert.equal(sp.value, top);
  app.dirty();
  settle(api);
  assert.equal(await call, intact(14));
}

// The frames are kept as a copy, which the memory's growth leaves alone.
{
  const api = new Api();
  const call = app.work(15, api, 1);
  app.grow();
  app.dirty();
  settle(api);
  assert.equal(await call, intact(15));
  assert.equal(sp.value, top);
}

// Once the instance has terminated a parked call stays parked, and its
// frames are dropped with it.
{
  const api = new Api();
  const call = app.work(16, api, 1);
  assert.throws(() => app.boom(), WebAssembly.RuntimeError);
  settle(api);
  await assert.rejects(call, /Module terminated/);
  assert.equal(sp.value, top);
}
console.log("done");
