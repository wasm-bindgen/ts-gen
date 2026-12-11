import { assert, lang } from "./harness.mjs";

class Request {}
class DurableObjectState {
  blockConcurrencyWhile(cb) {
    return cb();
  }
}
class NodeListOf {
  constructor(items) {
    this.items = items;
  }
  forEach(cb) {
    this.items.forEach((x, i) => cb(x, i, this));
  }
}
class Server {
  serve(handler) {
    this.handler = handler;
  }
  setTimeout(handler) {
    this.timer = handler;
    return 1;
  }
  tail(handler) {
    this.tailing = handler;
  }
}
class Onset {}
class Outcome {}
Object.assign(globalThis, { Request, DurableObjectState, Server, TailStream: { Onset, Outcome } });

const { instantiate } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const tick = () => new Promise((r) => setTimeout(r, 0));

let L;
const calls = [];
let settled;
const impl = {
  "tw:call:fn()->future<Any>": (env) => {
    const [f, r] = L.call("future:new");
    L.call("future:resolve<Any>", r, settled);
    return f;
  },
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
    calls.push(["timer", env]);
    return "fired";
  },
  "tw:call:fn(TailStream.TailEvent<TailStream.EventType>)->future<unit>?": (env, event) => {
    calls.push(["tail", env, event]);
    return null;
  },
  "tw:drop:fn()->future<Any>": () => {},
  "tw:drop:fn(Any,f64,NodeListOf<Any>)": () => {},
  "tw:drop:fn(Request,Any)->f64": () => {},
  "tw:drop:fn(Request,Env)->f64": () => {},
  "tw:drop:fn()->Any": () => {},
  "tw:drop:fn(TailStream.TailEvent<TailStream.EventType>)->future<unit>?": () => {},
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const took = () => calls.splice(0);

// A callback the language provides over a member's type parameter: JS
// calls the erasure's trampoline, and its future resolves on `Any`.
const state = new DurableObjectState();
for (settled of [{ a: 1 }, 7, undefined]) {
  const f = L.call("DurableObjectState#blockConcurrencyWhile(fn()->future<T>)", state, 400);
  await tick();
  assert.equal(L.call("future:state", f), 1);
  assert.deepEqual(L.call("future:get<Any>", f), [1, settled]);
}

// Over a class's type parameter: each argument crosses as `Any` does, an
// `undefined` included.
const node = {};
const list = new NodeListOf([node, "text", undefined]);
L.call("NodeListOf#forEach(fn(TNode,f64,NodeListOf<TNode>))", list, 408);
assert.deepEqual(took(), [
  ["each", 408, node, 0, list],
  ["each", 408, "text", 1, list],
  ["each", 408, undefined, 2, list],
]);

// A function JS provides is called on the erasure too.
const size = L.call("QueuingStrategy#get:size()", { size: (chunk) => chunk?.length ?? -1 });
assert.equal(L.call("call:fn(Any)->f64", size, "chunk"), 5);
assert.equal(L.call("call:fn(Any)->f64", size, undefined), -1);
assert.equal(L.call("QueuingStrategy#get:size()", {}), null);

// A type parameter named like a declaration isn't the declaration: the
// handler over `ExportedHandler`'s `Env` takes any value, on its own
// trampoline, and the one over `interface Env` keeps the declaration's.
const handler = {};
const request = new Request();
L.call("ExportedHandler#set:fetch(fn(Request,Env)->f64)", handler, 416);
assert.equal(handler.fetch(request, 5), 1);
assert.equal(handler.fetch(request, undefined), 1);
assert.deepEqual(took(), [
  ["erased", 416, request, 5],
  ["erased", 416, request, undefined],
]);
assert.equal(L.call("unbox:fn(Request,Any)->f64", handler.fetch), 416);
const server = new Server();
const env = { GREETING: "hello" };
L.call("Server#serve(fn(Request,Env)->f64)", server, 424);
assert.equal(server.handler(request, env), 2);
assert.deepEqual(took(), [["Env", 424, request, env]]);
L.throwsType(() => L.call("unbox:fn(Request,Any)->f64", server.handler), /fn\(Request,Any\)->f64/);
// JS's own handler is called on the erasure.
const fetch = L.call("ExportedHandler#get:fetch()", { fetch: (r, e) => (calls.push(["js", r, e]), 3) });
assert.equal(L.call("call:fn(Request,Any)->f64", fetch, request, "any"), 3);
assert.deepEqual(took(), [["js", request, "any"]]);

// An enum's box takes the function arm as the language's handle, and its
// unbox gives JS's function.
const timer = L.call("box:TimerHandler", 2, 432, 0);
assert.equal(typeof timer, "function");
assert.equal(timer(), "fired");
assert.deepEqual(took(), [["timer", 432]]);
assert.equal(L.call("Server#setTimeout(TimerHandler)", server, 2, 432, 0), 1);
assert.equal(server.timer, timer);
{
  const js = () => {};
  const [arm, , , f] = L.call("unbox:TimerHandler", js);
  assert.equal(arm, 2);
  assert.equal(f, js);
}

// A promise is the `Future` arm, declared ahead of the nested enum whose
// interface takes any object.
{
  const entry = { tailStream: () => Promise.resolve(() => {}) };
  const key = "WorkerEntrypoint#tailStream(TailStream.TailEvent<TailStream.Onset>)";
  const later = L.call(key, entry, { event: new Onset() });
  assert.equal(later[0], 1);
  assert.equal(typeof later[1].promise.then, "function");
  const handler = () => {};
  const now = L.call(key, { tailStream: () => handler }, { event: new Onset() });
  assert.deepEqual(now.slice(0, 2), [2, handler]);
}

// A future the language resolves holds its function.
{
  const [f, r] = L.call("future:new");
  L.call("future:resolve<TailStream.TailEventHandlerType>", r, 1, 440, null);
  L.call("Server#tail(future<TailStream.TailEventHandlerType>)", server, f);
  const tail = await server.tailing;
  assert.equal(typeof tail, "function");
  const event = { event: new Onset() };
  assert.equal(tail(event), undefined);
  assert.deepEqual(took(), [["tail", 440, event]]);
}

console.log("ok");
