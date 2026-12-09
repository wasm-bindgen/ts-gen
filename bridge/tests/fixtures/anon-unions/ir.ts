ir 1;

class Stream {}

type Body = str | f64 | Stream;
type Id = str | u32;

class Sink {
  write(b: union Body): u32;
  pair(a: union Id, b: union str | u32): u32;
  opt(b: union (str | f64 | Stream)?): u32;
  nul(b: union Id!): u32;
  both(b: union (str | u32)?!): u32;
  set body(b: union Body);
}
