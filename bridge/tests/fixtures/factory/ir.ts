ir 1;

class Probe {
  str(v: str): str;
}

export namespace util {
  add(a: u32, b: u32): u32;
  len(s: str): u32;
  enum Tone {
    @js("a") A;
    @js("b") B;
    static pick(i: u32): u32;
  }
}
