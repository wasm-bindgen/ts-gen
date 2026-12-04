import { assert, collect, bridge, another, trap as unreachable } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
  }
  later() {
    this.broken?.();
    return new Promise((r) => this.resolvers.push(r));
  }
  fail() {
    this.failing();
  }
  see(job, me) {
    this.seen = [job, me];
  }
}
class Base {}
Object.assign(globalThis, { Api, Base });

const { instantiate, app, Task, Job, scratchUse } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const instance = instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const empty = scratchUse();

// The export runs up to its first suspension, then returns a promise.
const api = new Api();
const p = app.run(api);
assert.ok(p instanceof Promise);
assert.equal(api.resolvers.length, 2);
api.resolvers[0](3);
api.resolvers[1](5);
assert.equal(await p, 8);

// Two calls parked at once resume in the order their futures settle.
const a = new Api();
const b = new Api();
const pa = app.run(a);
const pb = app.run(b);
const order = [];
pa.then(() => order.push("a"));
pb.then(() => order.push("b"));
b.resolvers[0](1);
b.resolvers[1](2);
assert.equal(await pb, 3);
a.resolvers[0](10);
a.resolvers[1](20);
assert.equal(await pa, 30);
assert.deepEqual(order, ["b", "a"]);

// Several calls can be parked on one future, and each resumes with its
// state once it settles.
const s = new Api();
app.share(s);
const peeks = [app.peek(), app.peek()];
s.resolvers[0](7);
assert.deepEqual(await Promise.all(peeks), [1, 1]);

// `suspend_list` resumes with the first future to settle, leaving the
// others to the language, and with the lowest of those already settled.
const r = new Api();
const raced = app.race(r);
r.resolvers[2](7);
assert.equal(await raced, 207);
const l = new Api();
const lowest = app.lowest(l);
l.resolvers[1](0);
l.resolvers[2](0);
assert.equal(await lowest, 1);
await assert.rejects(app.empty(), (e) => e instanceof TypeError && /empty list/.test(e.message));

// A callback returning a future suspends the same way.
const cb = app.plus(40);
const c = new Api();
const called = cb(c);
c.resolvers[0](2);
assert.equal(await called, 42);
// Its environment is the language's: JS holds one reference, which the
// collected function's drop releases while the call is parked, and the
// call holds its own, so the environment is there once it resumes and is
// freed once.
const drops = instance.exports["test:drops"];
const freed = instance.exports["test:freed"];
const c2 = new Api();
const parked = app.plus(1)(c2);
await collect();
assert.deepEqual([drops(), freed()], [1, 0]);
c2.resolvers[0](2);
assert.equal(await parked, 3);
assert.deepEqual([drops(), freed()], [1, 1]);

// A suspended call's arguments are its own: the language reads them once
// resumed, and frees them.
const e = new Api();
const live = instance.exports["test:live"];
const before = live();
const echoed = app.echo(e, "A");
assert.equal(live(), before + 1);
e.resolvers[0](1);
assert.equal(await echoed, 66);
assert.equal(live(), before);

// The same for its receiver, whose `Task` JS lets go while `run` is
// parked. This runs optimized (`node` holds `--no-liftoff`), where a
// suspended frame doesn't keep the values it no longer reads.
const t = new Api();
const ran = new Task(t).run();
await collect();
assert.deepEqual([drops(), freed()], [2, 1]);
t.resolvers[0](5);
assert.equal(await ran, 5);
assert.deepEqual([drops(), freed()], [2, 2]);

// A class with an imported base: its wrapper can't be re-made, so a
// method parked past its caller's reference holds `this`. The wrapper
// isn't collected, and the handle still crosses to JS as it.
const j = new Api();
let job = new Job(j);
job.tag = 1;
const held = job.run();
job = null;
await collect();
assert.deepEqual([drops(), freed()], [2, 2]);
j.resolvers[0](5);
assert.equal(await held, 5);
assert.ok(j.seen[0] instanceof Job && j.seen[0] === j.seen[1] && j.seen[0].tag === 1);
j.seen = null;
await collect();
assert.deepEqual([drops(), freed()], [3, 3]);

// A suspension that can't suspend leaves nothing behind: scratch is as it
// was, and its future has no listener of it, however often it's tried.
const n = new Api();
app.share(n);
const shared = instance.exports["test:shared"]();
const use = scratchUse();
for (let i = 0; i < 3; i++) assert.equal(app.stuck(), 7);
assert.equal(shared.listeners?.size ?? 0, 0);
assert.deepEqual(scratchUse(), use);
const still = app.peek();
n.resolvers[0](0);
assert.equal(await still, 1);

// On a resumed stack, what an import throws is mapped and folded as on any
// other, the trap of a module of the host's own included.
{
  const boom = () => {
    throw new TypeError("boom");
  };
  const after = (failing, broken) => {
    const api = new Api();
    const p = app.after(api);
    Object.assign(api, { failing, broken });
    api.resolvers[0](1);
    return p;
  };
  assert.equal(await after(boom, boom), 211);
  assert.equal(await after(unreachable, boom), 209);
  assert.equal(await after(boom, unreachable), 211);
}

assert.deepEqual(scratchUse(), empty);

const trapped = (e) => e instanceof WebAssembly.RuntimeError && e.message === "unreachable";
const terminated = (e) => e instanceof Error && e.message === "Module terminated";
const tick = () => new Promise((r) => setTimeout(r, 0));
// A call that traps on a resumed stack rejects with the trap, which
// terminates the instance there (§15): no entry is entered again, and the
// calls still parked reject where that's first seen, their stacks left.
{
  const m = await another();
  const inst = m.instantiate(compile("lang.wasm"), compile("bridge.wasm"));
  const api = new Api();
  const doomed = m.app.doom(api);
  const waiting = new Api();
  const parked = m.app.run(waiting);
  let settled = false;
  parked.then(null, () => (settled = true));
  api.resolvers[0](1);
  await assert.rejects(doomed, trapped);
  await tick();
  assert.equal(settled, false);
  assert.throws(() => m.app.share(new Api()), terminated);
  await assert.rejects(parked, terminated);
  await assert.rejects(m.app.run(new Api()), terminated);
  waiting.resolvers[0](1);
  waiting.resolvers[1](1);
  await tick();
  assert.equal(inst.exports["test:woken"](), 0);
}

// A waker and a parked call are both a future's listeners, each run when
// it settles. A wake that traps terminates the instance too: the wakers
// after it don't run, and the call parked beside it rejects.
{
  const m = await another();
  const inst = m.instantiate(compile("lang.wasm"), compile("bridge.wasm"));
  const api = new Api();
  m.app.share(api);
  m.app.listen(1);
  m.app.listen(2);
  const woke = m.app.peek();
  m.app.listen(4);
  let trap;
  process.once("unhandledRejection", (e) => (trap = e));
  api.resolvers[0](7);
  await assert.rejects(woke, terminated);
  await tick();
  assert.equal(inst.exports["test:woken"](), 3);
  assert.ok(trapped(trap));
  assert.throws(() => m.app.share(new Api()), terminated);
}

console.log("ok");
