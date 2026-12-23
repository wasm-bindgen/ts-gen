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
const instance = instantiate(compile("lang.wasm"), compile("bridge.wasm"));
const sp = instance.exports.__stack_pointer;
const top = sp.value;
const intact = (id) => id * 4096 * 10 + 1;

// The stack is the language's by default, and this one doesn't keep it:
// each call starts under the frames of those parked, and one that resumes
// out of order writes over them.
const apis = [new Api(), new Api(), new Api()];
const calls = apis.map((api, i) => app.work(i + 1, api, 1));
assert.equal(sp.value, top - 3 * 4096);
const results = [];
for (const i of [1, 2, 0]) {
  apis[i].resolvers[0](0);
  results[i] = await calls[i];
}
assert.deepEqual(results, [intact(1), intact(2), 0xaa * 4096 * 10 + 1]);
console.log("done");
