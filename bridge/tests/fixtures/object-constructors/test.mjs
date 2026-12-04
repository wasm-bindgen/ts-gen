import { assert, lang, bridge } from "./harness.mjs";

globalThis.Sink = {
  keys: (o) => JSON.stringify(o),
};

const { instantiate } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const L = lang(instantiate(compile("lang.wasm"), compile("bridge.wasm")));
const str = (w) => L.takeStr(...w);
const plain = (o) => assert.equal(Object.getPrototypeOf(o), Object.prototype);

// Each required property is a parameter, a parent's first, and the fields
// are set in the order written.
const k = L.balanced(() => L.call("Keep.new(f64,str,str?)", 7, ...L.str("x"), ...L.str("y")));
plain(k);
assert.deepEqual(Object.entries(k), [["id", 7], ["a", "x"], ["b", "y"]]);

// An absent optional parameter leaves its field out.
const k2 = L.call("Keep.new(f64,str,str?)", 7, ...L.str("x"), 0, -1);
assert.deepEqual(Object.entries(k2), [["id", 7], ["a", "x"]]);
assert.deepEqual(L.call("Keep#get:b()", k2), [0, -1]);

// An optional property stays a setter, called once the object is made.
L.call("Keep#set:c(f64)", k2, 2);
assert.deepEqual(k2, { id: 7, a: "x", c: 2 });
assert.equal(L.call("Base#get:id()", k2), 7);

// A constructor per branch: the discriminant is a constant of the fill.
const a = L.call("Disc.new:a(str)", ...L.str("i"));
plain(a);
assert.deepEqual(a, { kind: "a", id: "i" });
assert.equal(L.call("Disc#get:kind()", a), 1);
const b = L.call("Disc.new:b()");
plain(b);
assert.deepEqual(b, { kind: "b" });
assert.equal(L.call("Disc#get:kind()", b), 2);

// A `union` parameter's arm variants fill the same object, and an absent
// `!` is the `null` the field holds.
const m = L.call("Mail.new(Source,str!)", 1, ...L.str("me"), ...L.str("you"));
assert.deepEqual(m, { from: "me", "reply-to": "you" });
const m2 = L.call("Mail.new(str,str!)", ...L.str("me"), 0, -1);
assert.deepEqual(Object.entries(m2), [["from", "me"], ["reply-to", null]]);

// A field names the JS property: the key a renamed getter reads, in an
// object constructor's fill and in an argument's.
const r = L.call("Renamed.new(str)", ...L.str("v"));
assert.deepEqual(Object.entries(r), [["kebab-case", "v"]]);
assert.equal(str(L.call("Renamed#get:kebabCase()", r)), "v");
assert.equal(str(L.call("Sink.refill(Renamed?,str)", r, ...L.str("w"))), '{"kebab-case":"w"}');
assert.equal(str(L.call("Sink.refill(Renamed?,str)", null, ...L.str("w"))), '{"kebab-case":"w"}');
assert.deepEqual(r, { "kebab-case": "v" });

// An `@js` expression that calls one builds it as the constructor does.
assert.equal(
  str(L.call("Sink.made(f64,str)", 3, ...L.str("i"))),
  '[{"kind":"a","id":"i"},{"id":3,"a":"i","b":"i"}]',
);

// A fill as an argument is a new object, and one as a field's value is
// nested in it; an `undefined` field isn't created.
assert.equal(
  str(L.call("Sink.literal(f64,str)", 3, ...L.str("i"))),
  '{"n":3,"inner":{"id":"i"}}',
);
