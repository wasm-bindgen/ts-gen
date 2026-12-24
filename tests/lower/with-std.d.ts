//! @ts-gen --with abi/std.tw

// `--with abi/std.tw` resolves lib types against the `std` lib IR (§5)
// instead of stubbing them: `with std;`, and no declarations of its own
// for `Date`, `Map` or `Uint8Array`. A lib type `std` doesn't declare is
// still stubbed.

interface Entry {
  readonly created: Date;
  readonly tags: Map<string, number>;
  readonly body: Uint8Array;
  readonly pattern: RegExp | null;
  readonly other: WeakRef<Entry>;
}

// A global interface named as one of the lib's adds to it, as TypeScript
// merges the two: `fail` returns std's `Error`, and `code` is left out.
interface Error {
  readonly code: number;
}

declare function fail(reason: string): Error;

// One with a JS value of its own is the input's, and comes first.
declare class DataView {
  readonly tag: string;
}

declare function view(): DataView;

// The builtin union alias read beside `undefined` or `null` is the alias,
// as it is alone, declared where it's named.
interface FormatSettings {
  locales?: Intl.LocalesArgument;
  required: Intl.LocalesArgument;
  nullable: Intl.LocalesArgument | null;
}

// A literal set written in place is its own union, whatever alias of a
// lib holds the same literals.
declare function display(style: "long" | "short"): void;

// Type parameter defaults carry over; an `undefined` argument is `unit`.
interface Store<Env = undefined, Key extends string = string> {
  env(): Env;
}
declare function store(s: Store): Promise<never>;

// `symbol` is std's `Symbol`, and `PropertyKey` a union over it.
declare function describe(s: symbol): string;
declare function keyOf(k: PropertyKey): void;
declare const tag: unique symbol;

// A lib name written only as an argument std's declaration doesn't take
// is one the IR doesn't name, so it has no stub.
interface FormDataIterator<T> extends IteratorObject<T, BuiltinIteratorReturn, unknown> {
  [Symbol.iterator](): FormDataIterator<T>;
}
