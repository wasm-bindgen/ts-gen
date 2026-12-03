ir 1;

class Probe {
  flags(v: bool!, w: bool?);
  pair(v: (f64!, f64?));
  maybe(v: str?!): str?!;
  boxed(v: Str?!): Str?!;
  any(v: Any): Any;
  anyNull(v: Any!): Any!;
  anyOpt(v: Any?): Any?;
  get missing(): str!;
  get loose(): str?;
  get count(): u32!;
  get held(): Str!;
}
