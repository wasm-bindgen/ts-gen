import { assert } from "./harness.mjs";

class Api {
  constructor() {
    this.resolvers = [];
  }
  later() {
    return new Promise((r) => this.resolvers.push(r));
  }
  // Reenters a promising call on `other`, which suspends.
  poke() {
    if (this.quiet) return 1;
    // A sync call that throws, which JS catches.
    if (this.boom) {
      assert.throws(() => app.hold(this.boom), (e) => e.name === "NotFoundError");
      return 1;
    }
    this.inner = app.run(this.other);
    return 1;
  }
}
globalThis.Api = Api;

const { instantiate, app } = await import("./bridge.js");
const fs = await import("node:fs");
const compile = (f) => new WebAssembly.Module(fs.readFileSync(f));
instantiate(compile("lang.wasm"), compile("bridge.wasm"));

// The sync call's error stays its own while the reentrant call is
// suspended, and the reentrant call doesn't take it when it resumes.
const s = new Api();
s.other = new Api();
assert.throws(() => app.hold(s), (e) => e instanceof DOMException && e.name === "NotFoundError");
s.other.resolvers[0](5);
assert.equal(await s.inner, 5);
// A resumed call's error survives a sync call under it that throws.
const l = new Api();
l.boom = new Api();
l.boom.quiet = true;
const pl = app.late(l);
l.resolvers[0](1);
await assert.rejects(pl, (e) => e instanceof DOMException && e.name === "NotFoundError");
console.log("done");
