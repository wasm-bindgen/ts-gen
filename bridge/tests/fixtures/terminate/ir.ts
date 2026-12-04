ir 1;

// What terminates the instance (§15): a call into the language unwound by
// what Wasm can't catch. The host calls the language back under an import
// with `throws`, under one that folds, and through a callback that folds.
class Host {
  each(cb: fn(u32)) throws;
  soon(cb: fn(u32)): future<u32>;
  chain(cb: fn(u32) -> future<u32>): future<u32>;
  name(): str throws;
}

export namespace app {
  run(h: Host, how: u32): u32;
  ping(): u32;
  all(xs: arr<str>): u32;
  both(s: str, n: u32): u32;
}
