ir 1;
lib std;

enum Kind {
  @js("a") A;
  @js("b") B;
}
class Date {
  kind(k: Kind): Kind;
}
@js(name = "Array")
class List {
  static of(x: f64): List;
}
