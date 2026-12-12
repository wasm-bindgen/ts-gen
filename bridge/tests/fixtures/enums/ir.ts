ir 1;

class ReadableStream {}
class Request {}

enum Method {
  @js("GET") Get;
  @js("POST") Post;
  Latest = .Post;
  static parse(s: str): Method;
  static get fallback(): Method;
}
enum Mode {
  @js("cors") Cors;
  @js("same-origin") SameOrigin;
  @fallback Unknown;
}
enum Digits {
  @js("auto") Auto;
  @js(true) True;
  @js(0) Zero;
  @js(-1) NegOne;
}
enum Ratio {
  @js(0.5) Half;
  @js(200) Ok;
  @fallback Other(F64);
}
enum Wrapped {
  Digits(Digits);
  Text(str);
}
enum Flags: u32 {
  Read = 1;
  Write = 2;
  ReadWrite = 3;
}
enum Small: i8 {
  Neg = -1;
  Pos = 1;
}
enum Body {
  Text(str);
  Bytes(u8[]);
  Stream(ReadableStream);
}
class ArrayBuffer {}
interface ArrayBufferView {}
enum Data {
  Text(str);
  Buffer(buffer);
}
enum Value {
  Num(f64);
  Flag(bool);
  Big(i64);
  Pair(u32, str);
  Inner(Method);
  Many(arr<Request>);
  @fallback Other(Any);
}
interface Init {
  get url(): str;
}
enum Arg {
  Later(future<u32>);
  Url(str);
  Init(Init);
}
enum Strict {
  Num(u8);
  Name(str);
}
enum DateUnit {
  @js("year") Year;
  @js("day") Day;
}
enum TimeUnit {
  @js("hour") Hour = 3;
  @js("minute") Minute;
}
enum AnyUnit extends DateUnit, TimeUnit {
  @js("week") Week;
}
enum Gapped {
  Num(u8) = 5;
  Name(str);
}
enum Pick {
  Stream(ReadableStream!);
  @fallback Other(Any);
}
enum Wide {
  Name(str);
  @fallback Other(Any);
}
enum Tri {
  Name(str?!);
  Num(u32);
}
interface Named {}
enum Either {
  Init(Init);
  Named(Named);
}
enum Sized {
  Num(f64);
  @js("auto") Auto;
  Text(str);
}
enum Count {
  Num(f64);
  Index(u32);
}
enum Index {
  Index(u32);
  Num(f64);
}
enum BigOrNum {
  Big(i64);
  Num(u16);
}
enum BigOrAny {
  Big(u64);
  @fallback Other(Any);
}
enum FlagsOrName {
  Flags(Flags);
  Name(str);
}
enum NumOrFlags {
  Num(f64);
  Flags(Flags);
}

class Probe {
  method(v: Method): Method;
  optMethod(v: Method?): Method?;
  mode(v: Mode): Mode;
  digits(v: Digits): Digits;
  optDigits(v: Digits?): Digits?;
  ratio(v: Ratio): Ratio;
  wrapped(v: Wrapped): Wrapped;
  flags(v: Flags): Flags;
  optFlags(v: Flags?): Flags?;
  small(v: Small): Small;
  body(v: Body): Body;
  optBody(v: Body?): Body?;
  data(v: Data): Data;
  value(v: Value): Value;
  strict(v: Strict): Strict;
  arg(): Arg;
  unit(v: AnyUnit): AnyUnit;
  time(v: TimeUnit): TimeUnit;
  gapped(v: Gapped): Gapped;
  maybe(v: str?!): str?!;
  pick(): Pick;
  wide(): Wide!;
  tri(): Tri;
  either(): Either;
  sized(): Sized;
  count(): Count;
  index(): Index;
  bigOrNum(v: BigOrNum): BigOrNum;
  bigOrAny(): BigOrAny;
  flagsOrName(v: FlagsOrName): FlagsOrName;
  numOrFlags(): NumOrFlags;
}
