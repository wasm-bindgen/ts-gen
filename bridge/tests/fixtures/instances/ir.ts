ir 1;

class Shape {}
interface Plain {}
@js(instance = [kind = "ok"]) interface Ok {}
@js(instance = [kind = "fail"] | [kind = "fatal", code = 1]) interface Fail {}
@js(instance = Shape[sides = 4]) interface Square extends Shape {}
@js(instance = Square[color = "red"]) interface RedSquare extends Square {}
@js(instance = RangeError[coded = true]) interface Coded {}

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
}
enum Fault extends err {
  @js(instance = DOMException[name = "AbortError"], args = ($payload, "AbortError")) Abort(Str);
  @js(instance = Coded[code = 7]) Seven(Str);
  @js(instance = [kind = "soft"]) Soft(Str);
  @js(instance = [kind = "hard"], new = RangeError) Hard(Str);
  @js(instance = TypeError[code = 1], new = RangeError, args = ("fixed", undefined, $payload)) Fixed(Str);
}

outcome(): Outcome;
thing(): Thing;
square(): Square;
ok(): Ok?;
risky(): unit throws Fault;
export take(o: Ok): u32;
export fail(arm: u32): unit throws Fault;
