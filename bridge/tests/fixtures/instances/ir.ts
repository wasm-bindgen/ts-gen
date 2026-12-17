ir 1;

class Shape {}
// No JS global: `Absent` has no value at runtime.
class Absent {}
interface Plain {}
@js(instance = [kind = "ok"]) interface Ok {}
@js(instance = [kind = "fail"] | [kind = "fatal", code = 1]) interface Fail {}
@js(instance = Shape[sides = 4]) interface Square extends Shape {}
@js(instance = Square[color = "red"]) interface RedSquare extends Square {}
@js(instance = RangeError[coded = true]) interface Coded {}
@js(instance = Absent[tag = "a"]) interface TaggedAbsent extends Absent {}
// No `instance`: tested as any object, though each is a `Shape`.
interface Solid extends Shape {}
// Told from a `Shape` by a property it adds, in any object.
@js(instance = [volume]) interface Cube extends Shape {}
@js(instance = Cube[lid, color = "red"]) interface Box extends Cube {}

enum Outcome {
  Ok(Ok);
  Fail(Fail);
}
enum Thing {
  Red(RedSquare);
  Square(Square);
  Shape(Shape);
  @js(instance = [tagged = true]) Tagged(Plain);
  Gone(TaggedAbsent);
  Plain(Plain);
  N(f64);
}
enum Either {
  Shape(Shape);
  Solid(Solid);
}
enum Sized {
  Box(Box);
  Cube(Cube);
  Shape(Shape);
}
// One role is both's: `Listed` is told from `Easy` by the kind of value
// its `content` holds, in the enum's own test of it.
@js(instance = [role = "user"] | [role = "system"]) interface Listed {}
@js(instance = [role = "user"] | [role = "assistant"] | [role = "system"]) interface Easy {}
enum Message {
  @js(instance = Listed[content: arr]) Listed(Listed);
  Easy(Easy);
}
enum Kinds {
  @js(instance = [p: str]) Text(Plain);
  @js(instance = [p: f64]) Num(Plain);
  @js(instance = [p: bool]) Flag(Plain);
  @js(instance = [p: bigint]) Big(Plain);
  @js(instance = [p: arr]) List(Plain);
  @js(instance = [p: Shape]) Shaped(Plain);
  @js(instance = [p: Absent]) Gone(Plain);
  @js(instance = [p: RangeError]) Ranged(Plain);
  Plain(Plain);
}
@js(instance = [at: Shape, list: arr]) interface Placed {}
@js(instance = [at: Absent]) interface Lost {}
enum Fault extends err {
  @js(instance = DOMException[name = "AbortError"], args = ($payload, "AbortError")) Abort(Str);
  @js(instance = Coded[code = 7]) Seven(Str);
  @js(instance = [kind = "soft"]) Soft(Str);
  @js(instance = [kind = "only"], args = ("only")) Only(Str);
  @js(instance = TypeError[code = 1], new = Made, args = ("fixed", undefined, $payload)) Fixed(Str);
  @js(instance = Plain) Bare(Str);
  @js(instance = [detail: arr]) Detailed(Str);
}
@js(name = "MadeError") class Made {}

outcome(): Outcome;
thing(): Thing;
either(): Either;
sized(): Sized;
cube(): Cube;
square(): Square;
ok(): Ok?;
tagged(): TaggedAbsent;
message(): Message;
kinds(): Kinds;
placed(): Placed;
lost(): Lost;
risky(): unit throws Fault;
export take(o: Ok): u32;
export fail(arm: u32): unit throws Fault;
