import { assert, bridge, lang } from "./harness.mjs";

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const before = L.live();

const o = {};
assert.equal(app.dup(o), o);
// `Any?`'s none crosses as slot 0, which holds null.
assert.equal(app.dup(null), undefined);
assert.equal(app.isNull(o), false);
assert.equal(app.isNull(null), true);
assert.equal(app.isNull(undefined), true);
assert.equal(app.isNull(0), false);
assert.equal(app.nullAt([{}, null], 0), false);
assert.equal(app.nullAt([{}, null], 1), true);
assert.deepEqual(L.live(), before);
