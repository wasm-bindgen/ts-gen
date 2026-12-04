// A table slot's cost, from the language and from JS, while 10 slots are
// live (hello) and while 100k are (handle-heavy). `before` is the language's
// own allocator (go-bindgen's), `after` the bridge's, which the language
// imports.
import fs from "node:fs";
import { case_, compile, profile } from "./lib.mjs";

class Req {}
const req = new Req();
class Probe {
  makeReq() {
    return req;
  }
}
globalThis.Probe = Probe;
globalThis.Req = Req;

const { instantiate } = await import("./bridge.js");
const after = instantiate(compile("lang.wasm"), compile("bridge.wasm", true)).exports;
const before = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync("baseline.wasm"))).exports;
const sides = [
  ["before", before, before.alloc, before.free],
  ["after", after, after["bench:talloc"], after["bench:tfree"]],
];
const N = 1 << 16;

for (const [live, batch] of [
  [10, 5],
  [100_000, 1000],
]) {
  const at = live === 10 ? "hello" : "100k";
  for (const [side, ex, talloc, tfree] of sides) {
    if (profile !== "linear" && side === "before") continue;
    ex["bench:hold"](live);
    case_(`${side} lang alloc(1)+free ${at}`, N, (k) => ex["bench:run"](k, 1));
    for (const n of [2, 4, 8, 16, 64, 256]) case_(`${side} lang alloc(${n})+free ${at}`, N, (k) => ex["bench:run"](k, n));
    case_(`${side} lang churn per slot ${at}`, N, (k) => ex["bench:churn"](Math.max(1, (k / batch) | 0), batch));
    case_(`${side} js alloc(1)+free ${at}`, N, (k) => {
      for (let i = 0; i < k; i++) tfree(talloc(1), 1);
    });
    ex["bench:release"]();
  }
}

// A reference result: none under `refs = externref`; under `refs = index`,
// the bridge allocates its slot and the language frees it.
{
  // Under `refs = index` the receiver is a slot too.
  const p = profile === "linear-index" ? after["bench:put"](new Probe()) : new Probe();
  const f = after["loop:Probe#makeReq()"];
  for (const [live, at] of [
    [10, "hello"],
    [100_000, "100k"],
  ]) {
    after["bench:hold"](live);
    case_(`Probe#makeReq() ${at}`, N, (k) => f(k, p));
    after["bench:release"]();
  }
}
