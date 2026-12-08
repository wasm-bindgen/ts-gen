ir 1;

// workers-types: `data: number[][]`.
interface AiTextEmbeddingsOutput {
  @js(object)
  new();
  get data(): arr<arr<f64>>;
  set data(value: arr<arr<f64>>);
}

// lib.dom: `type HeadersInit = [string, string][] | Headers`.
class Headers {}
enum HeadersInit {
  TupleArray(arr<(str, str)>);
  Headers(Headers);
}
interface RequestInit {
  @js(object)
  new();
  get headers(): HeadersInit?;
  set headers(value: union HeadersInit);
}

// What else an element holds: a carrier enum, an arm with several
// payloads, arms a `@js` entry or the `@fallback` takes, and a literal.
enum Mode: u8 {
  Read = 1;
  Write = 2;
}
enum Cell {
  Span(u8, arr<u8>);
  Text(str);
}
enum Reason extends err {
  @js(instance = DOMException[name = "AbortError"], new = DOMException, args = ($payload, "AbortError")) Aborted(Str);
}
enum Part {
  Rows(arr<(str, str)>);
  @fallback Other(Any);
}
interface Sizes {
  get width(): u32;
}
class Keys {
  static of<K in keyof Sizes>(): arr<(K, u32)>;
}

interface Shapes {
  get pairs(): arr<(str, str)>;
  set pairs(value: arr<(str, str)>);
  get cube(): arr<arr<arr<u8>>>;
  set cube(value: arr<arr<arr<u8>>>);
  get rows(): arr<(str, arr<u8>)>;
  set rows(value: arr<(str, arr<u8>)>);
  get inits(): arr<HeadersInit>;
  set inits(value: arr<HeadersInit>);
  get chunks(): arr<u8[]>;
  set chunks(value: arr<u8[]>);
  get gaps(): arr<arr<str?>?>;
  set gaps(value: arr<arr<str?>?>);
  get nulls(): arr<arr<str!>>;
  set nulls(value: arr<arr<str!>>);
  get cells(): arr<Cell>;
  set cells(value: arr<Cell>);
  get marks(): arr<(Mode, str?)?>;
  set marks(value: arr<(Mode, str?)?>);
  get reasons(): arr<Reason>;
  set reasons(value: arr<Reason>);
  get parts(): arr<Part>;
  set parts(value: arr<Part>);
}

export namespace app {
  grid(v: arr<arr<f64>>): arr<arr<f64>>;
  pairs(v: arr<(str, str)>): arr<(str, str)>;
  cube(v: arr<arr<arr<u8>>>): arr<arr<arr<u8>>>;
  rows(v: arr<(str, arr<u8>)>): arr<(str, arr<u8>)>;
  inits(v: arr<HeadersInit>): arr<HeadersInit>;
  chunks(v: arr<u8[]>): arr<u8[]>;
  gaps(v: arr<arr<str?>?>): arr<arr<str?>?>;
  nulls(v: arr<arr<str!>>): arr<arr<str!>>;
  cells(v: arr<Cell>): arr<Cell>;
  marks(v: arr<(Mode, str?)?>): arr<(Mode, str?)?>;
  reasons(v: arr<Reason>): arr<Reason>;
  parts(v: arr<Part>): arr<Part>;
  init(v: HeadersInit): HeadersInit;
  opts(v: arr<str?>): arr<str?>;
}
