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
enum Kept {
  Absent(Absent);
  Shape(Shape);
  N(f64);
}
enum Fault extends err {
  @js(instance = DOMException[name = "AbortError"], args = ($payload, "AbortError")) Abort(Str);
  @js(instance = Coded[code = 7]) Seven(Str);
  @js(instance = [kind = "soft"]) Soft(Str);
  @js(instance = [kind = "only"], args = ("only")) Only(Str);
  @js(instance = TypeError[code = 1], new = Made, args = ("fixed", undefined, $payload)) Fixed(Str);
  @js(instance = Plain) Bare(Str);
}
@js(name = "MadeError") class Made {}

outcome(): Outcome;
thing(): Thing;
either(): Either;
sized(): Sized;
kept(): Kept;
cube(): Cube;
square(): Square;
ok(): Ok?;
tagged(): TaggedAbsent;
risky(): unit throws Fault;
export take(o: Ok): u32;
export fail(arm: u32): unit throws Fault;
