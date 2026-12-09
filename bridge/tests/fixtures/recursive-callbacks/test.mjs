import { assert, lang, bridge } from "./harness.mjs";

class Driver {
  run(step, x) {
    return step(g, x);
  }
  grow(f) {
    f(grow);
  }
  feed(f, x) {
    f(x, feed);
  }
}
globalThis.Driver = Driver;
// JS's `Next<f64>`: it passes itself on through the language's.
const g = (next, y) => next(g, y * 2);

// JS's `Grow` and `Feed`, at any depth: each hands the language's
// function itself, and `feed` a value one array deeper.
const grow = (next) => next(grow);
const fed = [];
const feed = (x, next) => {
  fed.push(x);
  if (fed.length < 3) next([x], feed);
};

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const envs = [];
const fs64 = [];
let L;
const impl = {
  // The erased `Grow`: whatever the depth of the JS function it's given,
  // it calls it with the language closure 32, three times over.
  "tw:call:fn(Grow<Any>)": (env, next) => {
    envs.push(env);
    if (envs.length < 4) L.call("call:fn(Grow<Any>)", next, 32);
  },
  "tw:drop:fn(Grow<Any>)": () => {},
  // `Feed<f64>` takes its own `f64`, and the erased `Feed` a value of
  // any depth; each feeds the JS function it's given the closure 64.
  "tw:call:fn(f64,Feed<Any>)": (env, x, next) => {
    envs.push(env);
    L.call("call:fn(Any,Feed<Any>)", next, x, 64);
  },
  "tw:drop:fn(f64,Feed<Any>)": () => {},
  "tw:call:fn(Any,Feed<Any>)": (env, x, next) => {
    envs.push(env);
    L.call("call:fn(Any,Feed<Any>)", next, x, 64);
  },
  "tw:drop:fn(Any,Feed<Any>)": () => {},
  // `Feed<arr<f64>>`, which only the language names: its array is typed.
  "tw:call:fn(arr<f64>,Feed<Any>)": (env, p, n, next) => {
    envs.push(env);
    fs64.push(Array.from(new Float64Array(L.take(p, n, 8, 8).buffer)));
    L.call("call:fn(Any,Feed<Any>)", next, "deeper", 64);
  },
  "tw:drop:fn(arr<f64>,Feed<Any>)": () => {},
  // The language's `Next<f64>`: it calls the JS one it's given, passing
  // the language closure 16, until the value passes 50.
  "tw:call:fn(Next<f64>,f64)->f64": (env, next, x) => {
    envs.push(env);
    return x > 50 ? x : L.call("call:fn(Next<f64>,f64)->f64", next, 16, x + 1);
  },
  "tw:drop:fn(Next<f64>,f64)->f64": () => {},
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));

// The back-edge crosses both ways: each `next` a JS `Next<f64>` gets is
// a language function, and each one the language gets is a JS function.
assert.equal(L.call("Driver#run(fn(Next<f64>,f64)->f64,f64)", new Driver(), 8, 2), 62);
assert.deepEqual(envs, [8, 16, 16, 16, 16]);

// A growing alias's back-edge is the erased reading: one trampoline and
// one call import serve `Grow<arr<f64>>`, `Grow<arr<arr<f64>>>` and on.
envs.length = 0;
L.call("Driver#grow(fn(Grow<arr<f64>>))", new Driver(), 8);
assert.deepEqual(envs.splice(0), [8, 32, 32, 32]);

// `Feed<f64>` is its instantiation one level deep: its own value is an
// `f64`, and the values past its back-edge are boxes.
L.call("Driver#feed(fn(f64,Feed<arr<f64>>),f64)", new Driver(), 8, 1.5);
assert.deepEqual(envs.splice(0), [8, 64, 64]);
assert.deepEqual(fed.splice(0), [1.5, [1.5], [[1.5]]]);
assert.throws(() => L.call("Driver#feed(fn(f64,Feed<arr<f64>>),f64)", { feed: (f) => f("x", feed) }, 8, 1.5), TypeError);

// An instantiation's operation is made when the language imports it, and
// laid out from its name: `Grow<f64>`'s call, as a key spells it, takes
// a language `Grow<arr<f64>>`, and `Feed<f64>`'s a language
// `Feed<arr<f64>>`, called through its own typed trampoline.
L.call("call:fn(Grow<arr<f64>>)", grow, 48);
assert.deepEqual(envs.splice(0), [48, 32, 32, 32]);
const last = (x) => fed.push(x);
L.balanced(() => L.call("call:fn(f64,Feed<arr<f64>>)", (x, next) => next([x, 4], last), 2.5, 80));
assert.deepEqual(envs.splice(0), [80]);
assert.deepEqual(fs64, [[2.5, 4]]);
assert.deepEqual(fed.splice(0), ["deeper"]);
L.throwsType(() => L.call("call:fn(f64,Feed<arr<f64>>)", (x, next) => next(["x"], feed), 2.5, 80), /f64/);

console.log("ok");
