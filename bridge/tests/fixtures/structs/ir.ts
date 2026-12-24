ir 1;

class Request {}

struct Point {
  x: f64;
  y: f64;
  label: str?;
}

// No field of it is ever `undefined`.
struct Size {
  w: u32;
  h: u32;
}

// What a field holds: a name that is no identifier, a `T!`, an array and
// a class.
struct Style {
  "line-width": u32;
  color: str;
  note: str!;
  dash: arr<u8>?;
  owner: Request?;
}

// A struct and a tuple in a struct.
struct Line {
  from: Point;
  to: Point?;
  style: Style;
  ends: (u32, bool);
}

// A field of the name an object literal gives its prototype by, set by
// the literal and after it.
struct Proto {
  __proto__: u32;
  tag: str?;
}
struct Late {
  tag: str?;
  __proto__: u32;
}

enum Shape {
  Dot(Point);
  Name(str);
  Count(u32);
}

class Probe {
  makePoint(): Point;
  seePoint(v: Point);
  makeOptPoint(): Point?;
  seeOptPoint(v: Point?);
  makeNullPoint(): Point!;
  seeNullPoint(v: Point!);
  makeSize(): Size;
  seeSize(v: Size);
  makeStyle(): Style;
  seeStyle(v: Style);
  makeLine(): Line;
  seeLine(v: Line);
  makeOptStyle(): Style?;
  seeOptStyle(v: Style?);
  makeProto(): Proto;
  seeProto(v: Proto);
  makeLate(): Late;
  seeLate(v: Late);
  makePair(): (u32, Point);
  seePair(v: (u32, Point));
  makePoints(): arr<Point>;
  seePoints(v: arr<Point>);
  makeOptPoints(): arr<Point?>?;
  seeOptPoints(v: arr<Point?>?);
  makeLines(): arr<Line>;
  seeLines(v: arr<Line>);
  makeShape(): Shape;
  seeShape(v: Shape);
  makeShapes(): arr<Shape>;
  seeShapes(v: arr<Shape>);
  makeLater(): future<Point>;
  seeLater(v: future<Point>);
  on(cb: fn(Point) -> Point);
}

export namespace app {
  mirror(p: Point): Point;
  restyle(l: Line): Line;
  styled(s: Style?): Style?;
  path(ps: arr<Point>): arr<Point>;
  shape(s: Shape): Shape;
}
