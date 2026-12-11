ir 1;

enum Digits {
  @js("auto") Auto;
  @js(true) True;
  @js(0) Zero;
}

export namespace util {
  id<T in (u32, str)>(x: T): T;
  pick<T in (f64, bool)>(a: T, b: T): T;
  either<T>(x: T): T;
  digit<T in (Digits, str)>(x: T): T;
}
