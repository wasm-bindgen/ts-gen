//! @ts-gen --lib-name enums

// Enums and unions: a TypeScript `enum` is an enum, whose repeated values
// are aliases; a literal union is written where it's used, a named one as
// the alias it is; a union with value types is a union of them; and a
// type parameter bounded by a literal union is bounded `in` it.

declare enum Level {
  Low = 1,
  High = 2,
  Max = 2,
}

declare const enum Format {
  Text = "text",
  Json = "json",
  Default = "text",
}

type Unit = "day" | "hour";

declare namespace Time {
  type Body = string | ArrayBuffer | ReadableStream;
  function add(amount: number, unit: Unit): void;
  function send(body: Body): void;
  function round<U extends Unit>(unit: U): U;
}

declare function level(): Level;
declare function format(f: Format): void;
declare function align(where: "start" | "end"): void;

type Base = "a" | "b";
type More = Base | "c";
type Code = 200 | 404 | -1;
declare function more(m: More): void;
declare function base(): Base;
declare function code(): Code;
declare function retry(c: 1 | 2 | 3): void;
declare function ratio(): 0.5 | 1;
declare function big(n: bigint): bigint;

// A property over a literal union and another literal is written as the
// one union it reads as, the alias first, as is one over two literal
// unions, a variable and a static property. A parameter keeps the literal
// as a constant.
type Tail = "y" | "z";
type Last = "y" | "z";
interface Region {
  code?: Base | "z";
  pair?: Base | Tail;
  // A union that holds another is the one union, but a literal the union
  // holds merges nothing, and stays a constant beside it.
  wide?: Base | More;
  same?: Base | "a";
  twin?: Tail | "y";
}
declare function region(code: Base | "z"): void;
declare var zone: Base | "z";
declare class Zones {
  static zone: Base | "z";
}

// What `Exclude` leaves of a literal union is the union of what's left,
// where it's read and where it's written: integers, also beside `null`,
// and an open set.
type Grade = 0 | 1 | 2 | "auto";
type Span = "hour" | "minute" | (string & {});
interface Scale {
  grade: Exclude<Grade, "auto">;
  maybe?: Exclude<Grade, "auto"> | null;
}
declare class Timer {
  set span(s: Exclude<Span, "hour">);
}
declare function grade(g: Exclude<Grade, "auto">): Exclude<Grade, "auto">;
declare function spanned(s: Exclude<Span, "hour">): Exclude<Span, "hour">;

// What it leaves beside a boolean is written as a part of that union, as
// an anonymous union's is.
type Tone = "soft" | "loud" | true | "off";
type Rank = 1 | 2 | true | "off";
type Tint = "warm" | "cool" | (string & {}) | true | 0;
interface Mix {
  tone: Exclude<Tone, "off">;
}
declare function rank(r: Exclude<Rank, "off">): void;
declare function ranked(): Exclude<Rank, "off">;
declare function tint(t: Exclude<Tint, 0>): void;
declare function tinted(): Exclude<Tint, 0>;

// An `Exclude` spelled as another, over other literals, is its own union.
declare namespace Fine {
  type Grade = 0 | 5 | 10 | "auto";
  type Span = "hour" | "week" | (string & {});
}
interface Marks {
  grade: Exclude<Fine.Grade, "auto">;
  span: Exclude<Fine.Span, "hour">;
}
declare function marks(g: Exclude<Fine.Grade, "auto">, s: Exclude<Fine.Span, "hour">): void;

// An enum merged with a namespace takes its members as statics.
declare enum Color {
  Red = 1,
  Green = 2,
}
declare namespace Color {
  function parse(s: string): Color;
  const all: Color[];
}

// The same-named static of another enum is that enum's own.
declare enum Shade {
  Dark = 1,
  Light = 2,
}
declare namespace Shade {
  function parse(s: string): Shade;
}

// An open literal set keeps its literals, and any other string in the
// `Str` that ends it. A union written in place isn't the alias that holds
// its arms.
type Mode = "fast" | "slow" | string;
declare function mode(m: Mode): Mode;
declare function speed(m: "fast" | "slow" | string, hint?: "x" | (string & {})): void;
declare function tier(): "lo" | "hi" | string | number | null;

// Number literals beside `number` are an open set too, each arm named by
// its number, its sign and its point included.
declare function openStatus(): 200 | -1 | 0.5 | 1e-7 | number;

// An anonymous literal union has no name: each use writes it, a
// parameter, a property, a result and a variable alike.
declare class CompressionStream {
  constructor(format: "gzip" | "deflate" | "deflate-raw");
}
declare class DecompressionStream {
  constructor(format: "gzip" | "deflate" | "deflate-raw");
  readonly format: "gzip" | "deflate" | "deflate-raw";
}
interface Canvas {
  fit: "cover" | "contain";
  crop: "cover" | "contain";
  quality: 1 | 2 | 3;
  hint: "auto" | (string & {});
  draw(fit: "cover" | "contain", mode: "fill" | "stroke"): "done" | "queued";
  clear(mode: "all" | "dirty", quality?: 1 | 2 | 3): void;
}
declare function paint(mode: "fill" | "stroke"): "done" | "queued";
declare const theme: "light" | "dark";

// A union lists its arms as it is written: a literal where it's written,
// a literal that widens as its primitive, a `buffer` where the first of
// its classes is, and an open set's `string` as its `Str`, last. The same
// members in another order are another union.
interface Shape {
  hidden: boolean | "until-found";
  size: number | "auto" | ReadableStream;
  fill: "none" | ArrayBufferView | string | ArrayBuffer | "auto";
}
declare function pad(to: 2 | 4 | string): void;
declare function span(of: ReadableStream | "all"): void;
declare function unspan(of: "all" | ReadableStream): void;

// A numeric enum reads as a number, so beside `number` the arm declared
// first reads both.
declare function levelOrNumber(): number | Level;

// Arms of the same words are one arm to a generator, which recases them:
// the first keeps its name, and each later one its spelling before the
// next number.
type Method = "GET" | "get" | "Get" | "g-e-t";
type Enc = "utf8" | "UTF8" | "utf-8" | "UTF-8";
declare function request(method: Method, enc?: Enc): void;
