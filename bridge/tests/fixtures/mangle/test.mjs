import { assert, lang, bridge } from "./harness.mjs";

class Timer {
  set_timeout(h) {
    this.handler = h;
  }
  label(v) {
    return v + "!";
  }
}
globalThis.Timer = Timer;

const { instantiate, app } = await bridge();
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const language = compile("lang.wasm");

// A symbol reads back with no table (IR.md §19).
const demangle = (s) => s.slice(5).split("__").map((p) => decodeURIComponent(p.replaceAll("_", "%")));
const symbol = /^[A-Za-z_][A-Za-z0-9_]*$/;

// Every import is of the one module: the bridge's under its symbol, and
// the embedder's, which is no symbol.
const all = WebAssembly.Module.imports(language);
assert.ok(all.every((i) => i.module === "env"));
const imports = all.filter((i) => i.name.startsWith("twi__"));
assert.deepEqual(
  all.filter((i) => !imports.includes(i)).map((i) => i.name).sort(),
  ["app.echo(str)", "tw:call:fn(u32)", "tw:drop:fn(u32)"],
);
for (const i of imports) {
  assert.match(i.name, symbol);
}
const imported = imports.map((i) => demangle(i.name).join(" "));
for (const name of [
  "tw:js/global Timer#set_timeout(fn(u32))",
  "tw:js/global Timer#label(str)",
  "./host.mjs stamp()",
  "tw:table table",
]) {
  assert.ok(imported.includes(name), `${name}: ${imported}`);
}

// So is every export, but the memory, the test's own, and the one a
// `rename` gives, which is as written.
const own = /^(call|test):/;
const exports = WebAssembly.Module.exports(language).filter((e) => e.name !== "memory" && !own.test(e.name));
const symbols = exports.filter((e) => e.name.startsWith("twx__"));
assert.deepEqual(exports.filter((e) => !symbols.includes(e)).map((e) => e.name), ["__free"]);
for (const e of symbols) {
  assert.match(e.name, symbol);
}
const exported = symbols.map((e) => demangle(e.name)[0]);
assert.deepEqual(exported.sort(), [
  "app.echo(str)",
  "tw:call:fn(u32)",
  "tw:drop:fn(u32)",
  "tw:realloc",
  "tw:terminated",
]);

const calls = [];
let L;
const impl = {
  "tw:call:fn(u32)": (env, n) => calls.push([env, n]),
  "tw:drop:fn(u32)": () => {},
  "app.echo(str)": (p, n) => L.own(L.takeStr(p, n) + "?"),
};
const names = { "tw:free": "__free", "tw:realloc": "twx__tw_3arealloc" };
L = lang(instantiate(language, compile("bridge.wasm"), { env: impl }), names);

const t = new Timer();
L.balanced(() => assert.equal(L.takeStr(...L.call("Timer#label(str)", t, ...L.str("a"))), "a!"));
assert.equal(L.call("stamp()"), 7);
L.call("Timer#set_timeout(fn(u32))", t, 8);
t.handler(3);
assert.deepEqual(calls, [[8, 3]]);
L.balanced(() => assert.equal(app.echo("b"), "b?"));

// The termination flag is read through its symbol.
new Uint8Array(L.ex.memory.buffer)[Number(L.ex.twx__tw_3aterminated.value)] = 1;
assert.throws(() => app.echo("c"), /Module terminated/);

console.log("ok");
