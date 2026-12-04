import { assert, lang } from "./harness.mjs";

class Api {
  ready() {
    return this.next;
  }
  later(cb) {
    this.cb = cb;
  }
}
globalThis.Api = Api;

const { instantiate } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const tick = () => new Promise((r) => setTimeout(r, 0));
let L;
const impl = {
  "tw:drop:fn()->future<u32,never>": () => {},
  "tw:call:fn()->future<u32,never>": (env) => {
    const [f, r] = L.call("future:new");
    L.call("future:resolve<u32>", r, env);
    return f;
  },
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const api = new Api();

// Its value is read through `get<u32>`.
api.next = Promise.resolve(7);
let f = L.call("Api#ready()", api);
await tick();
assert.equal(L.call("future:state", f), 1);
assert.deepEqual(L.call("future:get<u32>", f), [1, 7]);

// The bridge doesn't hold it to its type: one that rejects anyway is
// rejected, and `err`'s to read.
api.next = Promise.reject(new RangeError("after all"));
f = L.call("Api#ready()", api);
await tick();
assert.equal(L.call("future:state", f), 2);
assert.deepEqual(L.call("future:get<u32>", f), [0, 0]);
assert.deepEqual(L.call("future:error<err>", f), [1, "after all"]);

// A function type returning one is named by its own type.
L.call("Api#later(fn()->future<u32,never>)", api, 5);
assert.equal(await api.cb(), 5);

console.log("ok");
