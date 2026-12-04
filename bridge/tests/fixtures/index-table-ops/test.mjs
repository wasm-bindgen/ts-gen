import { assert, bridge, lang } from "./harness.mjs";
import validation from "./validation.mjs";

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

const p = {};
assert.deepEqual(app.extend([o, p]), [o, p, undefined, true]);
assert.deepEqual(app.extend([]), [undefined, true]);
assert.deepEqual(L.live(), before);

// Unless `validation = off`, `copy` traps on a slot that isn't the
// language's live one.
const trapped = (e) => e instanceof WebAssembly.RuntimeError && /unreachable/.test(e.message);
for (const f of ["test:copyFreed", "test:copyLow"]) {
  if (validation === "off") {
    L.ex[f]();
  } else {
    assert.throws(() => L.ex[f](), trapped);
  }
}
assert.deepEqual(L.live(), before);
