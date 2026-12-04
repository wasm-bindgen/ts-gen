// `refs = index` under `results = single` (IR.md §12, §13): a spilled
// reference is a slot on the numbers' stream, the language's for an
// import's result and the bridge's for an export's.
import { assert, lang, bridge } from "./harness.mjs";

class Request {}
class Probe {
  pair() {
    return this.next;
  }
  both() {
    return this.next;
  }
}
Object.assign(globalThis, { Request, Probe });

const { instantiate, app, spillEmpty } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const impl = {
  "app.pair(Request)": (r) => [7, r],
  "app.both(Request)": (r) => [r, null],
};
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }));
const p = new Probe();
const r = new Request();

// Imports: each reference result in a slot the language takes.
p.next = [3, r];
assert.deepEqual(L.balanced(() => L.call("Probe#pair()", p)), [3, r]);
p.next = [r, r];
assert.deepEqual(L.balanced(() => L.call("Probe#both()", p)), [r, r]);
p.next = [r, null];
assert.deepEqual(L.balanced(() => L.call("Probe#both()", p)), [r, null]);
assert.equal(spillEmpty(), true);

// Exports: each reference result in a slot the bridge takes back.
assert.deepEqual(L.balanced(() => app.pair(r)), [7, r]);
assert.deepEqual(L.balanced(() => app.both(r)), [r, undefined]);
assert.equal(spillEmpty(), true);

// A reference crossing as a non-null one is checked.
assert.throws(() => app.pair(null), TypeError);
assert.equal(L.live().slots, 0);

console.log("ok");
