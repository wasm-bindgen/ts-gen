import { assert, bridge } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
  }
  later() {
    return new Promise((resolve) => this.resolvers.push(resolve));
  }
}
globalThis.Api = Api;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const instance = instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const ex = instance.exports;
const at = Number(ex.arena.value);
const statics = () => [...new Uint8Array(ex.memory.buffer).slice(at, at + 16)];
const fresh = statics();

// Calls parked at once resume out of order, each on its own statics.
const apis = [new Api(), new Api(), new Api()];
const calls = apis.map((api, i) => app.work(i + 1, api));
assert.deepEqual(statics(), fresh);
for (const i of [1, 2, 0]) {
  apis[i].resolvers[0](0);
  assert.equal(await calls[i], (i + 1) * 64);
  assert.deepEqual(statics(), fresh);
}
console.log("done");
