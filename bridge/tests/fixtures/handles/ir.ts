ir 1;

enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], args = ($payload, "NotFoundError")) NotFound(Str);
  @js(instance = RangeError[code = 7]) Coded(Str);
}

enum Flags: u32 {
  Read = 1;
  Write = 2;
}

export class Counter {
  new(start: u32);
  get value(): u32;
  set value(v: u32);
  inc(by: u32): u32;
  label(prefix: str): str;
  same(other: Counter?): bool;
  pick(x: u32): str;
  pick(x: str): str;
  fail(): unit throws KvError;
  static zero(): Counter;
}

class Base {
  new();
  baseName(): str;
}

export class Sub extends Base {
  @js(super = ()) new(x: u32);
  twice(): u32;
  static make(): Sub;
  static stray(): Sub;
}

class Needy {
  new(x: u32);
}

export class Orphan extends Needy {
  new(x: u32);
  static make(): Orphan;
}

class Plain {}

export class Dual extends Plain {
  new(x: Any);
  new(x: str);
}

export class Rest extends Plain {
  new();
  @js(args = (opts? { tag = t })) new(opts: Any?, t: Any?);
}

export namespace util {
  twice(x: u32): u32;
  make(n: u32): Counter;
  stray(): Counter;
  apply(cb: fn(u32) -> u32, x: u32): u32;
  maybe(c: Counter?): Counter?;
  names(): arr<str>;
  @js(args = (b, undefined, a)) swap(a: u32, b: u32): u32;
  @js(name = "opt", args = (x, opts? { mode = "fast", tag = t })) fast(x: u32, opts: Any?, t: Any?): u32;
  @js(name = "opt", args = (x, opts? { mode = "slow" })) slow(x: u32, opts: Any?): u32;
  @js(args = (Mode.FAST)) fastOnly(): u32;
  @js(name = "arity") arity0(): u32;
  @js(name = "arity") arity2(a: u32, b: u32): u32;
  @js(name = "either") eitherNum(x: u32): u32;
  @js(name = "either") eitherAny<T>(x: T): u32;
  flag(a: Flags): u32;
  flag(a: str): u32;
  wide(a: i64): u32;
  wide(a: u16): u32;
}

class Mode {
  static get FAST(): str;
}

export version(): str;

class Target {
  listen(@once cb: fn(u32));
  listenOpt(@once cb: fn(u32)?);
  listenBoth(@once cb: fn(u32)?!);
  on(cb: fn(u32) -> str);
  keep(c: Counter);
  give(): Counter;
}
