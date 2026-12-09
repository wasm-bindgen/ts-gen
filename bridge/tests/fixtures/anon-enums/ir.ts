ir 1;

class ReadableStream {}
class Request {}

type Method = "GET" | "POST";
enum Mode {
  @js("cors") Cors;
  @js("same-origin") SameOrigin;
  @fallback Unknown;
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
type Body = str | u8[] | ReadableStream;
type Data = str | buffer;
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
type Arg = future<u32> | str | Init;
type Strict = u8 | str;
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
type Either = Init | Named;
type Sized = f64 | "auto" | str;
type Count = f64 | u32;
type Index = u32 | f64;

class Probe {
  method(v: Method): "GET" | "POST";
  optMethod(v: ("GET" | "POST")?): Method?;
  mode(v: Mode): Mode;
  flags(v: Flags): Flags;
  optFlags(v: Flags?): Flags?;
  small(v: Small): Small;
  body(v: Body): str | u8[] | ReadableStream;
  optBody(v: Body?): (str | u8[] | ReadableStream)?;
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
  either(): Init | Named;
  sized(): f64 | "auto" | str;
  count(): Count;
  index(): u32 | f64;
}
