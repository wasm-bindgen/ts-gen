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
const ex = instance.exports;
const ranges = [
  [ex.arena.value, 8],
  [ex.seq.value, 4],
];
const statics = () => {
  const u8 = new Uint8Array(ex.memory.buffer);
  return ranges.map(([at, n]) => [...u8.slice(at, at + n)]);
};
const fresh = statics();
// With no call running the statics are the event loop's, which no call
// here leaves an arena in, and each arena made is released but those of
// the calls that are parked or were unwound.
const idle = (arenas = 0) => {
  assert.deepEqual(statics(), fresh);
  assert.equal(app.live(), arenas);
};
// What `work(id)` returns when its bytes are as it wrote them.
const intact = (id, state = 1) => id * 64 * 10 + state;
const settle = (api, i = 0) => api.resolvers[i](0);
const turn = () => new Promise((r) => setTimeout(r));
let lost = 0;

// A call starts on the statics the language was instantiated with, not
// on the event loop's as the first call finds them.
{
  app.mark(9);
  const api = new Api();
  const call = app.seq(1, api);
  settle(api);
  assert.equal(await call, 7001);
  app.mark(7);
  idle();
}

// Calls parked at once each have an arena of their own, and resume in
// the order their futures settle on it.
{
  const apis = [new Api(), new Api(), new Api()];
  const calls = apis.map((api, i) => app.work(i + 1, api, 1));
  idle(3);
  for (const i of [1, 2, 0]) {
    settle(apis[i]);
    assert.equal(await calls[i], intact(i + 1));
  }
  idle();
}

// Calls resumed in one microtask checkpoint, on futures settled together
// and on one future.
{
  const apis = [new Api(), new Api(), new Api(), new Api()];
  const calls = apis.map((api, i) => app.work(i + 1, api, 2));
  for (const api of apis.toReversed()) settle(api);
  await turn();
  idle(4);
  for (const api of apis) settle(api, 1);
  assert.deepEqual(await Promise.all(calls), [1, 2, 3, 4].map((id) => intact(id)));
  const shared = new Api();
  let resolve;
  shared.shared = new Promise((r) => (resolve = r));
  const parked = [5, 6, 7].map((id) => app.work(id, shared, 1));
  resolve(0);
  assert.deepEqual(await Promise.all(parked), [5, 6, 7].map((id) => intact(id)));
  idle();
}

// A call entered under a synchronous one doesn't go on in its arena,
// which the synchronous one writes on in once the call is parked: it
// makes its own.
{
  const outer = new Api();
  const inner = new Api();
  const made = app.made();
  let call;
  outer.onPoke = () => {
    call = app.work(8, inner, 2);
    assert.equal(app.made(), made + 2);
    assert.notDeepEqual(statics(), fresh);
  };
  assert.equal(app.hold(20, outer), 20 * 64);
  idle(1);
  settle(inner);
  await turn();
  idle(1);
  settle(inner, 1);
  assert.equal(await call, intact(8));
  idle();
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
  await turn();
  idle(2);
  settle(inner);
  assert.equal(await call, intact(10));
  settle(outer, 1);
  assert.equal(await first, intact(11));
  idle();
}

// A resumed call that returns leaves the event loop's statics, though
// another call was entered and parked in it since.
{
  const api = new Api();
  const inner = new Api();
  let call;
  api.onPoke = (n) => {
    if (n === 1) call = app.work(23, inner, 1);
  };
  const first = app.work(22, api, 1);
  app.mark(9);
  const marked = statics();
  settle(api);
  assert.equal(await first, intact(22));
  assert.deepEqual(statics(), marked);
  settle(inner);
  assert.equal(await call, intact(23));
  assert.deepEqual(statics(), marked);
  app.mark(7);
  idle();
}

// A synchronous call runs on the statics that are current: the event
// loop's while calls are parked, where it makes an arena, and the
// running call's from inside one, whose arena it goes on in.
{
  const api = new Api();
  let made;
  let inside;
  api.onPoke = (n) => {
    if (n !== 1) return;
    made = app.made();
    inside = app.hold(14, new Api());
    assert.equal(app.made(), made);
  };
  const call = app.work(12, api, 1);
  made = app.made();
  assert.equal(app.hold(13, new Api()), 13 * 64);
  assert.equal(app.made(), made + 1);
  idle(1);
  settle(api);
  assert.equal(await call, intact(12));
  assert.equal(inside, 14 * 64);
  idle();
}

// A call that never suspends leaves the statics it was entered on, its
// caller's or the event loop's, and so does one that's unwound, whose
// arena is lost.
{
  const outer = new Api();
  const calls = [];
  outer.onPoke = () => {
    const before = statics();
    calls.push(app.work(9, new Api(), 0), app.leak(new Api(), 0));
    assert.deepEqual(statics(), before);
  };
  assert.equal(app.hold(21, outer), 21 * 64);
  assert.equal(await calls[0], intact(9, 0));
  await assert.rejects(calls[1]);
  await assert.rejects(app.leak(new Api(), 0));
  idle((lost += 2));
}

// A rejected future resumes its suspension as a fulfilled one does.
{
  const api = new Api();
  const call = app.work(15, api, 1);
  api.rejecters[0](new Error("no"));
  assert.equal(await call, intact(15, 2));
  idle(lost);
}

// A suspension that throws leaves the statics as they were: outside a
// promising call, and in one reached through JS.
{
  assert.equal(app.stuck(new Api()), 0x22 * 64);
  idle(lost);
  const api = new Api();
  let stuck;
  api.onPoke = (n) => {
    if (n === 1) stuck = app.stuck(new Api());
  };
  const call = app.work(16, api, 1);
  settle(api);
  assert.equal(await call, intact(16));
  assert.equal(stuck, 0x22 * 64);
  idle(lost);
}

// A call unwound once it has resumed leaves the event loop's.
{
  const api = new Api();
  const call = app.leak(api, 1);
  settle(api);
  await assert.rejects(call);
  idle(++lost);
}

// Every call starts on the statics as the language was instantiated
// with them, whatever the calls before it and around it left, and reads
// its own back once resumed.
{
  const apis = [new Api(), new Api(), new Api()];
  const under = new Api();
  under.onPoke = () => apis.map((api, i) => app.seq(i + 1, api));
  const calls = under.poke();
  apis.toReversed().forEach((api) => settle(api));
  assert.deepEqual(await Promise.all(calls), [7001, 7002, 7003]);
  idle(lost);
}

// The event loop's statics are its own to change: a call resumed over
// them leaves them as it found them, each time it's parked and when it
// returns.
{
  const api = new Api();
  const call = app.work(19, api, 2);
  app.mark(9);
  const marked = statics();
  assert.notDeepEqual(marked, fresh);
  settle(api);
  await turn();
  assert.deepEqual(statics(), marked);
  settle(api, 1);
  assert.equal(await call, intact(19));
  assert.deepEqual(statics(), marked);
  app.mark(7);
  idle(lost);
}

// The statics are kept as copies, which the memory's growth leaves alone.
{
  const api = new Api();
  const call = app.work(17, api, 1);
  app.grow();
  settle(api);
  assert.equal(await call, intact(17));
  idle(lost);
}

// Once the instance has terminated a parked call stays parked, and its
// statics are dropped with it.
{
  const api = new Api();
  const call = app.work(18, api, 1);
  assert.throws(() => app.boom(), WebAssembly.RuntimeError);
  settle(api);
  await assert.rejects(call, /Module terminated/);
  assert.deepEqual(statics(), fresh);
}
console.log("done");
