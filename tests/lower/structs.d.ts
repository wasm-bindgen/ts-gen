//! @ts-gen --attr Margin=struct

// `@tw-struct` on a dictionary lowers it to a `struct`, a plain object that
// crosses by value: a field per property, each of the type its getter
// would read, a parent's before its own, and no object constructor, getter
// or setter. A use names the struct. `--attr <Name>=struct` states the tag
// from the command line.

/**
 * A point.
 * @tw-struct
 */
interface Point {
  x: number;
  y: number;
  /** What it is called. */
  label?: string;
}

// An untagged parent's properties are the struct's, and the parent stays
// the interface it is; a struct's are flattened the same way.
interface Named {
  name: string;
}
/** @tw-struct */
interface Sized extends Named {
  width: number;
  height: number;
}
/** @tw-struct */
interface Box extends Sized {
  depth?: number;
  // Redeclared, so it is read as this declaration types it.
  name: "box";
}

// An alias of one object type is a struct, `readonly` or not.
/** @tw-struct */
type Range = { readonly start: number; end: number | null };
interface Margin {
  "margin-top": number;
  "margin-bottom"?: number;
}

// A field is typed as a getter reads it: a `@tw-abi` scalar, a union as
// the enum of its arms, a function, a class by reference. It keeps its
// doc, `@deprecated` and features.
/** @tw-struct */
interface Style {
  /** @tw-abi u8 */
  weight: number;
  /** @deprecated Use `weight`. */
  bold?: boolean;
  width: number | string;
  /**
   * The lengths of its dashes.
   * @tw-feature dashes
   */
  dash: number[] | null;
  origin: Point;
  owner: Shape;
  on?: (at: Point) => void;
}

declare class Shape {
  box(): Box;
  fit(range: Range, margin?: Margin): Sized;
  style: Style;
  either(of: Point | string): void;
  // A struct bounds no type parameter.
  pick<T extends Point>(of: T): T;
}

declare namespace Geo {
  /** @tw-struct */
  interface Rect {
    min: Point;
    max: Point;
  }
  function bounds(points: Point[]): Rect;
}

// A struct reaches itself only as a type argument of a class or an
// interface, which holds a reference.
interface Cell<T> {
  get(): T;
}
/** @tw-struct */
interface Linked {
  value: number;
  next: Cell<Linked> | null;
}

// What is tagged and is no struct lowers as it does untagged, with a
// warning: anything but a dictionary, a generic one, one with an index
// signature, a union of object types, one that reaches itself, and one
// that a declaration that is no struct extends.
/** @tw-struct */
declare class Tagged {
  size: number;
}
/** @tw-struct */
interface Api {
  name: string;
  fetch(): void;
}
/** @tw-struct */
interface Held<T> {
  value: T;
}
/** @tw-struct */
interface Open {
  id: string;
  [key: string]: string;
}
/** @tw-struct */
interface Empty {}
/** @tw-struct */
type Outcome = { ok: true; value: number } | { ok: false; error: string };
/** @tw-struct */
type Either = { left: number } | { right: string };
/** @tw-struct */
interface Tree {
  value: number;
  children: Tree[];
}
/** @tw-struct */
interface Base {
  id: string;
}
interface Derived extends Base {
  extra: number;
}
declare function left(
  api: Api,
  held: Held<number>,
  open: Open,
  empty: Empty,
  outcome: Outcome,
  either: Either,
  tree: Tree,
  derived: Derived,
): Tagged;

// What the source reads as a map is a struct still, and the IR states no
// lookup into it: a key of it is erased, with a warning, a `keyof` and an
// index of it are what they evaluate to, and an argument of a type
// parameter that is keyed is the struct.
/** @tw-struct */
interface Settings {
  depth: number;
  label: string;
}
declare function setting<K extends keyof Settings>(key: K): Settings[K];
/** @tw-struct */
interface Limits {
  low: number;
  high: number;
}
declare function limits(): Limits;
declare function limit(of: keyof Limits): Limits["low"];
/** @tw-struct */
interface State {
  count: number;
}
declare class Store<T extends Record<string, unknown>> {
  get<K extends keyof T>(key: K): T[K];
}
declare const state: Store<State>;

// What a `@throws` names is told by an `instance` test, which a struct has
// none of: it is a struct still, and is left out of what is thrown with a
// warning, on a function, a member or a promise.
/** @tw-struct */
interface Failure {
  code: number;
}
/** @tw-struct */
interface Refusal {
  reason: string;
}
/** @throws {Failure} */
declare function attempt(): Point;
declare class Attempts {
  /** @throws {Failure | RangeError} */
  constructor();
  /** @throws {Refusal} */
  next(): Promise<Point>;
  /** @throws {Refusal} */
  readonly last: Point;
}
