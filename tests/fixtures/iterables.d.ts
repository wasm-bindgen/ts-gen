// Iterables / iterators — covers the synthesis path for `Iterable<T>` /
// `AsyncIterable<T>` returns and the type-parameter propagation through
// `<T: JsGeneric>` for methods that mention bare TS generics.

interface KeyValueStore {
  // Generic — synthesized wrapper carries `<T>` and the inner iterator
  // sees the same `T`; the method itself cannot infer `T`, so it returns
  // the wrapper at `JsValue`.
  list<T>(): Iterable<[string, T]>;
  // Same for async.
  listAsync<T>(): AsyncIterable<[string, T]>;
  // Direct iterator returns — no synthesis, map to `js_sys::Iterator`.
  // Generic `T` propagates to the iterator's element type.
  entries<T>(): IterableIterator<[string, T]>;
  keys(): Iterator<string>;
  // Direct async iterator return — generic.
  pages<T>(): AsyncIterator<T>;
  asyncEntries<T>(): AsyncIterableIterator<[string, T]>;
  // Bare generic in argument + return — exercises the
  // `<T: JsGeneric>` declaration on a non-iterable method.
  put<T>(key: string, value: T): void;
  get<T = unknown>(key: string): T | undefined;
}

declare class Cursor {
  // Class-method synthesis path with a generic parameter.
  walk<T>(): Iterable<T>;
}

// A declared `[Symbol.iterator]()` binds as `iterator()` and makes a
// reference to the type iterable: a tuple item as a Rust tuple, any
// other as itself.
declare class Pairs {
  constructor();
  set(key: string, value: number): void;
  [Symbol.iterator](): IterableIterator<[key: string, value: number]>;
}

declare class Rows<T> {
  constructor(first: T, second: T);
  [Symbol.iterator](): IterableIterator<T>;
}

interface Lines {
  [Symbol.iterator](): Iterator<string>;
}

declare function lines(): Lines;

// The iterator objects the built-ins return are `js_sys::Iterator` too:
// one makes a reference iterable, and is the parent of a type that
// extends it.
declare class Table {
  constructor();
  set(key: string, value: number): void;
  keys(): MapIterator<string>;
  values(): MapIterator<number>;
  [Symbol.iterator](): MapIterator<[string, number]>;
  sorted(): ArrayIterator<string>;
  distinct(): SetIterator<number>;
  cursor(): TableIterator<string>;
  pages(): AsyncIteratorObject<string, BuiltinIteratorReturn, undefined>;
}

interface TableIterator<T> extends IteratorObject<T, BuiltinIteratorReturn, unknown> {
  [Symbol.iterator](): TableIterator<T>;
}
