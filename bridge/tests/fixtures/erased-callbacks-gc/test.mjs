import { assert } from "./harness.mjs";

class Request {}
class NodeListOf {
  constructor(items) {
    this.items = items;
  }
  forEach(cb) {
    this.items.forEach((x, i) => cb(x, i, this));
  }
  item(i) {
    return this.items[i];
  }
}
class Server {
  serve(handler) {
    this.handler = handler;
  }
  give(value) {
    this.given = value;
  }
}
Object.assign(globalThis, { Request, Server });

const { instantiate } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));

// GC handles are references: the language's closures, played by JS objects.
const calls = [];
const impl = {
  "tw:call:fn(Any,f64,NodeListOf<Any>)": (env, node, i, list) => {
    calls.push(["each", env, node, i, list]);
  },
  "tw:call:fn(Request,Any)->f64": (env, request, e) => {
    calls.push(["erased", env, request, e]);
    return 1;
  },
  "tw:call:fn(Request,Env)->f64": (env, request, e) => {
    calls.push(["Env", env, request, e]);
    return 2;
  },
  "tw:call:fn()->Any": (env) => {
    calls.push(["export", env]);
    return "called";
  },
};
const ex = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }).exports;
const call = (key, ...args) => ex["call:" + key](...args);
const took = () => calls.splice(0);

// In a member the type parameter is `anyref`; in the callback's
// trampoline it's the erasure, which holds an `undefined`.
const node = {};
const list = new NodeListOf([node, "text", undefined]);
assert.equal(call("NodeListOf#item(f64)", list, 0), node);
const each = { name: "each" };
call("NodeListOf#forEach(fn(TNode,f64,NodeListOf<TNode>))", list, each);
assert.deepEqual(took(), [
  ["each", each, node, 0, list],
  ["each", each, "text", 1, list],
  ["each", each, undefined, 2, list],
]);

// A type parameter named like a declaration isn't the declaration.
const handler = {};
const request = new Request();
const erased = { name: "erased" };
call("ExportedHandler#set:fetch(fn(Request,Env)->f64)", handler, erased);
assert.equal(handler.fetch(request, 5), 1);
assert.deepEqual(took(), [["erased", erased, request, 5]]);
const server = new Server();
const declared = { name: "declared" };
const env = { GREETING: "hello" };
call("Server#serve(fn(Request,Env)->f64)", server, declared);
assert.equal(server.handler(request, env), 2);
assert.deepEqual(took(), [["Env", declared, request, env]]);
const fetch = call("ExportedHandler#get:fetch()", { fetch: (r, e) => (calls.push(["js", r, e]), 3) });
assert.equal(call("call:fn(Request,Any)->f64", fetch, request, "any"), 3);
assert.deepEqual(took(), [["js", request, "any"]]);

// An enum's box takes the function arm as the language's handle and a
// class arm as JS's object; its unbox gives JS's function.
const closure = { name: "export" };
const boxed = call("box:WebAssembly.ExportValue", 1, closure, null);
assert.equal(typeof boxed, "function");
assert.equal(boxed(), "called");
assert.deepEqual(took(), [["export", closure]]);
const memory = new WebAssembly.Memory({ initial: 1 });
assert.equal(call("box:WebAssembly.ExportValue", 3, null, memory), memory);
call("Server#give(WebAssembly.ExportValue)", server, 1, closure, null);
assert.equal(server.given, boxed);
{
  const js = () => {};
  assert.deepEqual(call("unbox:WebAssembly.ExportValue", js), [1, js]);
  assert.deepEqual(call("unbox:WebAssembly.ExportValue", memory), [3, memory]);
}

console.log("ok");
