import { inspect } from "node:util";
import { assert } from "./harness.mjs";
import { Headers, Keys, accessors, language, owned, shapes } from "./shapes.mjs";

Object.assign(globalThis, { Headers, Keys });
const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const { impl } = language();
const ex = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }).exports;
const call = (k, ...a) => ex["call:" + k](...a);

// A global import's result is trusted: no value in it is tested, at any
// depth, and each array in it is a fresh copy all the same. The same wrong
// values are a `TypeError` as an export's arguments.
for (const [name, s] of Object.entries(shapes)) {
  const { prop, get } = accessors(name);
  if (!ex["call:" + get]) continue;
  for (const value of [s.value, ...s.loose.map((w) => () => structuredClone(w))]) {
    const o = { [prop]: value() };
    const mine = o[prop];
    const seen = call(get, o);
    assert.deepEqual(seen, value(), `${get}: ${inspect(mine)}`);
    owned(seen, mine, `${get}: the result`);
  }
  const o = { [prop]: s.value() };
  const seen = call(get, o);
  s.poke(o[prop]);
  assert.deepEqual(seen, s.value(), `${get}: the callee's later writes miss the language's value`);
  for (const w of [...s.loose, ...s.broken]) {
    assert.throws(() => app[name](w), TypeError, `${name}(${inspect(w)})`);
  }
}

// Dispatch runs in every setting: an enum's payload is copied as its arm's.
{
  const o = { headers: [["accept", 1]] };
  const [arm, seen] = call("RequestInit#get:headers()", o);
  assert.equal(arm, 1);
  assert.deepEqual(seen, [["accept", 1]]);
  owned(seen, o.headers, "headers: the payload");
  assert.throws(() => call("RequestInit#get:headers()", { headers: 5 }), TypeError);
}

// A literal type's value isn't compared either.
{
  Keys.next = [["height", 1.5]];
  const seen = call('Keys.of<"width">()');
  assert.deepEqual(seen, [["height", 1.5]]);
  owned(seen, Keys.next, "of: the result");
}
console.log("done");
