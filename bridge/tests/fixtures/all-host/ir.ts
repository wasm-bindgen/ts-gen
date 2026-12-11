ir 1;

enum Flags: u32 {
  Read = 1;
  Write = 2;
}
enum FlagsOrName {
  Flags(Flags);
  Name(str);
}

export class Counter {
  new(start: u32);
  get value(): u32;
  static zero(): Counter;
}

export namespace util {
  sum(xs: u32[]): u32;
  names(xs: arr<str>): arr<str>;
  counters(xs: arr<Counter>): arr<Counter>;
  maybe(xs: f64[]?): f64[]?;
  boxes(xs: arr<Str?>): arr<Str?>;
  flags(xs: arr<Flags>): arr<Flags>;
  tagged(xs: arr<FlagsOrName>): arr<FlagsOrName>;
  apply(cb: fn(u32) -> u32, x: u32): u32;
}

class Probe {
  bytes(): u8[];
  see(xs: u8[]);
  write(xs: *mut u8[]);
  optWrite(xs: *mut u8[]?);
  peek(xs: *u8[]);
  peekBuf(xs: *buffer);
  list(): arr<u32>;
  seeList(xs: arr<str>);
  rows(): arr<arr<u32>>;
  pairs(): arr<(u32, str)>;
  on(cb: fn(u32) -> str);
  keep(c: Counter);
  nums(): arr<f64!>;
  strs(): arr<str!>;
  probes(): arr<Probe!>;
  gen<T>(): arr<T>;
}
