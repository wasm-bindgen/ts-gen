import { inspect } from "node:util";
import { assert } from "./harness.mjs";
import { Headers, Keys, accessors, h, language, owned, shapes } from "./shapes.mjs";

Object.assign(globalThis, { Headers, Keys });
const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const { impl, got } = language();
const ex = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }).exports;
const call = (k, ...a) => ex["call:" + k](...a);

for (const [name, s] of Object.entries(shapes)) {
  const wrong = [...s.loose, ...s.broken];

  // JS → language, an export's argument: validated at every depth, with
  // no array in it the caller's. Language → JS, its result.
  {
    const mine = s.value();
    assert.deepEqual(app[name](mine), s.value(), name);
    assert.deepEqual(got(), s.value(), name);
    owned(got(), mine, `${name}: the argument`);
    s.poke(mine);
    assert.deepEqual(got(), s.value(), `${name}: the caller's later writes miss the language's value`);
    for (const w of wrong) assert.throws(() => app[name](w), TypeError, `${name}(${inspect(w)})`);
  }

  // JS → language, an import's result, and language → JS, its argument.
  const { prop, get, set } = accessors(name);
  if (ex["call:" + get]) {
    const o = { [prop]: s.value() };
    const mine = o[prop];
    const seen = call(get, o);
    assert.deepEqual(seen, s.value(), get);
    owned(seen, mine, `${get}: the result`);
    s.poke(mine);
    assert.deepEqual(seen, s.value(), `${get}: the callee's later writes miss the language's value`);
    for (const w of wrong) {
      o[prop] = w;
      assert.throws(() => call(get, o), TypeError, `${get}: ${inspect(w)}`);
    }
    call(set, o, s.value());
    assert.deepEqual(o[prop], s.value(), set);
  }
}

// An enum arm's payload in a direct position: the `headers` of a
// `RequestInit`.
{
  const value = () => [["accept", "text/html"], ["x-id", "7"]];
  const mine = value();
  assert.deepEqual(app.init(mine), value());
  owned(got(), mine, "init: the payload");
  mine[0][1] = "*/*";
  assert.deepEqual(got(), value());
  assert.equal(app.init(h), h);
  assert.throws(() => app.init([["accept", 1]]), TypeError);
  assert.throws(() => app.init([["accept"]]), TypeError);

  const o = { headers: value() };
  const [arm, seen] = call("RequestInit#get:headers()", o);
  assert.equal(arm, 1);
  assert.deepEqual(seen, value());
  owned(seen, o.headers, "headers: the payload");
  o.headers[1].reverse();
  assert.deepEqual(seen, value());
  o.headers = [["accept", 1]];
  assert.throws(() => call("RequestInit#get:headers()", o), TypeError);
  assert.deepEqual(call("RequestInit#get:headers()", {}), [0, null]);
  call("RequestInit#set:headers(arr<(str,str)>)", o, value());
  assert.deepEqual(o.headers, value());
  call("RequestInit#set:headers(HeadersInit)", o, 1, value());
  assert.deepEqual(o.headers, value());
}

// A literal type's value is compared, in a tuple as anywhere.
{
  Keys.next = [["width", 1]];
  const seen = call('Keys.of<"width">()');
  assert.deepEqual(seen, [["width", 1]]);
  owned(seen, Keys.next, "of: the result");
  Keys.next = [["height", 1]];
  assert.throws(() => call('Keys.of<"width">()'), TypeError);
}
console.log("done");
