//! @ts-gen --lib-name structs --export tests/fixtures/structs.d.ts

// A dictionary tagged `@tw-struct` lowers to a `struct`: a plain object
// that crosses by value, a field per property, in place of an interface
// with its object constructors, getters and setters. Every use of the
// type names the struct.

/**
 * A point.
 * @tw-struct
 */
interface Point {
  x: number;
  y: number;
  label?: string;
}
/** @tw-struct */
interface Segment {
  from: Point;
  to: Point;
  tags: string[];
  "line-width"?: number | null;
}
declare class Canvas {
  constructor();
  draw(p: Point): Point;
  path(): Point[];
  segment(s?: Segment): Segment | undefined;
  measure(): Promise<Segment>;
  each(cb: (p: Point) => void): void;
}

// A struct's fields are its parents' and then its own. A parent needs no
// tag, and stays the interface it is.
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
}

// An alias of one object type is a struct, `readonly` or not.
/** @tw-struct */
type Range = { readonly start: number; end: number | null };

// A field is typed as a getter reads it, and keeps its JSDoc and
// `@deprecated`.
/** @tw-struct */
interface Style {
  /**
   * How heavy a stroke is.
   * @tw-abi u8
   */
  weight: number;
  /** @deprecated Use `weight`. */
  bold?: boolean;
  width: number | string;
  dash: number[] | null;
  cap: "butt" | "round";
  origin: Point;
  owner: Canvas | null;
  on?: (at: Point) => void;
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
/** @tw-struct */
interface Linked {
  value: number;
  rest: Map<string, Linked>;
}

declare class Shapes {
  box(named: Named): Box;
  fit(range: Range, to?: Sized): Range | null;
  style: Style;
  readonly bounds: Geo.Rect;
  either(of: Point | string): void;
  linked(): Linked;
}

// What is tagged and is no struct lowers as it does untagged, with a
// warning: here one that holds itself by value, and one that an interface
// extends.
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
declare function grow(tree: Tree, from: Derived): Base;
