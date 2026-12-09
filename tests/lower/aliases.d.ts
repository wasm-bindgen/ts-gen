// Type aliases: each is declared as `type Name<..> = type;` where it's
// written, and stays transparent: a use reads through it, as before.
// A use names a union alias and a function alias. A declaration adds
// nothing else to the IR.

declare class Point {
  x: number;
}
interface Box<T> {
  value: T;
}

type Id = string;
type Ids = Id[];
type Origin = Point;
type Boxed = Box<Id>;
type Pair<A, B = string> = [A, B];
type Later<T> = Promise<Box<T>>;
declare function list(): Ids;
declare function pair(p: Pair<number>): Later<Id>;

// The empties ride on the alias's type.
type MaybeId = string | undefined;
type NullId = string | null;
type NoId = Id | null | undefined;
declare function find(id: NoId): NullId;

// A reserved name escapes, as a declaration's does.
type Str = string;

declare namespace Geo {
  type Path = Point[];
  // Shadows the global class here, so a path to that one is rooted.
  type Point = [number, number];
  function path(): Path;
  function origin(): Origin;
}

// A namespace of aliases alone is declared for them.
declare namespace Units {
  type Metres = number;
}

declare module "shapes" {
  export type Size = number;
  export interface Square {
    side: Size;
  }
}

// A function alias is declared whether or not a use names it.
type Handler = (id: Id) => void;
type Unused = (p: Point) => Id;
type Next<T> = (next: Next<T>, value: T) => T;
type Handlers = Handler[];
declare function on(h: Handler): void;

// A recursive alias that isn't a function reads `Any` where it recurs.
type Tree = Tree[];

// A union alias is an alias of its union, and an alias of one names it.
type Value = string | number;
type Scalar = Value;
type Values = Value[];
type Bytes = ArrayBuffer | ArrayBufferView;
declare function put(v: Value): Values;
declare function read(): ArrayBuffer;
declare function view(): ArrayBufferView;

// An alias's type that holds a union writes it in place.
type Fields = Record<string, string | boolean>;
type Modes = Array<"r" | "w">;
declare function fields(): Fields;

// A union alias is declared whether or not a use reads it, over its type
// parameters too.
type Lonely = Point | string;
type OneOf<T> = T | string;

// What has no declaration: a type with no IR form, or that holds no
// value, and a name another declaration has.
type Cond<T> = T extends string ? Point : Id;
type Never = never;
type Nothing = void;
/** @throws {Point} */
declare function locate(): void;
type PointErr = Id;
interface Flag {
  mode: "on" | "off";
}
type FlagMode = Id;

// A value of an alias's name that is the class the alias names, `typeof`
// it, is left out: the alias states the class. Any other value of an
// alias's name is renamed beside it.
type Spot = Point;
declare var Spot: typeof Point;
type Corner = Point;
declare var Corner: { readonly origin: Point };
