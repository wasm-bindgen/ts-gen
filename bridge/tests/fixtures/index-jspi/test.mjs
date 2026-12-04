import { assert, bridge, lang } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
  }
  later() {
    return new Promise((r) => this.resolvers.push(r));
  }
}
globalThis.Api = Api;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const before = L.live();

// The export suspends on slots, and every slot is freed once it settles.
const api = new Api();
const p = app.run(api);
assert.ok(p instanceof Promise);
assert.equal(api.resolvers.length, 2);
api.resolvers[0](3);
api.resolvers[1](5);
assert.equal(await p, 8);
assert.deepEqual(L.live(), before);

// Two calls parked at once.
const a = new Api();
const b = new Api();
const pa = app.run(a);
const pb = app.run(b);
b.resolvers[0](1);
b.resolvers[1](2);
a.resolvers[0](10);
a.resolvers[1](20);
assert.deepEqual(await Promise.all([pa, pb]), [30, 3]);
assert.deepEqual(L.live(), before);

console.log("ok");
