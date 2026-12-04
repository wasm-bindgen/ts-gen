ir 1;
with std;

enum Kind {
  @js("x") X;
  @js("y") Y;
  @js("z") Z;
}
class Event {
  kind(k: Kind): Kind;
}
class List {
  static one(): List;
}
