// A member an interface gives a class that implements it is read in the
// interface's scope, at the arguments it is implemented at, and written
// in the class's: what it names is what the interface names.

interface Item {
  n: number;
}

// A method's own type parameter is bounded, and defaults, at the
// interface's arguments. An array or a string bounds none.
interface Mapper<T> {
  pick<U extends T>(u: U): U;
  or<V = T>(v?: V): V;
  only<S extends T>(keep: (value: T) => boolean): S[];
}

interface Fixed extends Mapper<Item> {}
declare var Fixed: { prototype: Fixed; new (): Fixed };

interface Listed<T> extends Mapper<Array<T>> {}
declare var Listed: { prototype: Listed<any>; new <T>(): Listed<T> };

interface Label extends Mapper<string> {}
declare var Label: { prototype: Label; new (): Label };

// A class's type parameter of a declaration's name doesn't capture the
// declaration a copy names, nor does the name a copy's own parameter is
// renamed to.
interface HasItem {
  item(): Item;
  put(i: Item): void;
}

interface Queue<Item> extends HasItem {
  value: Item;
}
declare var Queue: { prototype: Queue<any>; new <Item>(value: Item): Queue<Item> };

interface U2 {
  u: number;
}

interface Renamed<T> {
  map<U>(f: (value: T) => U): U2;
}

interface Slot<U> extends Renamed<U> {}
declare var Slot: { prototype: Slot<any>; new <U>(value: U): Slot<U> };

// A lib's interface is implemented without the members it leaves
// optional: `Iterator`'s `return` and `throw`.
interface Walker extends IterableIterator<string> {
  next(): IteratorResult<string>;
  [Symbol.iterator](): Walker;
}
declare var Walker: { prototype: Walker; new (): Walker };

// An optional method is as optional on the class it is copied to.
interface Hooks {
  start(): number;
  stop?(): number;
}

interface Task extends Hooks {}
declare var Task: { prototype: Task; new (): Task };

// The class a class declaration extends, named again by the interface
// merged into it.
declare class Base {
  constructor();
  base(): string;
}

interface Mix {
  mixed(): string;
}

declare class Merged extends Base {
  constructor();
}
interface Merged extends Base, Mix {}

// A method named `iterator` beside `[Symbol.iterator]`: a reference
// iterates the symbol's.
interface Named {
  iterator(): number;
}

interface Sym {
  [Symbol.iterator](): Iterator<string>;
}

interface Both extends Named, Sym {}
declare var Both: { prototype: Both; new (): Both };
