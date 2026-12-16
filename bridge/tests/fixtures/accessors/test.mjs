import { assert, lang, bridge } from "./harness.mjs";

// A pair that is no field: a getter of one type and a setter of another.
class Probe {
  get classList() {
    return this.list.join(" ");
  }
  set classList(n) {
    this.list = Array.from({ length: n }, (_, i) => `c${i}`);
  }
  static get level() {
    return Probe.stored;
  }
  static set level(v) {
    Probe.stored = v * 2;
  }
}
Probe.stored = 0;
globalThis.Probe = Probe;
globalThis.version = 1;

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const p = new Probe();

// Each method reads or writes the JS property, and calls nothing.
assert.equal(L.call("Probe#setClassList(f64)", p, 2), undefined);
assert.deepEqual(p.list, ["c0", "c1"]);
L.balanced(() => assert.equal(L.takeStr(...L.call("Probe#getClassList()", p)), "c0 c1"));

L.call("Probe.setLevel(f64)", 4);
assert.equal(Probe.stored, 8);
assert.equal(L.call("Probe.getLevel()"), 8);

// At the top level, of the method's own name or another.
assert.equal(L.call("version()"), 1);
L.call("setVersion(f64)", 3);
assert.equal(globalThis.version, 3);
assert.equal(L.call("version()"), 3);

console.log("ok");
