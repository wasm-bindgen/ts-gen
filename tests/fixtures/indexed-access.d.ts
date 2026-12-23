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

// A method keyed as the access is: the access is `atIndex`, whichever is
// declared first.
interface Lookup {
  [key: string]: any;
  at(key: string): number;
}

// A read-only field its factory writes through a private `set_at`.
interface Entry {
  readonly at: string;
  [key: string]: string;
}

// A class's own properties.
declare class Registry {
  static [key: string]: number;
  [i: number]: string;
}

// A member the type derefs to, named as the access is.
interface Positioned {
  at(index: number): Item | undefined;
}

interface PositionedItems extends Positioned {
  [i: number]: Item;
}

// Parents beyond the first, whose members are declared on the type: an
// access and a method of one name are both inherited.
interface Sized {
  readonly size: number;
}

interface Keyed {
  [key: string]: Item;
}

interface SizedKeyed extends Sized, Keyed {
  at(index: number): Item | undefined;
}

interface SizedPositioned extends Sized, Positioned {
  [key: string]: any;
}

interface SizedBoth extends Sized, Keyed, Positioned {}

// Accesses of two keys across a type and its parents: each key's is
// inherited, and one block declares them, as overloads.
interface Indexed {
  [i: number]: Item;
}

interface KeyedIndexed extends Keyed {
  [i: number]: Item;
}

interface SizedKeyedIndexed extends Sized, Keyed {
  [i: number]: Item;
}

interface KeyedAndIndexed extends Keyed, Indexed {}

interface SizedKeyedAndIndexed extends Sized, Keyed, Indexed {}

// A method named as the access the deref reaches is: the access is
// declared again, apart.
interface KeyedAt extends Keyed {
  at(index: number): Item | undefined;
}

// A method keyed as one of two keys: the access is `atIndex` by both.
interface LookupBoth {
  at(key: string): number;
  [key: string]: any;
  [i: number]: any;
}

// A parent's field beside a getter named as its setter is: a read-only
// one is written through a private setter named apart, and a setter
// the getter would be found in place of is declared again.
interface Label {
  readonly a: string;
}

interface LabelSet extends Label {
  readonly setA: string;
}

interface Note {
  a: string;
}

interface NoteSet extends Note {
  readonly setA: string;
}

interface NoteSetMore extends NoteSet {
  readonly more: string;
}

declare function makeMap(): StringMap;
declare function makeItems(): NamedItems;
declare function makeCollection(): Collection;
declare function makeNullable(): NullableMap;
declare function makeTable(): Table<number>;
declare function makeSequence(): Sequence;
declare function makeLookup(): Lookup;
declare function makePositioned(): PositionedItems;
declare function makeSizedKeyed(): SizedKeyed;
declare function makeSizedPositioned(): SizedPositioned;
declare function makeSizedBoth(): SizedBoth;
declare function makeKeyedIndexed(): KeyedIndexed;
declare function makeKeyedAndIndexed(): KeyedAndIndexed;
declare function makeKeyedAt(): KeyedAt;
declare function makeLookupBoth(): LookupBoth;
declare function useIndexed(a: SizedKeyedIndexed, b: SizedKeyedAndIndexed): void;
