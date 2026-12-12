import { assert, lang, bridge } from "./harness.mjs";

class Timer {
  setTimeout(h) {
    this.handler = h;
  }
  onRest(cb) {
    this.cb = cb;
  }
  gather(...args) {
    return JSON.stringify(args);
  }
}
globalThis.Timer = Timer;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const calls = [];
let L;
// A callback's arguments are the language's, which frees them.
const f64s = (p, n) => Array.from(new Float64Array(L.take(p, n, 8, 8).buffer));
const impl = {
  "tw:call:fn(...arr<f64>)": (env, p, n) => calls.push([env, f64s(p, n)]),
  "tw:call:fn(str,...arr<f64>)": (env, sp, sl, p, n) => calls.push([env, L.takeStr(sp, sl), f64s(p, n)]),
  "tw:drop:fn(...arr<f64>)": () => {},
  "tw:drop:fn(str,...arr<f64>)": () => {},
  "app.sum(str,...arr<f64>)": (sp, sl, p, n) => {
    calls.push([L.takeStr(sp, sl), n]);
    return f64s(p, n).reduce((a, x) => a + x, 0);
  },
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));

// JS calls a language callback: the remaining arguments gather into the
// rest parameter.
const t = new Timer();
L.call("Timer#setTimeout(fn(...arr<f64>))", t, 8);
L.balanced(() => {
  t.handler();
  t.handler(1.5);
  t.handler(1.5, 2);
});
assert.deepEqual(calls.splice(0), [
  [8, []],
  [8, [1.5]],
  [8, [1.5, 2]],
]);
L.throwsType(() => t.handler(1, "x"), /f64/);
L.call("Timer#onRest(fn(str,...arr<f64>))", t, 16);
L.balanced(() => {
  t.cb("a");
  t.cb("b", 3);
  t.cb("c", 3, 4);
});
assert.deepEqual(calls.splice(0), [
  [16, "a", []],
  [16, "b", [3]],
  [16, "c", [3, 4]],
]);
L.throwsType(() => t.cb(), /str/);

// The language calls a JS function: the sequence spreads.
const seen = [];
const f = (...a) => seen.push(a);
for (const xs of [[], [1.5], [1.5, 2]]) {
  L.balanced(() => {
    L.call("call:fn(...arr<f64>)", f, L.bytes(new Float64Array(xs), 8), xs.length);
    L.call("call:fn(str,...arr<f64>)", f, ...L.str("s"), L.bytes(new Float64Array(xs), 8), xs.length);
  });
}
assert.deepEqual(seen, [[], ["s"], [1.5], ["s", 1.5], [1.5, 2], ["s", 1.5, 2]]);

// A member's rest parameter spreads at the call, with a template or
// without, and is another member than the one that takes the list.
const str = (r) => L.takeStr(...r);
for (const xs of [[], [1.5], [1.5, 2]]) {
  const list = () => [L.bytes(new Float64Array(xs), 8), xs.length];
  L.balanced(() => {
    assert.equal(str(L.call("Timer#gather(str,...arr<f64>)", t, ...L.str("f"), ...list())), JSON.stringify(["f", ...xs]));
    assert.equal(str(L.call("Timer#gather(str,arr<f64>)", t, ...L.str("f"), ...list())), JSON.stringify(["f", xs]));
    assert.equal(str(L.call("Timer#gatherFixed(...arr<f64>)", t, ...list())), JSON.stringify(["fixed", ...xs]));
  });
}

// An export's rest parameter takes the remaining arguments.
L.balanced(() => {
  assert.equal(app.sum("none"), 0);
  assert.equal(app.sum("some", 1.5, 2), 3.5);
});
assert.deepEqual(calls.splice(0), [
  ["none", 0],
  ["some", 2],
]);
L.throwsType(() => app.sum("bad", "x"), /f64/);

console.log("ok");
