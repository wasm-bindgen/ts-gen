ir 1;

class Request {}
enum Method {
  @js("GET") Get;
  @js("POST") Post;
}
interface Sizes {
  get width(): u32;
}

class Keys {
  static echo<K in keyof Sizes>(key: K): K;
}

class Probe {
  u8(): u8;
  f64(): f64;
  str(): str;
  bytes(): u8[];
  nums(): arr<u32>;
  pair(): (u32, str);
  method(): Method;
  request(): Request;
  maybe(): Request?;
  nul(): Request!;
  any<T>(): T;
  on(cb: fn(u8) -> u8);
  both(cb: fn(u16) -> u16);
  mixed(cb: fn(u8) -> u32);
  hostFn(): fn() -> u8;
  later(): future<u8>;
}

export namespace app {
  u8(x: u8): u8;
  f64(x: f64): f64;
  len(s: str): u32;
  bytes(b: u8[]): u32;
  nums(a: arr<u32>): u32;
  pair(p: (u32, str)): u32;
  method(m: Method): u32;
  request(r: Request): bool;
  maybe(r: Request?): bool;
  nul(r: Request!): bool;
  pick<K in keyof Sizes>(key: K): u32;
  handler(): fn(i8) -> i8;
  shared(): fn(u16) -> u16;
  run(f: fn() -> i8): i8;
  wait(f: future<i8>): bool;
}

module "cloudflare:workers" {
  class Env {
    static u8(): u8;
    static on(cb: fn(u8) -> i16);
  }
  export { Env };
}

module "some-package" {
  class Pkg {
    static u8(): u8;
    static mixed(cb: fn(u8) -> u32);
  }
  export { Pkg };
}

module "./lib.mjs" {
  class Lib {
    static u8(): u8;
  }
  export { Lib };
}

module "https://esm.sh/remote" {
  class Remote {
    static u8(): u8;
  }
  export { Remote };
}
