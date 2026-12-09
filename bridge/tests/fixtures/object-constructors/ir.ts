ir 1;

// Object constructors (§7): a fill over `{}`. Each required property is a
// parameter, an absent optional parameter's field isn't created, a
// parent's property is a field like any other, and a discriminated union
// has a constructor per branch, its discriminant a constant.
enum Kind {
  @js("a") A;
  @js("b") B;
}
enum Source {
  Text(str);
  Bytes(u8[]);
}
interface Base {
  get id(): f64;
  set id(value: f64);
}
interface Keep extends Base {
  @js(object = { id = id, a = a, b = b })
  new(id: f64, a: str, b: str?);
  get a(): str;
  set a(value: str);
  get b(): str?;
  set b(value: str);
  get c(): f64?;
  set c(value: f64);
}
interface Disc {
  @js(object = { kind = "a", id = id })
  new a(id: str);
  @js(object = { kind = "b" })
  new b();
  get kind(): Kind;
  get id(): str?;
}
interface Mail {
  @js(object = { from = from, "reply-to" = to })
  new(from: union Source, to: str!);
  get from(): Source;
  get "reply-to"(): str!;
}
interface Renamed {
  // A field names the JS property, which a getter may rename.
  @js(object = { "kebab-case" = v })
  new(v: str);
  @js(name = "kebab-case") get kebabCase(): str;
  @js(name = "kebab-case") set kebabCase(value: str);
}
class Sink {
  static keys(o: Any): str;
  // An argument's fill names the JS property too.
  @js(name = "keys", args = (r? { "kebab-case" = v }))
  static refill(r: Renamed?, v: str): str;
  // An object constructor in an expression is the same fill.
  @js(name = "keys", let d = Disc."new:a"(id), let k = Keep.new(n, id, d.id), args = ([d, k]))
  static made(n: f64, id: str): str;
  // A fill is an expression: a new object as an argument, or as a field.
  @js(name = "keys", args = ({ n = n, inner = { id = id, none = undefined } }))
  static literal(n: f64, id: str): str;
}
