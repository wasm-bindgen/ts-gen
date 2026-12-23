import { assert, bridge } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
  }
  later() {
    return new Promise((resolve) => this.resolvers.push(resolve));
  }
  poke() {
    return 0;
  }
}
globalThis.Api = Api;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const intact = (id) => id * 64 * 10 + 1;

// With no `tls` entry the statics are one thread's: each call goes on in
// the arena of those parked, and one that resumes out of order
// allocates over theirs.
const apis = [new Api(), new Api(), new Api()];
const calls = apis.map((api, i) => app.work(i + 1, api, 1));
assert.equal(app.made(), 1);
const results = [];
for (const i of [1, 2, 0]) {
  apis[i].resolvers[0](0);
  results[i] = await calls[i];
}
assert.deepEqual(results, [intact(1), intact(2), 0xaa * 64 * 10 + 1]);
console.log("done");
