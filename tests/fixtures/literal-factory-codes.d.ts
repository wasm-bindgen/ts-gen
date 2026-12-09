// A discriminated dictionary whose discriminant is a number literal alias:
// each constructor fills its literal through the setter taking the
// discriminant's primitive, whatever enum the getter reads.

type Code = 200 | 404;
interface Ok {
  code: 200;
  body: string;
}
interface Missing {
  code: 404;
  readonly path: string;
}
interface Either {
  code: Code;
}
