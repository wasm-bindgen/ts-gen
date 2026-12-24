import { assert, bridge, throwsType } from "./harness.mjs";
import kind from "./kind.mjs";
import validation from "./validation.mjs";

class Request {}
class Probe {
  on(cb) {
    this.cb = cb;
  }
  makePoint() {
    return this.next;
  }
  makeLine() {
    return this.next;
  }
  makeShape() {
    return this.next;
  }
  makePoints() {
    return this.next;
  }
  seePoint(v) {
    this.seen = v;
  }
}
Object.assign(globalThis, { Request, Probe });

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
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
const ex = instantiate(compile("lang.wasm"), compile("bridge.wasm"), { "test:impl": impl }).exports;
const call = (k, ...a) => ex["call:" + k](...a);
const p = new Probe();
const make = (n, v) => {
  p.next = v;
  return call(`Probe#make${n}()`, p);
};
const see = (w) => {
  call("Probe#seePoint(Point)", p, ...w);
  return p.seen;
};
const host = kind === "host";

// A global import's result is trusted: neither the object nor a field is
// tested, and each field converts as a trusted value of its type does,
// read once, in order.
{
  // An encoded `str` is made a string, and a host one is the value itself.
  const label = host ? 12 : "12";
  assert.deepEqual(see(make("Point", { x: "3", y: true, label: 12 })), { x: 3, y: 1, label });
  assert.deepEqual(make("Point", 5), host ? [NaN, NaN, null] : [NaN, NaN, 0, -1]);
  const log = [];
  const v = new Proxy({ x: 1, y: 2, z: 3 }, {
    get(o, k) {
      log.push(k);
      return o[k];
    },
  });
  assert.deepEqual(see(make("Point", v)), { x: 1, y: 2 });
  assert.deepEqual(log, ["x", "y", "label"]);
  // At any depth, a tuple in it too.
  const style = { "line-width": "7", color: 1, note: undefined };
  const w = make("Line", { from: 5, style, ends: 5 });
  assert.deepEqual(w.slice(0, 2), [NaN, NaN]);
  // The copy is the language's all the same.
  const mine = { x: 1, y: 2, label: "mine" };
  const kept = make("Point", mine);
  mine.label = "theirs";
  assert.deepEqual(see(kept), { x: 1, y: 2, label: "mine" });
}

// A host array's elements are copies still, of the fields alone, each the
// value it is.
if (host) {
  const theirs = [{ x: "1", y: 2, z: 3 }, { x: 1, y: 2, label: null }];
  const mine = make("Points", theirs);
  assert.deepEqual(mine, [{ x: "1", y: 2 }, { x: 1, y: 2, label: null }]);
  assert.ok(mine !== theirs && mine[0] !== theirs[0]);
  theirs[0].y = 9;
  assert.equal(mine[0].y, 2);
}

// Dispatch runs in every setting: any object takes a struct's arm, and
// its fields are then trusted.
{
  const w = make("Shape", { x: "1", y: 2 });
  assert.deepEqual(w.slice(0, 3), [1, 1, 2]);
  throwsType(() => make("Shape", true), /Shape/);
}

// A function type only trusted bindings reach has its values trusted.
{
  call("Probe#on(fn(Point)->Point)", p, host ? { env: 1 } : 200);
  assert.deepEqual(p.cb({ x: "1", y: 2 }), { x: 1, y: 2 });
  assert.deepEqual(p.cb(5), { x: NaN, y: NaN });
}

// An export is untrusted, and a box operation has no binding: both are
// validated unless `validation = off`.
const good = { x: 1, y: 2, label: "l" };
assert.deepEqual(app.mirror(good), good);
assert.deepEqual(call("box:Point", ...call("unbox:Point", good)), good);
if (validation === "off") {
  assert.deepEqual(app.mirror({ x: "1", y: 2, z: 3 }), { x: 1, y: 2 });
  assert.deepEqual(app.mirror(5), { x: NaN, y: NaN });
  assert.deepEqual(app.path([5]), [{ x: NaN, y: NaN }]);
  assert.deepEqual(see(call("unbox:Point", { x: "3", y: 4 })), { x: 3, y: 4 });
  assert.deepEqual(see(call("arr:get<Point>", [{ x: "3", y: 4 }], 0)), { x: 3, y: 4 });
} else {
  for (const bad of [5, null, undefined]) throwsType(() => app.mirror(bad), /expected Point/);
  throwsType(() => app.mirror({ x: "1", y: 2 }), /f64/);
  throwsType(() => app.path([good, 5]), /expected Point/);
  throwsType(() => app.restyle({ from: good, style: 5, ends: [1, true] }), /Style/);
  throwsType(() => call("unbox:Point", 5), /expected Point/);
  throwsType(() => call("unbox:Point", { x: "3", y: 4 }), /f64/);
  throwsType(() => call("arr:get<Point>", [5], 0), /expected Point/);
}
// `tw:unboxUnchecked` trusts in every setting.
assert.deepEqual(see(call("unboxUnchecked:Point", { x: "3", y: 4 })), { x: 3, y: 4 });

console.log("ok");
