import { assert, bridge, another } from "./harness.mjs";

globalThis.P = class {
  two() {
    return [1, 2];
  }
};
const { instantiate, app, spillEmpty } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const ex = instantiate(compile("lang.wasm"), compile("bridge.wasm")).exports;
const live = ex["test:live"];

assert.deepEqual(app.pair("abc"), [3, 3]);
assert.equal(live(), 0);

// A spill left unread faults the next entry before its arguments are the
// language's, so the bridge frees them.
ex.dirty(new P());
// Only a call with spilled results checks it (§12).
assert.equal(app.len("abc"), 3);
assert.equal(live(), 0);
assert.throws(() => app.pair("abc"), (e) => e instanceof TypeError && /left unread/.test(e.message));
assert.equal(live(), 0);
assert.equal(spillEmpty(), true);
assert.deepEqual(app.pair("abc"), [3, 3]);

// So does a call with `throws` under `throws = js`.
assert.equal(app.tally("abc"), 3);
ex.dirty(new P());
assert.throws(() => app.tally("abc"), (e) => e instanceof TypeError && /left unread/.test(e.message));
assert.equal(live(), 0);
// An entry checks the spill on its way out too.
assert.throws(() => app.count(3), (e) => e instanceof TypeError && /left unread/.test(e.message));
assert.equal(spillEmpty(), true);
// A trap or a stack overflow, which skip the bridge module's own reset,
// leave it empty too, and terminate the instance (§15).
const terminated = (m) =>
  assert.throws(() => m.app.tally("abc"), (e) => e instanceof Error && e.message === "Module terminated");
assert.throws(() => app.trap(), WebAssembly.RuntimeError);
assert.equal(spillEmpty(), true);
terminated({ app });
const m = await another();
m.instantiate(compile("lang.wasm"), compile("bridge.wasm"));
assert.equal(m.app.tally("abc"), 3);
assert.throws(() => m.app.deep(), RangeError);
assert.equal(m.spillEmpty(), true);
terminated(m);
console.log("done");
