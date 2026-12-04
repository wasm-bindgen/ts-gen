import { assert } from "./harness.mjs";

class Api {
  constructor(thrown) {
    this.thrown = thrown;
    this.resolvers = [];
  }
  later() {
    return new Promise((r) => this.resolvers.push(r));
  }
  // Reenters a promising call on `other`, which suspends.
  poke() {
    this.inner = app.run(this.other);
    return 1;
  }
  size() {
    // A sync call that throws, which JS catches.
    if (this.nest) {
      const n = this.nest;
      this.nest = null;
      assert.throws(() => app.fail(n), (e) => e === n.thrown);
    }
    if (this.thrown) throw this.thrown;
    return 1;
  }
}
globalThis.Api = Api;

// The bridge module's exports, the first instance.
let B;
const Instance = WebAssembly.Instance;
WebAssembly.Instance = function (m, i) {
  const x = new Instance(m, i);
  B ??= x.exports;
  return x;
};

const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const tick = () => new Promise((r) => setTimeout(r, 0));

const a = new Api();
const p = app.run(a);
a.resolvers[0](10);
assert.equal(await p, 12);

// Each suspended call keeps the exception its import reported, resumed in
// either order.
const boomA = new Error("a");
const boomB = new Error("b");
const x = new Api(boomA);
const y = new Api(boomB);
const px = app.run(x);
const py = app.run(y);
x.thrown = y.thrown = null;
y.resolvers[0](1);
await tick();
x.resolvers[0](1);
await assert.rejects(px, (e) => e === boomA);
await assert.rejects(py, (e) => e === boomB);

// An import after the resumption reports its own.
const z = new Api();
const pz = app.run(z);
const boomZ = new Error("z");
z.thrown = boomZ;
z.resolvers[0](1);
await assert.rejects(pz, (e) => e === boomZ);

// An error set before a suspension is the suspended call's, not one that
// runs meanwhile.
const e = new Api(boomA);
const pe = app.early(e);
const other = new Api();
const po = app.run(other);
e.thrown = null;
e.resolvers[0](1);
await assert.rejects(pe, (err) => err === boomA);
other.resolvers[0](5);
assert.equal(await po, 7);
// A sync call's kept exception and set error stay its own while a
// reentrant promising call suspends.
for (const k of ["hold", "pend"]) {
  const s = new Api(boomA);
  s.other = new Api();
  assert.throws(() => app[k](s), (e) => e === boomA, k);
  s.other.resolvers[0](1);
  assert.equal(await s.inner, 3, k);
}
// A resumed call's kept exception survives a sync call under it that
// throws.
const r = new Api(boomA);
const pr = app.run(r);
r.thrown = null;
r.nest = new Api(new Error("nested"));
r.resolvers[0](1);
await assert.rejects(pr, (e) => e === boomA);
// A resumed call that traps leaves nothing running.
const q = new Api();
const pq = app.run(q);
q.resolvers[0](Symbol());
await assert.rejects(pq, WebAssembly.RuntimeError);
assert.equal(B.depth(), 0);
assert.equal(B.suspended.value, 0);
console.log("done");
