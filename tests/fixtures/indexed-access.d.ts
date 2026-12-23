// Fixture: index signatures as element access. Each is an `at` reading
// `o[k]` and, unless it is readonly, a `setAt` writing `o[k] = v`.

declare class Item {
  constructor(name: string);
  readonly name: string;
}

// A string key.
interface StringMap {
  [key: string]: string;
}

// A number key, read-only: no `setAt`.
interface ItemList {
  readonly length: number;
  readonly [i: number]: Item;
}

// Both keys: the overloads of one `at`, and of one `setAt`.
declare class Collection {
  constructor();
  [i: number]: Item;
  [name: string]: Item;
}

// A value that is `null` in JS, and one of a type parameter.
interface NullableMap {
  [key: string]: string | null;
}

interface Table<V> {
  [key: string]: V;
}

// Methods named as element access is: the access is named apart.
interface Sequence {
  at(index: number): Item | undefined;
  setAt(index: number, value: Item): void;
  [i: number]: Item;
}

// Inherited access, beside a member of the type's own.
interface NamedItems extends ItemList {
  namedItem(name: string): Item | null;
}

declare function makeMap(): StringMap;
declare function makeItems(): NamedItems;
declare function makeCollection(): Collection;
declare function makeNullable(): NullableMap;
declare function makeTable(): Table<number>;
declare function makeSequence(): Sequence;
