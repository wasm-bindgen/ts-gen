import { assert, lang, bridge } from "./harness.mjs";

class Util {
  static first(xs) {
    return xs[0];
  }
  static pair(a, b) {
    return [a, b];
  }
}
class Bag {
  put(v) {
    this.got = v;
  }
  label(by) {
    return `${typeof by} ${by}`;
  }
}
class Shape {
  static read(key) {
    return { width: 7, label: "sq" }[key];
  }
}
Object.assign(globalThis, { Util, Bag, Shape });

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));

// Mono variants convert through their type arguments.
const m = L.call("Map.new<str,u32>()");
assert.ok(m instanceof Map);
assert.equal(L.call("Map#set<str,u32>(K,V)", m, ...L.str("a"), 7), m);
assert.deepEqual(L.call("Map#get<str,u32>(K)", m, ...L.str("a")), [1, 7]);
assert.deepEqual(L.call("Map#get<str,u32>(K)", m, ...L.str("b")), [0, 0]);
m.set("c", "nope");
L.throwsType(() => L.call("Map#get<str,u32>(K)", m, ...L.str("c")), /u32/);

// The member's `V?` takes null too, so it replaces the argument's empty:
// at `str!` as at `str?`, a stored null and a missing key are one none.
m.set("n", null);
for (const k of ["n", "none"]) {
  assert.deepEqual(L.call("Map#get<str,str?>(K)", m, ...L.str(k)), [0, -1]);
  assert.deepEqual(L.call("Map#get<str,str!>(K)", m, ...L.str(k)), [0, -1]);
}
m.delete("n");

// Erased: every `T` is its JS value.
assert.equal(L.call("Map#set(K,V)", m, "d", { x: 1 }), m);
const d = L.call("Map#get(K)", m, "d");
assert.deepEqual(d, { x: 1 });
assert.equal(L.call("Map#get(K)", m, "a"), 7);
// An erased empty enters as ref.null.
assert.equal(L.call("Map#get(K)", m, "zz"), null);

const xs = L.bytes(new Uint32Array([5, 6]), 4);
assert.deepEqual(L.call("Util.first<u32>(arr<T>)", xs, 2), [1, 5]);
const [p0, p1, flag] = L.call("Util.pair<str,bool>(A,B)", ...L.str("s"), 1);
assert.equal(L.takeStr(p0, p1), "s");
assert.equal(flag, 1);
const xb = L.ex["test:talloc"](2);
L.ex["test:table"].set(xb, "e0");
L.ex["test:table"].set(xb + 1, 9);
assert.equal(L.call("Util.first(arr<T>)", xb, 2), "e0");

const b = new Bag();
L.call("Bag#put<str>(T)", b, ...L.str("x"));
assert.equal(b.got, "x");
// A generic class's arm variant, at its type arguments: the arm's value
// crosses as itself.
assert.equal(L.takeStr(...L.call("Bag#label<str>(u32)", b, 3)), "number 3");
console.log("done");

// A key's variant supplies it, and reads its own property's type.
assert.equal(L.call('Shape.read<"width">(K)'), 7);
assert.equal(L.takeStr(...L.call('Shape.read<"label">(K)')), "sq");
// Erased, a key is a string and the result the enum the lookup states,
// `SizesKind`.
const read = (key, name) => {
  const [arm, a, b] = L.call(key, ...L.str(name));
  return arm === 1 ? a : L.takeStr(a, b);
};
assert.equal(read("Shape.read(K)", "width"), 7);
assert.equal(read("Shape.read(K)", "label"), "sq");
// A variant may leave its key a value.
assert.equal(read("Shape.read<str>(K)", "label"), "sq");
