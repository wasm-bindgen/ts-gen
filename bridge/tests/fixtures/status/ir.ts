ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], new = DOMException, args = ($payload, "NotFoundError")) NotFound(Str);
}

class Probe {
  get(key: u32): (u32, f64) throws KvError;
  size(): u32;
  name(): str;
  me(): Probe;
  touch();
  on(cb: fn(u32) -> u32);
  later(): future<u32>;
}

class Base {
  new();
}

export class Item extends Base {
  @js(super = ()) new(x: u32);
}

export namespace app {
  lookup(key: u32): u32 throws KvError;
  run(p: Probe, x: u32): u32;
  keep(p: Probe, q: Probe, how: u32): u32;
  swallow(q: Probe, how: u32): u32;
  fresh(): u32;
  count(x: u32): u32 throws KvError;
  bare(): u32;
  echo(p: Probe, fail: u32): Probe throws KvError;
  pair(p: Probe): (u32, Probe);
}
