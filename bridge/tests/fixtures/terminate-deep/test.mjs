import { assert, lang, another } from "./harness.mjs";
import { flag } from "./flag.mjs";

// Keeps the callback, and calls it when `calling`.
class Host {
  each(cb) {
    this.cb = cb;
    if (this.calling) cb(1);
  }
}
globalThis.Host = Host;

const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
const modules = [compile("lang.wasm"), compile("bridge.wasm")];
// A language instance over a bridge of its own, with a callback of
// environment `env` in the host's hands.
const start = async (env) => {
  const m = await another();
  const L = lang(m.instantiate(...modules), {}, m.tableLive);
  const h = new Host();
  assert.equal(m.app.run(h, env), 1);
  return { app: m.app, h, cb: h.cb, entered: L.ex["test:entered"], state: () => (flag ? L.u8()[8] : 0) };
};

// The host's own recursion leaves an entry any amount of stack, with the
// stack `pad` slots further on. One host frame is some dozen slots, so
// `PADS` of them cover every alignment. Nothing asserts on the way: that
// needs stack too.
const PADS = 16;
const padded = (pad, f) => {
  const call = (...slots) => f();
  call(...new Array(pad).fill(0));
};
// Runs `step` in every frame on the way to the stack's limit.
const down = (pad, step) => {
  const rec = () => {
    step();
    rec();
  };
  try {
    padded(pad, rec);
  } catch {}
};
// Runs `step` in every frame from the one nearest the limit outwards. A
// step with no stack to start on is that frame's whole run.
const near = (pad, step) => {
  const rec = () => {
    try {
      rec();
    } catch {}
    step();
  };
  padded(pad, rec);
};
const terminated = (e) => e instanceof Error && e.message === "Module terminated";

// An entry that throws what Wasm catches, the language's own tag here,
// terminates nothing, however little stack it's left: where there's none
// to tell on, what unwound it is judged later (§15). On the way down each
// frame has a little less than the last, so the first entry to fail is one
// that can't be judged, and what it leaves refuses the entries after it:
// none is made where the stack runs out at the entry's own call, which
// would terminate the instance.
{
  const i = await start(2);
  for (let pad = 0; pad < PADS; pad++) {
    const thrown = [0, 0];
    down(pad, () => {
      try {
        i.app.fail();
      } catch (e) {
        if (e instanceof TypeError) thrown[0]++;
      }
      try {
        i.cb(1);
      } catch (e) {
        if (e instanceof TypeError) thrown[1]++;
      }
    });
    assert.ok(thrown[0] > 0 && thrown[1] > 0);
    assert.equal(i.app.ping(), 7);
    assert.equal(i.state(), 0);
  }
}

// One that traps terminates the instance, though it had no stack left to
// tell on: the trap is kept, and judged at the next entry at the latest.
// An export, a callback, and a callback under an import the export calls.
// Each instance is tried frame after frame until the language has run in
// it, so the first few run with the least stack that takes.
const COPIES = 16;
const traps = [(i) => i.app.trap(), (i) => i.cb(1), (i) => i.app.run(i.h, 1)];
for (const trap of traps) {
  for (let pad = 0; pad < PADS; pad++) {
    const made = [];
    for (let k = 0; k < COPIES; k++) made.push(await start(1));
    for (const i of made) i.h.calling = true;
    const thrown = new Array(COPIES).fill(null);
    let k = 0;
    let ranOn = 0;
    near(pad, () => {
      if (k === COPIES) return;
      const i = made[k];
      // An entry refused is of an instance already terminated: the stack
      // ran out under its export, before the callback.
      let used = false;
      let returned = false;
      try {
        trap(i);
        returned = true;
      } catch (e) {
        thrown[k] = e;
        used = e.message === "Module terminated";
      }
      let ran = false;
      try {
        ran = i.entered() !== 0;
      } catch {}
      if (ran && returned) ranOn++;
      if (used || ran) k++;
    });
    assert.equal(k, COPIES);
    // A call the language ran in never returns: it trapped.
    assert.equal(ranOn, 0);
    // The last had the stack for all of it.
    assert.ok(thrown[COPIES - 1] instanceof WebAssembly.RuntimeError);
    for (const i of made) {
      assert.throws(() => i.app.ping(), terminated);
      assert.equal(i.state(), flag ? 1 : 0);
    }
  }
}

console.log("ok");
