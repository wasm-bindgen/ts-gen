ir 1;

class Stream {}

enum Body {
  Text(str);
  Num(f64);
  Stream(Stream);
}
enum Id {
  Name(str);
  Num(u32);
}

class Sink {
  write(b: Body): u32;
  pair(a: Id, b: Id): u32;
  opt(b: Body?): u32;
  nul(b: Id!): u32;
  both(b: Id?!): u32;
  set body(b: Body);
}
