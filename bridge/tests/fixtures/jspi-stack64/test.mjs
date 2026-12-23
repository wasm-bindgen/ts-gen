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
const sp = instance.exports.__stack_pointer;
const top = sp.value;
assert.equal(typeof top, "bigint");

// Calls parked at once resume out of order, each on the frames it left.
const apis = [new Api(), new Api(), new Api()];
const calls = apis.map((api, i) => app.work(i + 1, api));
assert.equal(sp.value, top);
app.dirty();
for (const i of [1, 2, 0]) {
  apis[i].resolvers[0](0);
  assert.equal(await calls[i], (i + 1) * 4096);
  assert.equal(sp.value, top);
}
console.log("done");
