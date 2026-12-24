import { assert, bridge, lang, throwsType } from "./harness.mjs";
import kind from "./kind.mjs";

class Request {}
class Probe {
  on(cb) {
    this.cb = cb;
  }
}
const names = [
  "Point", "OptPoint", "NullPoint", "Size", "Style", "OptStyle", "Line", "Proto", "Late", "Pair", "Points", "OptPoints",
  "Lines", "Shape", "Shapes", "Later",
];
for (const n of names) {
  Probe.prototype["make" + n] = function () {
    return this.next;
  };
  Probe.prototype["see" + n] = function (v) {
    this.seen = v;
  };
}
Object.assign(globalThis, { Request, Probe });

const { instantiate, app, scratchUse } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const tick = () => new Promise((r) => setTimeout(r, 0));

// The language gives back the wire it is given.
const echo = (...w) => (w.length > 1 ? w : w[0]);
const impl = {
  "app.mirror(Point)": echo,
  "app.restyle(Line)": echo,
  "app.styled(Style?)": echo,
  "app.path(arr<Point>)": echo,
  "app.shape(Shape)": echo,
  "tw:call:fn(Point)->Point": (env, ...w) => echo(...w),
  "tw:drop:fn(Point)->Point": () => {},
};
const instance = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl });
const ex = instance.exports;
const keys = Object.keys(ex);
const key = (prefix) => {
  const k = keys.find((k) => k.startsWith(`call:Probe#${prefix}(`));
  assert.ok(k, prefix);
  return k;
};
const call = (k, ...a) => ex["call:" + k](...a);
const p = new Probe();
const base = scratchUse();

// A host `arr<T>` is one wire value, the JS array itself.
const single = new Set(kind === "host" ? ["Points", "OptPoints", "Lines", "Shapes", "Later"] : ["Later"]);
// JS → language: the wire values of `v`.
const make = (n, v) => {
  p.next = v;
  const g = ex[key("make" + n)](p);
  return Array.isArray(g) && !single.has(n) ? g : [g];
};
// Language → JS: the value of the wire `w`.
const see = (n, w) => {
  p.seen = Symbol("unset");
  ex[key("see" + n)](p, ...w);
  return p.seen;
};
const roundTrip = (n, v, ...rest) => {
  const expected = rest.length ? rest[0] : v;
  const w = make(n, v);
  const seen = see(n, w);
  assert.deepEqual(seen, expected, n);
  assert.deepEqual(scratchUse(), base, `${n}: scratch restored`);
  return seen;
};
const fails = (n, v, re) => {
  throwsType(() => make(n, v), re);
  assert.deepEqual(scratchUse(), base, `${n}: scratch restored after failure`);
};
const plain = (o) => Object.getPrototypeOf(o) === Object.prototype;

// A struct is the tuple of its fields on the wire, and a fresh plain
// object of them in JS, set in the order declared.
{
  const v = { x: 1.5, y: -2, label: "a" };
  const w = make("Point", v);
  assert.deepEqual(w.slice(0, 2), [1.5, -2]);
  if (kind === "linear") assert.equal(w.length, 4);
  if (kind === "host") assert.deepEqual(w, [1.5, -2, "a"]);
  const seen = see("Point", w);
  assert.deepEqual(seen, v);
  assert.notEqual(seen, v);
  assert.ok(plain(seen));
  assert.deepEqual(Object.keys(seen), ["x", "y", "label"]);
  // Each crossing is a copy of its own.
  const again = see("Point", w);
  assert.notEqual(again, seen);
  seen.x = 9;
  assert.equal(again.x, 1.5);
}

// The language's copy is taken at the crossing: JS's later writes miss it.
{
  const v = { x: 1, y: 2, label: "before" };
  const w = make("Point", v);
  v.x = 99;
  v.label = "after";
  assert.deepEqual(see("Point", w), { x: 1, y: 2, label: "before" });
}

// An absent `T?` field leaves its property out, and each of a missing
// property, `undefined` and `null` is none coming in.
for (const v of [{ x: 1, y: 2 }, { x: 1, y: 2, label: undefined }, { x: 1, y: 2, label: null }]) {
  const seen = roundTrip("Point", v, { x: 1, y: 2 });
  assert.ok(!("label" in seen));
}
if (kind === "linear") assert.deepEqual(make("Point", { x: 1, y: 2 }), [1, 2, 0, -1]);

// Any object with the fields is one: a property the struct doesn't
// declare isn't read, and a field is read once, in order, a getter's and
// an inherited one alike.
{
  const log = [];
  const v = new Proxy({ x: 1, y: 2, label: "l", z: 3 }, {
    get(o, k) {
      log.push(k);
      return o[k];
    },
    has: () => assert.fail("tested for a property"),
    ownKeys: () => assert.fail("enumerated"),
    getOwnPropertyDescriptor: () => assert.fail("described"),
  });
  roundTrip("Point", v, { x: 1, y: 2, label: "l" });
  assert.deepEqual(log, ["x", "y", "label"]);
  let reads = 0;
  class Moving {
    get x() {
      return ++reads;
    }
    get y() {
      return 10 * ++reads;
    }
  }
  roundTrip("Point", new Moving(), { x: 1, y: 20 });
  assert.equal(reads, 2);
  roundTrip("Point", Object.assign(() => {}, { x: 3, y: 4 }), { x: 3, y: 4 });
  roundTrip("Point", Object.assign([], { x: 3, y: 4 }), { x: 3, y: 4 });
}

// Validated, a value that is no object is a `TypeError`, as is a field
// its type doesn't take.
for (const v of [5, "s", true, null, undefined, 5n, Symbol.iterator]) fails("Point", v, /expected Point/);
fails("Point", {}, /f64/);
fails("Point", { x: 1 }, /f64/);
fails("Point", { x: 1, y: "2" }, /f64/);
fails("Point", { x: 1, y: 2, label: 5 }, /str/);
// What a getter throws is what the crossing throws.
assert.throws(() => make("Point", { x: 1, get y() { throw new RangeError("y"); } }), RangeError);
assert.deepEqual(scratchUse(), base);

// `Point?` leads with its presence, and `Point!` is `null` alone.
roundTrip("OptPoint", { x: 1, y: 2, label: "o" });
roundTrip("OptPoint", null, undefined);
roundTrip("OptPoint", undefined);
fails("OptPoint", 5, /Point\?/);
if (kind === "linear") assert.deepEqual(make("OptPoint", null), [0, 0, 0, 0, 0]);
roundTrip("NullPoint", { x: 1, y: 2 });
roundTrip("NullPoint", null);
fails("NullPoint", undefined, /Point!/);

// A struct with no field to leave out.
{
  const seen = roundTrip("Size", { w: 1, h: 2, d: 3 }, { w: 1, h: 2 });
  assert.ok(plain(seen));
  assert.deepEqual(make("Size", { w: 4294967295, h: 0 }), [-1, 0]);
  fails("Size", { w: 1 }, /u32/);
  fails("Size", [1, 2], /u32/);
}

// A field by a name that is no identifier, a `T!` field, which is `null`
// when absent, and fields of an array and of a class.
{
  const owner = new Request();
  const full = { "line-width": 3, color: "red", note: "n", dash: [1, 255], owner };
  const seen = roundTrip("Style", full);
  assert.equal(seen.owner, owner);
  assert.notEqual(seen.dash, full.dash);
  assert.deepEqual(Object.keys(seen), ["line-width", "color", "note", "dash", "owner"]);
  const bare = roundTrip("Style", { "line-width": 0, color: "", note: null, dash: null, owner: undefined }, {
    "line-width": 0,
    color: "",
    note: null,
  });
  assert.deepEqual(Object.keys(bare), ["line-width", "color", "note"]);
  fails("Style", { "line-width": 3, color: "red" }, /str!/);
  fails("Style", { "line-width": 3, color: "red", note: undefined }, /str!/);
  fails("Style", { "line-width": -1, color: "red", note: null }, /u32/);
  fails("Style", { lineWidth: 3, color: "red", note: null }, /u32/);
  fails("Style", { ...full, dash: [1, 256] }, /u8/);
  fails("Style", { ...full, owner: {} }, /Request/);
  roundTrip("OptStyle", full);
  roundTrip("OptStyle", null, undefined);
}

// A struct and a tuple in a struct, and a struct in a tuple: a copy at
// every depth.
{
  const from = { x: 0, y: 0, label: "from" };
  const style = { "line-width": 1, color: "blue", note: null };
  const v = { from, to: { x: 1, y: 1 }, style, ends: [7, true] };
  const w = make("Line", v);
  from.x = 5;
  style.color = "green";
  v.ends[0] = 8;
  const expected = {
    from: { x: 0, y: 0, label: "from" },
    to: { x: 1, y: 1 },
    style: { "line-width": 1, color: "blue", note: null },
    ends: [7, true],
  };
  const seen = see("Line", w);
  assert.deepEqual(seen, expected);
  assert.ok(plain(seen) && plain(seen.from) && plain(seen.to) && plain(seen.style));
  const open = roundTrip("Line", { from, style, ends: [0, false] }, {
    from: { x: 5, y: 0, label: "from" },
    style: { "line-width": 1, color: "green", note: null },
    ends: [0, false],
  });
  assert.deepEqual(Object.keys(open), ["from", "style", "ends"]);
  fails("Line", { from, to: 5, style, ends: [0, false] }, /Point\?/);
  fails("Line", { from, style: null, ends: [0, false] }, /Style/);
  fails("Line", { from, style, ends: { 0: 0, 1: false } }, /\(u32,bool\)/);
  fails("Line", { from: { x: 1 }, style, ends: [0, false] }, /f64/);
  roundTrip("Pair", [7, { x: 1, y: 2, label: "p" }]);
  roundTrip("Pair", [7, { x: 1, y: 2, label: null }], [7, { x: 1, y: 2 }]);
  fails("Pair", { 0: 7, 1: { x: 1, y: 2 } });
  fails("Pair", [7, [1, 2]], /f64/);
}

// A field named `__proto__` is an own property, whichever way it's set.
for (const [n, v] of [["Proto", { ["__proto__"]: 7, tag: "t" }], ["Late", { tag: "t", ["__proto__"]: 7 }]]) {
  const seen = roundTrip(n, v);
  assert.ok(plain(seen));
  assert.deepEqual(Object.getOwnPropertyDescriptor(seen, "__proto__"), {
    value: 7,
    writable: true,
    enumerable: true,
    configurable: true,
  });
  assert.deepEqual(Object.keys(seen), Object.keys(v));
}

// `arr<Point>` is strided as the tuple's is, each element a copy.
{
  const ps = [{ x: 1, y: 2, label: "a" }, { x: 3, y: 4 }, { x: 5, y: 6, label: "" }];
  const w = make("Points", ps);
  ps[0].x = 99;
  ps.push({ x: 7, y: 8 });
  const expected = [{ x: 1, y: 2, label: "a" }, { x: 3, y: 4 }, { x: 5, y: 6, label: "" }];
  const seen = see("Points", w);
  assert.deepEqual(seen, expected);
  assert.ok(seen.every(plain));
  // A host array is the language's own value, of copies it owns.
  if (kind === "host") {
    assert.ok(Array.isArray(w[0]) && w[0] !== ps && w[0][0] !== ps[0]);
    assert.ok(!("label" in w[0][1]));
    const extra = make("Points", [{ x: 1, y: 2, z: 3 }])[0];
    assert.deepEqual(extra, [{ x: 1, y: 2 }]);
    // What a host array holds keeps the empty it has (§13), a field too.
    assert.deepEqual(make("Points", [{ x: 1, y: 2, label: null }])[0], [{ x: 1, y: 2, label: null }]);
  }
  roundTrip("Points", []);
  fails("Points", [{ x: 1, y: 2 }, 5], /expected Point/);
  fails("Points", [{ x: 1, y: 2 }, { x: 1, y: 2, label: 5 }], /str/);
  fails("Points", { x: 1, y: 2 }, /Point\[\]/);
  const none = kind === "host" ? null : undefined;
  roundTrip("OptPoints", [{ x: 1, y: 2 }, null, undefined], [{ x: 1, y: 2 }, none, undefined]);
  roundTrip("OptPoints", null, undefined);
  const style = { "line-width": 1, color: "blue", note: "n", dash: [1], owner: new Request() };
  const line = { from: { x: 0, y: 0 }, to: { x: 1, y: 1, label: "to" }, style, ends: [7, true] };
  roundTrip("Lines", [line, { ...line, to: undefined }], [line, { from: line.from, style, ends: [7, true] }]);
  fails("Lines", [line, { ...line, style: { ...style, color: 5 } }], /str/);
}

// As an arm's payload a struct is tested as an interface is: any object
// takes the arm, and is then read by value.
{
  const dot = { x: 1, y: 2, label: "dot" };
  const w = make("Shape", dot);
  if (kind === "linear") assert.equal(w[0], 1);
  dot.x = 9;
  assert.deepEqual(see("Shape", w), { x: 1, y: 2, label: "dot" });
  roundTrip("Shape", "name");
  roundTrip("Shape", 5);
  fails("Shape", null, /Shape/);
  fails("Shape", true, /Shape/);
  fails("Shape", [], /f64/);
  fails("Shape", { x: 1 }, /f64/);
  roundTrip("Shapes", [{ x: 1, y: 2 }, "s", 3, { x: 4, y: 5, label: "l" }]);
  fails("Shapes", [{ x: 1, y: 2 }, { y: 2 }], /f64/);
}

// A future's value is read by value when `get` reads it, and the
// language's resolves the promise with a fresh object.
{
  const v = { x: 1, y: 2, label: "later" };
  const [f] = make("Later", Promise.resolve(v));
  await tick();
  assert.equal(call("future:state", f), 1);
  const [present, ...w] = call("future:get<Point>", f);
  assert.equal(present, 1);
  assert.deepEqual(see("Point", w), v);
  const [bad] = make("Later", Promise.resolve(5));
  await tick();
  assert.throws(() => call("future:get<Point>", bad), (e) => {
    return e instanceof WebAssembly.Exception && e.is(ex["tag:err"]) && e.getArg(ex["tag:err"], 0) === 1;
  });
  const [mine, r] = call("future:new");
  const promise = see("Later", [mine]);
  call("future:resolve<Point>", r, ...make("Point", v));
  const got = await promise;
  assert.deepEqual(got, v);
  assert.ok(plain(got) && got !== v);
}

// A callback takes and returns a struct, the language's and JS's alike.
{
  call("Probe#on(fn(Point)->Point)", p, kind === "linear" ? 200 : { env: 1 });
  const v = { x: 1, y: 2, label: "cb", z: 0 };
  const got = p.cb(v);
  assert.deepEqual(got, { x: 1, y: 2, label: "cb" });
  assert.notEqual(got, v);
  throwsType(() => p.cb(5), /expected Point/);
  throwsType(() => p.cb({ x: 1, y: null }), /f64/);
  let arg;
  const flip = (q) => {
    arg = q;
    return { x: q.y, y: q.x, label: q.label && q.label + "!" };
  };
  const w = call("call:fn(Point)->Point", flip, ...make("Point", { x: 1, y: 2, label: "in" }));
  assert.deepEqual(arg, { x: 1, y: 2, label: "in" });
  assert.ok(plain(arg));
  assert.deepEqual(see("Point", w), { x: 2, y: 1, label: "in!" });
  throwsType(() => call("call:fn(Point)->Point", () => 5, ...make("Point", { x: 1, y: 2 })), /expected Point/);
}

// An export takes and returns a struct.
{
  const v = { x: 1, y: 2, label: "m" };
  const got = app.mirror(v);
  assert.deepEqual(got, v);
  assert.ok(plain(got) && got !== v);
  assert.deepEqual(app.mirror({ x: 1, y: 2, z: 3, label: undefined }), { x: 1, y: 2 });
  const log = [];
  const watched = {
    get x() {
      log.push("x");
      return 1;
    },
    get y() {
      log.push("y");
      return 2;
    },
    get label() {
      log.push("label");
      return "w";
    },
  };
  assert.deepEqual(app.mirror(watched), { x: 1, y: 2, label: "w" });
  assert.deepEqual(log, ["x", "y", "label"]);
  for (const bad of [5, null, undefined, "p"]) throwsType(() => app.mirror(bad), /expected Point/);
  throwsType(() => app.mirror({ x: 1, y: 2n }), /f64/);
  throwsType(() => app.mirror({ x: 1, y: 2, label: {} }), /str/);
  const style = { "line-width": 2, color: "c", note: "n", dash: [0], owner: new Request() };
  const line = { from: { x: 0, y: 0 }, to: { x: 1, y: 1 }, style, ends: [1, false] };
  const back = app.restyle(line);
  assert.deepEqual(back, line);
  assert.ok(back.from !== line.from && back.style !== line.style && back.ends !== line.ends);
  throwsType(() => app.restyle({ ...line, style: 5 }), /Style/);
  assert.deepEqual(app.styled(style), style);
  assert.equal(app.styled(null), undefined);
  assert.equal(app.styled(undefined), undefined);
  assert.deepEqual(app.path([v, { x: 3, y: 4 }]), [v, { x: 3, y: 4 }]);
  throwsType(() => app.path([v, null]), /expected Point/);
  assert.deepEqual(app.shape(v), v);
  assert.equal(app.shape("s"), "s");
  assert.deepEqual(scratchUse(), base);
}

// As a box a struct is itself: the object, converted by `tw:box` and
// `tw:unbox`, with `null` and `undefined` the none of a `Point?`.
{
  const v = { x: 1, y: 2, label: "box", z: 1 };
  const boxed = call("box:Point", ...call("unbox:Point", v));
  assert.deepEqual(boxed, { x: 1, y: 2, label: "box" });
  assert.ok(plain(boxed));
  for (const bad of [5, null, undefined]) throwsType(() => call("unbox:Point", bad), /expected Point/);
  throwsType(() => call("unbox:Point", { x: 1, y: "2" }), /f64/);
  assert.deepEqual(call("unbox:Point?", null), call("unbox:Point?", undefined));
  assert.equal(call("box:Point?", ...call("unbox:Point?", null)), null);
  assert.deepEqual(call("box:Point?", ...call("unbox:Point?", v)), { x: 1, y: 2, label: "box" });
  // Unchecked, a field converts as a trusted one does, with no test.
  const w = call("unboxUnchecked:Point", { x: "3", y: 4 });
  assert.deepEqual(see("Point", w), { x: 3, y: 4 });
  assert.deepEqual(see("Point", call("arr:get<Point>", [5, v], 1)), { x: 1, y: 2, label: "box" });
  throwsType(() => call("arr:get<Point>", [5, v], 0), /expected Point/);
  assert.deepEqual(scratchUse(), base);
}

// What a failed crossing allocated is released, and an export's result
// is freed once read.
if (kind === "linear") {
  const L = lang(instance);
  const style = { "line-width": 2, color: "long enough to allocate", note: "n", dash: [1, 2, 3] };
  L.balanced(() => throwsType(() => make("Style", { ...style, owner: 5 }), /Request/));
  L.balanced(() => throwsType(() => make("Points", [{ x: 1, y: 2, label: "kept" }, { x: 1 }]), /f64/));
  L.balanced(() => app.mirror({ x: 1, y: 2, label: "freed" }));
  L.balanced(() => app.styled(style));
  L.balanced(() => app.path([{ x: 1, y: 2, label: "a" }, { x: 3, y: 4, label: "b" }]));
  L.balanced(() => throwsType(() => app.restyle({ from: { x: 1, y: 2, label: "f" }, style, ends: [1] })));
}

console.log("ok");
