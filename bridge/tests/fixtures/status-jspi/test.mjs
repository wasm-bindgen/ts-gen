import { assert, bridge, lang } from "./harness.mjs";

globalThis.Probe = class {
  size() {
    if (this.thrown) throw this.thrown;
    return 7;
  }
};
const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));

let L;
const call = (k, ...a) => L.call(k, ...a);
// A promising entry: the language resolves its future, or rethrows the
// exception an import reported in place of it.
const impl = {
  "app.run(Probe)": (p) => {
    const [st, v] = call("Probe#size()", p);
    if (st !== 0) {
      call("err:set:", call("err:get:"));
      return null;
    }
    const [f, r] = call("future:new");
    call("future:resolve<u32>", r, v);
    return f;
  },
  "app.find(u32)": (k) => {
    if (k !== 1) {
      call("err:set:KvError", 2, `no ${k}`);
      return null;
    }
    const [f, r] = call("future:new");
    call("future:resolve<u32>", r, 10);
    return f;
  },
};
L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const p = new globalThis.Probe();
assert.equal(await app.run(p), 7);
const boom = new Error("boom");
p.thrown = boom;
await assert.rejects(app.run(p), (e) => e === boom);
p.thrown = null;
assert.equal(await app.run(p), 7);
// A declared error set in a promising call rejects it.
assert.equal(await app.find(1), 10);
await assert.rejects(app.find(2), (e) => e instanceof DOMException && e.message === "no 2");
assert.equal(await app.find(1), 10);
assert.equal(L.live().slots, 0);

// Terminated, an import that throws traps rather than report.
if (L.ex["tw:terminated"]) {
  L.u8()[8] = 1;
  p.thrown = boom;
  assert.throws(() => call("Probe#size()", p), WebAssembly.RuntimeError);
}
console.log("done");
