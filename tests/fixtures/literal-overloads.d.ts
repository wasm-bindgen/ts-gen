//! @ts-gen --lib-name literal-overloads --export literal-overloads
// Overloads distinguished only by a string-literal argument: each literal
// has a private `__<name>` extern of its own, taking `&str` at the
// literal's place, and an inline `pub fn` that passes its value, named
// `<base>_<literal>` with the `_with_` suffix its remaining parameters earn
// after it. A lone literal (`getAll(name: "Set-Cookie")`) is a constant of
// the call, which keeps the callable's name where every binding passes it.

export interface KVNamespace {
  get(key: string): Promise<string | null>;
  get(key: string, type: "text"): Promise<string | null>;
  get(key: string, type: "json"): Promise<any>;
  get(key: string, type: "arrayBuffer"): Promise<ArrayBuffer | null>;
  get(key: string, type: "stream"): Promise<Uint8Array | null>;
  get(key: string[], type: "text"): Promise<Map<string, string | null>>;
  get(key: string[], type: "json"): Promise<Map<string, any>>;
  /** A literal union is one overload with several arms. */
  mode(kind: "fast" | "safe"): boolean;
}

export interface Headers {
  getAll(name: "Set-Cookie"): string[];
}

// A lone literal is a constant of the call, not a parameter: beside other
// parameters, in a constructor, a static and a free function. Where the
// callable has a binding that doesn't pass it (the call omitting it, a
// `null` or a value in its place, another overload), it is named by the
// literal as a cohort's arm is, and by its parameters only among the
// bindings passing it.
export interface Lone {
  open(mode: "r", path: string): string;
  seek(whence: "start", offset?: number): string;
  both(a: "x", b: "y"): string;
  /** The promise forms follow. */
  load(kind: "blob"): Promise<string | null>;
  spread(kind: "all", ...items: string[]): string;
  close(how?: "now"): string;
  get(name: "a"): number;
  get(name: string): string;
  find(name: string): string;
  find(name: "b"): number;
  reset(kind: "hard" | null): string;
  write(data: "eof" | ArrayBuffer): string;
  act(action: "pdf", options: string): string;
  act(action: "png", scale: number): string;
  put(format: "raw", data: string | number): string;
  put(format: number, data: string, extractable: boolean): string;
  /** A `buffer` result still reads as its bytes, beside its handle. */
  read(kind: "all"): ArrayBuffer | ArrayBufferView;
}
export declare function lone(): Lone;
// A generic class keeps the `_typed` twin of its constructor.
export declare class LoneClass<T = unknown> {
  constructor(kind: "only");
  static make(kind: "only"): LoneClass;
  readonly kind: string;
}
export declare function loneFree(kind: "only", n: number): string;

export declare class SubtleCrypto {
  exportKey(format: "jwk", key: string): Promise<object>;
  exportKey(format: "raw" | "pkcs8" | "spki", key: string): Promise<ArrayBuffer>;
  static describe(format: "jwk"): string;
  static describe(format: "raw"): string;
}

// A generic receiver and a generic arm, modelled on workers-types'
// `KVNamespace` (whose `Key extends string` erases to `&str`): each wrapper
// carries its extern's ABI bounds (`ExpectedValue: NullableFromWasmAbi`,
// and under mono `Key: IntoWasmAbi`).
export interface KVStore<Key = unknown> {
  get(key: Key, type: "text"): Promise<string | null>;
  get<ExpectedValue = unknown>(key: Key, type: "json"): Promise<ExpectedValue | null>;
  /** A `null` arm on a generic receiver keeps the receiver's `Key`. */
  put(key: Key, kind: "a" | "b", value: string | null): void;
}

// A literal union beside a `null` arm: the union is its enum, and the
// `null` arm a binding of its own, named `_with_null`, whose wrapper drops
// the `null` parameter and passes `null` itself, so the extern binds it as
// `&JsValue`.
export declare class Picker {
  pick(kind: "a" | "b", x: ArrayBuffer | null): void;
  static make(kind: "a" | "b", x: string | null): Picker;
  /** The `null` arm's wrappers and extern drop `T`, which only it named. */
  put<T>(kind: "a" | "b", x: T | null): void;
  /** Under mono, each `null` arm has a `_js_string` sibling. */
  name(kind: "a" | "b", x: ArrayBuffer | null): string;
  /** Each `null` arm is its own promise. */
  load(kind: "a" | "b", x: ArrayBuffer | null): Promise<string | null>;
}

// A plain `null` arm beside a literal union: `mode`'s is still
// `mode_with_null()`, never a bare `mode()`. Each of `f`'s overloads has a
// `null` arm, so each is named by its parameter and the two never share a
// name: `f_with_x_null()` binds `__f_with_x_null`, and the other
// `__f_with_kind_and_x_null`.
export interface Clash {
  mode(kind: "x" | "y" | null): void;
  f(x: ArrayBuffer | null): void;
  f(kind: "a" | "b", x: ArrayBuffer | null): void;
}

// Literal unions repeated across overloads are an enum each. Both ask for
// the one parameter's name, so each is named for its arms: `tag(m: AOrB)`
// and `tag_with_b_or_c(m: BOrC)`.
export interface Repeats {
  tag(m: "a" | "b"): string;
  tag(m: "b" | "c"): string;
}

// A generic class: a wrapper returning the class with its type arguments
// (`from_with_null_typed`) lands on `impl<T> Boxed<T>`, while one that
// erases them (`from_with_null`) binds the type's defaults, `impl Boxed`.
export declare class Boxed<T = unknown> {
  constructor(kind: "a" | "b");
  static label(kind: "a" | "b"): string;
  static of<T>(kind: "a" | "b", value: T): Boxed<T>;
  /** A static's `null` arm lands where its return puts it. */
  static from<T>(kind: "a" | "b", value: T | null): Boxed<T>;
}

// A free function's and a constructor's `null` arms; the free
// function's `T`, named only by the `null` position, goes with it.
export declare function pickFree<T>(kind: "a" | "b", x: T | null): void;
export declare class Opener {
  constructor(kind: "a" | "b", x: ArrayBuffer | null);
}

// A literal a dictionary parameter's type fixes through a type argument
// (`GetOptions<"json">`) is the call's to give: each overload is a binding
// of its own, named by the literal and then by the parameters it keeps,
// whose wrapper sets the field on a copy of the caller's options. The
// field is optional on the dictionary. A field the dictionary declares by
// one literal (`mode: "byob"`) is its own factory's to set, so `open`
// takes the dictionary as it is.
export interface GetOptions<Type> {
  type: Type;
  ttl?: number;
}
export interface Store {
  read(key: string): Promise<string | null>;
  read(key: string, options?: GetOptions<"text">): Promise<string | null>;
  read<T = unknown>(key: string, options?: GetOptions<"json">): Promise<T | null>;
  read(key: string, options?: GetOptions<"arrayBuffer">): Promise<ArrayBuffer | null>;
  tail(options: GetOptions<"lines">): string;
  open(reader: { mode: "byob"; size?: number }): string;
  // A dictionary whose every field is such a constant is the call's to
  // make, so its parameter is dropped.
  getReader(): string;
  getReader(options: { mode: "byob" }): number;
  lock(how: { mode: "exclusive" }): string;
}
export declare function store(): Store;

// A literal that isn't an identifier names its arm by its words, and one
// without any is `empty`.
export interface Markup {
  create(ns: "http://www.w3.org/1999/xhtml", name: string): string;
  create(ns: "http://www.w3.org/2000/svg", name: string): number;
  accept(type: "text/plain"): void;
  accept(type: "a.b:c"): void;
  accept(type: ""): void;
  accept(type: "*"): void;
  accept(type: "-"): void;
  parse(options: GetOptions<"text/plain">): string;
  parse(options: GetOptions<"image/*">): number;
}
