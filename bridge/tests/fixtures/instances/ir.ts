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

enum Outcome {
  Ok(Ok);
  Fail(Fail);
}
enum Thing {
  Plain(Plain);
  Shape(Shape);
  Square(Square);
  Red(RedSquare);
  @js(instance = [tagged = true]) Tagged(Plain);
  N(f64);
  Gone(TaggedAbsent);
}
enum Fault extends err {
  @js(instance = DOMException[name = "AbortError"], new = DOMException, args = ($payload, "AbortError")) Abort(Str);
  @js(instance = Coded[code = 7], new = RangeError) Seven(Str);
  @js(instance = [kind = "soft"]) Soft(Str);
  @js(instance = [kind = "only"], args = ("only")) Only(Str);
  @js(instance = TypeError[code = 1], new = Made, args = ("fixed", undefined, $payload)) Fixed(Str);
}
@js(name = "MadeError") class Made {}

outcome(): Outcome;
thing(): Thing;
square(): Square;
ok(): Ok?;
tagged(): TaggedAbsent;
risky(): unit throws Fault;
export take(o: Ok): u32;
export fail(arm: u32): unit throws Fault;
