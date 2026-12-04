ir 1;

class Target {
  on(cb: fn(u32) -> u32);
  fire(x: u32): u32;
  each(cb: fn(u32)) throws;
  soon(cb: fn(u32)): future<u32>;
}

export namespace app {
  listen(t: Target, base: u32);
  forget();
  guarded(t: Target, s: str): u32;
  keep(s: str, t: Target);
  kept(): str;
  pick(xs: arr<Target>, i: u32): Target;
  nested(t: Target, mode: u32): u32;
  folded(t: Target, mode: u32): u32;
  last(): future<u32>;
  terminate();
}
