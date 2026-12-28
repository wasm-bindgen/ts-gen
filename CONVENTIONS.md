# Conventions: IR → Rust

This document is the canonical reference for how `ts-gen-wasm-bindgen`
translates the ts-gen IR ([IR.md](IR.md)) into `wasm-bindgen` Rust
bindings. It covers the patterns we handle, what they emit, and the
rules behind each translation. How a `.d.ts` lowers to that IR is the
producer's, in [LOWERING.md](LOWERING.md): a section here starts from
the IR, and names the TypeScript for orientation.

Conventions are listed roughly from simplest to most complex. New
conventions belong here first; tests and codegen come second. Keep the file
in sync with the snapshot fixtures (`tests/fixtures/*.tw` paired with
`tests/snapshots/<name>/{default,mono}.rs`).

> **Maintenance**: when changing a convention or adding a new one, update
> this file in the same PR. Diff-only snapshot changes that aren't
> documented are a smell.

## Contents

* [Primitive types](#primitive-types)
* [Optional and nullable types](#optional-and-nullable-types)
  * [`--strict-nullable`](#--strict-nullable)
* [Array and slice types](#array-and-slice-types)
* [Function types](#function-types)
* [Outer-type ABI fan-out](#outer-type-abi-fan-out)
* [Property accessors](#property-accessors)
* [Variables](#variables)
* [Indexed access](#indexed-access)
* [Callable interfaces (`@js(call)`)](#callable-interfaces-jscall)
* [Constants](#constants)
* [Naming conversion](#naming-conversion)
* [JS-name collisions with `js_sys` glob imports](#js-name-collisions-with-js_sys-glob-imports)
* [Classes](#classes)
* [Interfaces (class-like vs dictionary)](#interfaces-class-like-vs-dictionary)
* [Dictionary builders](#dictionary-builders)
* [Anonymous interface synthesis](#anonymous-interface-synthesis)
* [Discriminated unions](#discriminated-unions)
* [Module-scoped constructor variables](#module-scoped-constructor-variables)
* [Signature flattening](#signature-flattening)
* [A callable that throws returns a `Result`](#a-callable-that-throws-returns-a-result)
  * [A `never` return always catches](#a-never-return-always-catches)
  * [`toString()` is `Display`](#tostring-is-display)
* [`Promise<T>` returns become `async fn`](#promiset-returns-become-async-fn)
* [`Iterator<T>` / `IterableIterator<T>` map to `js_sys::Iterator<T>`](#iteratort--iterableiteratort-map-to-js_sysiteratort)
* [`Iterable<T>` returns synthesize a wrapper with `[Symbol.iterator]()`](#iterablet-returns-synthesize-a-wrapper-with-symboliterator)
* [`[Symbol.iterator]()` makes a reference iterable](#symboliterator-makes-a-reference-iterable)
* [In-scope generic type parameters](#in-scope-generic-type-parameters)
* [`@throws` JSDoc → typed error](#throws-jsdoc--typed-error)
* [Inline wrappers](#inline-wrappers)
* [Structs](#structs)
* [`@tw-abi` JSDoc → Rust scalar](#tw-abi-jsdoc--rust-scalar)
* [Unions](#unions)
* [Module declarations and namespace nesting](#module-declarations-and-namespace-nesting)
* [Type aliases and `export { X as Y }`](#type-aliases-and-export--x-as-y-)
* [String and numeric enums](#string-and-numeric-enums)
* [Type-level evaluation](#type-level-evaluation)
* [External type mapping and web platform defaults](#external-type-mapping-and-web-platform-defaults)
* [Deprecation](#deprecation)
* [Features](#features)
* [Producer options and warnings](#producer-options-and-warnings)

---

## Primitive types

| IR                              | Rust                       |
| ------------------------------- | -------------------------- |
| `str`                           | `String` / `&str`          |
| `f64`                           | `f64`                      |
| `bool`                          | `bool`                     |
| `bigint`                        | `BigInt`                   |
| `Symbol`                        | `Symbol`                   |
| no result                       | `()` (or omitted from sig) |
| `unit`                          | `Undefined`                |
| `Any`                           | `JsValue`                  |
| `Object`                        | `Object`                   |

The types are [IR.md §3](IR.md#built-in-types)'s, and
[LOWERING.md](LOWERING.md#primitive-and-built-in-types) has the
TypeScript each is written for.

`String` vs `&str` (or `Object` vs `&Object` etc.) is chosen by argument
position vs return position. Argument-position container types are
borrowed by reference; return-position container types are owned.

A callable returning `never` always catches, and is typed `()`
(see [`never` returns](#a-never-return-always-catches)).

## Optional and nullable types

The IR states which empties a position admits as `T?`, `T!` or `T?!`
([IR.md §9](IR.md#9-nullability);
[LOWERING.md](LOWERING.md#optional-and-nullable-types) has which a
TypeScript union lowers to), and Rust follows them with no setting of
its own, picking a carrier for each top-level position by direction. A
read of `T!` takes the flexible `Option<T>`, as one of `T?` does, which
reads `null` and `undefined` alike as `None` (wasm-bindgen#5428), where
`Nullable<T>` rejects `undefined`. A write has to choose what an empty
crosses as: `IntoWasmAbi` sends `None` as `undefined`, so `Nullable<T>`
carries `null`, and the two nest for `T?!`. Top-level parameters and
setters don't take a carrier for `null` but [expand](#writes); the
carriers are for the writes that can't (type arguments, callback
results).

| IR             | Read                  | Top-level parameter                      | Other writes, type arguments |
| -------------- | --------------------- | ---------------------------------------- | ---------------------------- |
| `T?`           | `Option<T>`           | omitted, or `Option<T>` as its first arm | `Option<T>`                  |
| `T!`           | `Option<T>`           | `f(x: &T)`, `f_with_null()`              | `Nullable<T>`                |
| `T?!`          | `Option<Nullable<T>>` | `f()`, `f_with_x(x: &T)`, `f_with_null()` | `Option<Nullable<T>>`       |

`Nullable<T>` is wasm-bindgen's two-state `enum Nullable<T> { Null,
Value(T) }` (in the prelude, and re-exported as `js_sys::Nullable`), so a
Node-style `fn(x: T | null)` that checks `x === null`, or a
default-parameter initializer that fires on `undefined`, receives exactly
the empty passed. The `Option` layer over a `Nullable` is always strict,
so `null` reaches the `Nullable`; a bare `Option<T>` reads `null` as
`None` while its `None` still crosses as `undefined`, which is why it is
the read carrier and not the `null` write one. wasm-bindgen has `From<Option<T>> for Nullable<T>` and
`From<Nullable<T>> for Option<T>`, so a value read as `Option<T>` is
written back through a `Nullable<T>` argument with `.into()`, and
`opt.and_then(Nullable::value)` collapses a written union to `Option<T>`.
`Nullable<Nullable<T>>`, `Nullable<Option<T>>` and `Option<Option<T>>`
are never emitted.

### Reads

Getters, static getters, function and method returns (the `Ok` of a
`catch` `Result` included) and the awaited value of an async function
are reads: `T?` and `T!` are both `Option<T>`, and `T?!` is
`Option<Nullable<T>>`, so a caller that must tell a received `null` from
a received `undefined` (a Node-style `lookup(): str?!` returning `null`
for an unknown key) gets each state as itself. A read whose type erases
to `JsValue` (a type Rust doesn't bind) takes the same carrier
(`Option<JsValue>`, `Option<Nullable<JsValue>>`), so an absent field or
a stored `null` reads as `None` there too. The top type is the one
exception: `Any` holds `undefined` and `null` in-band (`is_undefined`,
`is_null`), and an `Option` would only fold what the `JsValue` already
tells apart, so `Any?` and `Any!` stay a bare `JsValue`, as does an
[enum that is any value](#enums-rust-declares-no-type-for).

| IR                                  | Rust read                                       |
| ----------------------------------- | ----------------------------------------------- |
| `get(key): future<R2ObjectBody!>`   | `async fn get(..) -> Result<Option<R2ObjectBody>, JsValue>` |
| `get(key): future<str!>`            | `async fn get(..) -> Result<Option<String>, JsValue>` |
| `f(): future<f64?>`                 | `async fn f() -> Result<Option<f64>, JsValue>`  |
| `f<T>(): future<T!>`                | `async fn f<T>() -> Result<Option<T>, JsValue>` |
| `lookup(): str?`, `str?!`           | `fn lookup() -> Option<String>`, `Option<Nullable<String>>` |
| `get x(): str?`, `str?!`            | `fn x(&self) -> Option<String>`, `Option<Nullable<String>>` |
| `get p(): Iterable<Str>?` (erased)  | `fn p(&self) -> Option<JsValue>`                |
| `get x(): Any?`, `f(): Any`         | `-> JsValue`                                    |

The awaited value [lowers like a sync return](#awaited-values-lower-like-sync-returns),
so the carrier holds the read form (`String`, `f64`, an enum), not the
`JsString` / `Number` handle. An awaited carrier around a type
parameter is bounded whole (`Option<T>: FromWasmAbi`; a native such as
`f64` has an `Option` ABI of its own without being `OptionFromWasmAbi`),
and a `T?!` read, `Option<Nullable<T>>`, bounds `T: NullableFromWasmAbi`,
its only impl. Type arguments have no direction
and keep the exact carrier (`Map<String, Nullable<String>>`,
`Holder<Nullable<String>>`, the `Function<fn(..)>` signature slots), as
does a nullable alias declaration (`type MaybeStr = string | null` is
`Nullable<String>` under per-monomorphization, and a `Holder<MaybeStr>`
reads its `T` as such).

An empty over an alias that admits one is the IR's one type
([IR.md §9](IR.md#9-nullability)): a `?` replaces the empties
under it, so with `type Rec = "x" | "y" | null`, the enum `Rec` used
as `Rec!`, an optional `get r(): Rec?` reads
`Option<Rec>` in either mode, and only a `Rec?!` keeps both empties.

### Writes

Function, method and constructor arguments, setters, builder methods and
factories expand instead of taking a carrier, so a call never spells
`f(null, undefined, x)`. The IR states an omission as a shorter overload
and `null` as the parameter's `!`
([LOWERING.md](LOWERING.md#optional-and-nullable-types)):

* A `T!` parameter gets a `null` variant of its own with no argument for
  that position: `f(x: T!)` gives `f(x: &T)` and `f_with_null()`. A
  variant passing only `null`, the IR's constant (`@js(args = (null))
  f()`), never takes the bare name, which would read as omitting the
  argument: it is `f_with_null()` alone, and two of them are
  `f_with_a_null_and_b_null()`.
* A `T?` parameter is one another argument follows in its overload (a
  value, or the `null` of a later parameter's `null` arm; a trailing
  variadic, which can be empty, does not count), since an omitted
  parameter is only expressible at the end of a call. Its first arm
  takes `Option<T>`, `None` passing `undefined`, so one binding serves
  both the value and the default:
  `toLocaleString(locales?: string | string[], options?: Opts)` gives
  `to_locale_string_with_str_and_options(locales: Option<&str>, options)`,
  and `to_locale_string(undefined, options)` is
  `to_locale_string_with_str_and_options(None, options)`. Only the first
  arm of the parameter's fan-out takes the `Option` (the slice arm stays
  `&[String]`), so no two bindings make the same call. A parameter's
  `null` arm stays as it is (`f(a: T?!, b: U)` gives
  `f_with_a_and_b(a: Option<&T>, b)` beside `f_with_null_and_b(b)`), and
  a parameter admitting only `null` keeps its `null` arm, with no
  `Option`. The `Option` is left out where `None` would leave something
  to infer or nothing to add: an arm naming a type parameter, a literal
  arm, and `Any`, whose `&JsValue` takes `undefined` itself. A
  [key](#keyed-members) is given as its string and a lookup by it as the
  type every key gives, so neither is left to infer:
  `on<T in keyof M>(type: T, handler: fn(M[T])?)` takes
  `handler: Option<&Function<..>>`. A variant
  that then coincides with another overload's is one binding.
* A setter's value is `T` or `T!`, never `T?`
  ([IR.md §9](IR.md#9-nullability)): not calling it is its `undefined`.
  `set x(value: T!)` gives `set_x(&T)` and `set_x_with_null()`, and the
  builder `.x(&T)` and `.x_with_null()`. A setter whose only value is
  `null` is `set_x_with_null()`, by the rule above.

| IR                                  | Write variants                                                       |
| ----------------------------------- | -------------------------------------------------------------------- |
| `f(x: T!)`                          | `f(x: &T)`, `f_with_null()`                                          |
| `f()`, `f(x: T)`                    | `f()`, `f_with_x(x: &T)`                                             |
| `f()`, `f(x: T!)`                   | `f()`, `f_with_x(x: &T)`, `f_with_null()`                            |
| `f()`, `f(x: E)`, of `enum E { Str(str); F64(f64); }` | `f()`, `f_with_str(x: &str)`, `f_with_f64(x: f64)`  |
| `f(a: T?, b: f64)`                  | `f(a: Option<&T>, b: f64)`                                           |
| `f()`, `f(a: T)`, `f(a: T?, b: f64)` | `f()`, `f_with_a(a: &T)`, `f_with_a_and_b(a: Option<&T>, b: f64)`   |
| `f()`, `f(a: L)`, `f(a: L?, b: U)`, of `enum L { Str(str); StrArray(arr<str>); }` | `f()`, `f_with_str(a: &str)`, `f_with_slice(a: &[String])`, `f_with_str_and_b(a: Option<&str>, b: &U)`, `f_with_slice_and_b(a: &[String], b: &U)` |
| `set x(value: T)`                   | `set_x(&T)`, builder `.x(&T)`                                        |
| `set x(value: T!)`                  | `set_x(&T)`, `set_x_with_null()`, builder `.x(&T)`, `.x_with_null()` |
| `@js(args = (null)) f()`            | `f_with_null()`                                                      |
| `@js(args = (null)) set x()`        | `set_x_with_null()`                                                  |

* **Argument position**: after the `null` arm is split off, a `T?`
  that cannot be omitted is `Option<&T>` around the borrowed form
  (`Option<f64>`, `Option<Mode>` for a string or numeric enum,
  `Option<&E>` for any other, `Option<&[f64]>`
  keeping its slice mode). When `T` is a type parameter it is taken by
  value (`Option<T>`): the macro cannot borrow a generic. A `JsValue`
  inner (`Any`) collapses to `&JsValue` and has no `null` arm, as
  `JsValue::NULL` is the empty. A parameter of a payload enum fans out as
  usual and the `null` arm sits beside its arms: `g(body: Body!)`, of `enum
  Body { Str(str); Blob(Blob); }`, gives
  `g(body: &str)`, `g_with_blob(body: &Blob)` and `g_with_null()`.
* **The `null` arm** binds the import privately as `__<name>` taking
  `&JsValue` in that position (with `js_name` naming the JS member), and
  the public `<name>` wraps it, passing `&JsValue::NULL`. A type
  parameter used only by the `null` position is dropped from the
  wrapper. The arm is `_with_null` when one parameter of the callable
  has a `null` arm in the IR; with more, each is named for its parameter.
  `Body(body: string | null, length?: number | null)` has the one by
  default, as `length` is `f64?` (`new_with_null()`,
  `new_with_null_and_length(length)`), and two under `--strict-nullable`
  (`new_with_body_null`, `new_with_body_null_and_length(length)`,
  `new_with_length_null(body)`).
* A constructor that fills a field with `null` (`x = null`, of a
  required `x: null | undefined`) has each factory write it, and the
  builder has no method for it.
* A discriminated-union branch whose property is required in one
  branch and optional in another has a merged setter of the optional
  shape; the branch factory keeps the branch's own type (a `null` branch
  calls `set_x_with_null()`; see [Codegen shape](#codegen-shape)).

### Inner positions

A position inside a generic container (a `Promise<T | null>` argument
or [`_promise` form](#name_promise--the-un-awaited-form) return,
`Array<T | undefined>`, a callback's arguments and return value) cannot
expand, and needs a `JsGeneric` handle: `JsNullable<T>` when the IR
admits `null` (`T!`, `T?!`; `is_empty` covers both),
`JsOption<T>` for `T?`, which reads a stray `null` as empty too. A
`JsValue` inner stays bare.
A nullable alias declaration (`type MaybeStr = string | null`) is
`JsNullable<JsString>` for the same reason.

### Per-monomorphization

`experimental_generic_mono` expands writes identically, with the same
names; a string argument takes `impl JsStringLike`, but `Option<&str>`
where it cannot be omitted, since a caller passing `None` would leave the
`impl` type with nothing to infer it from (and `Nullable<&str>` likewise).
Inner positions use the carriers where wasm-bindgen accepts them (a
returned `Promise<T>` is awaited through `JsFuture<T: FromWasmAbi>`, so its
`T` takes the read carrier; a user generic's argument is a type argument
and keeps the exact one):

| Position                                    | Mono                                  |
| ------------------------------------------- | ------------------------------------- |
| returned `Promise<string \| null>`          | `Promise<Option<JsString>>`         |
| user generic `Holder<string \| null>`       | `Holder<Nullable<String>>`            |
| `type MaybeStr = string \| null`            | `pub type MaybeStr = Nullable<String>` |
| `Promise<T \| null>` argument               | `&Promise<JsNullable<T>>`             |
| `T[]`, `Array<..>`, `Record<..>`, `Map<..>` | `JsNullable<T>` / `JsOption<T>`       |
| `Function<fn(..)>` arguments and return     | `JsNullable<T>` / `JsOption<T>`       |

The remaining handle positions are ones wasm-bindgen does not accept a
carrier in yet: `Function<fn(..)>` needs `ErasableGeneric<Repr =
JsValue>` and `JsCast` on its signature types, slices need
`RefIntoWasmAbi` on the element, and the js-sys `Array`, `Map` and `Object`
APIs (and `Promise::resolve`) need `ErasableGeneric<Repr = JsValue>` on
the element.

### `--strict-nullable`

`--strict-nullable` is the producer's
([LOWERING.md](LOWERING.md#--strict-nullable)): it lowers to `T?!` what
the default lowers to `T?`. Rust reads the IR it is given, so the flag
changes exactly the positions admitting both empties, which take the
`T?!` row [above](#optional-and-nullable-types): `Option<Nullable<T>>`
on a read, and a `_with_null` arm on a write.

[Per-monomorphization](#per-monomorphization) builds on wasm-bindgen's
unreleased stack, where the carrier of both empties is `Nullable<Option<T>>`
(`Nullable::Null`, `Nullable::Value(None)` for `undefined`) and
`Option<Nullable<T>>` no longer crosses, so it nests `T?!` as the IR
does, a `T?` under the `!`, wherever the default writes
`Option<Nullable<T>>`.

The `nullability`, `node-nullable` and `optional-reads` fixtures carry a
`strict.rs` and a `mono-strict.rs` snapshot beside their `default.rs` and
`mono.rs`.

## Array and slice types

The IR's `arr<T>` ([IR.md §11](IR.md#11-sequences-and-memory),
[LOWERING.md](LOWERING.md#arrays-and-typed-arrays)) is a Rust-idiomatic
sequence at the top level; `ArrayLike<T>` is the distinct type that
stays the `Array<U>` handle, for callers who want to pass a JS array
reference with no element-wise materialisation (a bare `Array` does
too):

* **Argument position** → `&[T]`, which JS receives as a plain `Array`
  (see [slice modes](#slice-modes)).
* **Return position** → `Vec<T>`.

wasm-bindgen has both a slice and a `Vec` ABI for Rust-native `String`,
`f64` and `bool` elements and for JS handles. So an element that
resolves, through aliases and [enums](#string-and-numeric-enums), to a
string, number or boolean keeps its return-position form; every other
element takes its inner-position handle form, but for
[a union's enum](#unions):

| Element                      | Slice / Vec element    |
| ---------------------------- | ---------------------- |
| `f64`, a numeric enum        | `f64`                  |
| `str`, a string enum         | `String`               |
| `Foo` (named JS / Rust type) | `Foo`                  |
| `Any`                        | `JsValue`              |
| `bool`                       | `bool`                 |
| `T!`                         | `JsNullable<U>`        |
| `arr<T>`                     | `Array<U>`             |

Strings stay owned (`Vec<String>`, not `Vec<&str>`); JS-imported
classes stay unborrowed (`&[EmailAttachment]`, not
`&[&EmailAttachment]`); numbers stay bare (`&[f64]`, not
`&[Number]`). With `type Row = string[]`, `Row[]` is
`&[Array<JsString>]` / `Vec<Array<JsString>>`, the same as
`string[][]`.

Inside a built-in container (`Promise<Array<T>>`, `Map<K, Array<V>>`,
…) the element stays the `Array<T'>` handle, which type-checks against
both the stable js-sys API and `js_sys_unstable_apis`, where container
elements are real generics.

An element that is the enum of a [union](#unions) is that enum, read or
written, so a list mixes its arms. An element of it admitting an empty
is `JsValue`, and under [per-monomorphization](#per-monomorphization)
the enum in a carrier: one admitting `null` reads in `Option` and is
written in `Nullable`, which crosses as `null`; one that can be
`undefined` is in `Option` either way, and one that can be both in
`Nullable<Option<..>>`. A string or numeric enum crosses as its
primitive, and under per-monomorphization as itself, so a getter reads
what its setter writes. For `marks(): arr<MarksResult>` and
`describe(values: arr<DescribeValues!>): str`, two enums of a `Mark` and a
`str`:
```rust
pub fn marks() -> Vec<MarksResult>;
pub fn describe(values: &[JsValue]) -> String;
pub fn describe(values: &[Nullable<DescribeValues>]) -> String; // per-mono

pub enum MarksResult {
    Mark(Mark),
    String(String),
}
```

### Slice modes

wasm-bindgen's `#[wasm_bindgen(slice = view | array | copy)]` selects
how a numeric-element slice argument reaches JS: a typed-array
**view** of wasm linear memory (the default — zero-copy, but it
dangles if the callee retains it and detaches if memory grows during
the call), a fresh plain **`Array`**, or a fresh typed-array **copy**
the callee owns.

ts-gen never infers the view: a generated binding cannot assert that a
callee neither retains the buffer nor re-enters wasm. The IR's type
picks the copy shape instead:

* An `arr<T>` parameter is a plain JS `Array` the callee may keep, so a
  slice of numbers (`&[f64]` or `Option<&[f64]>`)
  gets `slice = "array"`, after resolving aliases and numeric enums.
  Under per-monomorphization a numeric enum is
  [the element itself](#array-and-slice-types), a slice of the enum,
  which takes no mode; numbers
  [no enum holds](#enums-rust-declares-no-type-for) stay `&[f64]` with
  `slice = "array"`.
* Under [per-monomorphization](#in-scope-generic-type-parameters), a
  `arr<T>` whose element is a type parameter gets `slice = "array"` too:
  wasm-bindgen resolves the mode per instantiation, so `T = f64` reaches
  JS as an `Array` rather than a view, and `array` fits every
  non-numeric `T`, which reaches JS as a fresh `Array` anyway.
* A typed array's copy (`u8[]`), alone or in a
  [typed-array union](#typed-array-unions), and the copy Rust derives of
  a typed array, get `slice = "copy"`.

```rs
pub fn set_weights(#[wasm_bindgen(slice = "array")] weights: &[f64]);
pub fn generic<T>(#[wasm_bindgen(slice = "array")] values: &[T]) -> String; // per-mono
```

Every other slice takes no mode, as the modes only act on numeric
elements and wasm-bindgen already hands JS a fresh `Array`: JS handles
(`&[WebSocket]`, `&[JsString]`) are read in place, and Rust values
(`&[String]`, `&[bool]`, string enums) are decoded element by element.
Variadic rest parameters don't take one either: JS spreads the elements
into the call, copying them out of a numeric view before the callee runs,
so nothing can retain the view or re-enter wasm while it is live.

The user-facing Rust signature is unchanged — only the JS-side wire
format changes. The mode goes on the argument rather than the
function, so a typed copy sharing a signature with a `T[]` stays a
copy, and no inherited mode reaches a parameter it can't act on.

### `{@slice}` JSDoc hints

A view is an overload of its own in the IR, `data: *u8[]` beside
`data: Uint8Array` ([IR.md §11](IR.md#views-t-and-mut-t)), which a
`{@slice view}` hint states ([LOWERING.md](LOWERING.md#slice-jsdoc-hints)).
So it is a binding of its own, which its parameter names apart from the
copy (`_with_<param>_slice`). For `writeBuffer(offset: number, data:
Uint8Array | number[])` hinted `view`:

```rs
pub fn write_buffer(this: &GpuQueue, offset: f64, data: &Uint8Array) -> Result<(), JsValue>;
pub fn write_buffer_with_slice(this: &GpuQueue, offset: f64, #[wasm_bindgen(slice = "copy")] data: &[u8]) -> Result<(), JsValue>;
pub fn write_buffer_with_data_slice(this: &GpuQueue, offset: f64, #[wasm_bindgen(slice = "view")] data: &[u8]) -> Result<(), JsValue>;
```

`view` is the author asserting, as a fact about the host API, that the
callee neither retains the buffer past the call nor re-enters wasm —
ts-gen never infers it, and emits it explicitly rather than as the
bare default so the assertion is greppable in generated code.

`*mut T[]`, a `{@slice mut view}`, asserts the same, and that the callee
writes into the view, so the slice is `&mut [T]` and the writes land in
it (`fillView(buf: Uint8Array)` hinted `mut view`):

```rs
pub fn fill_view(buf: &Uint8Array) -> Result<(), JsValue>;
pub fn fill_view_with_slice(#[wasm_bindgen(slice = "copy")] buf: &[u8]) -> Result<(), JsValue>;
pub fn fill_view_with_buf_slice(#[wasm_bindgen(slice = "view")] buf: &mut [u8]) -> Result<(), JsValue>;
```

A `*T[]` is a shared `&[T]`, which the callee must only read. An
unshared `mut view` has no atomics form: a copy's writes would never
reach the slice, so it's emitted only without
`target_feature = "atomics"`.

An `@js(unshared)` view is one whose callee rejects a view of a
`SharedArrayBuffer` (a typed array with an `ArrayBuffer` argument,
`Uint8Array<ArrayBuffer>`). An atomics build's wasm memory is shared, so
the view is emitted twice, a view for builds without
`target_feature = "atomics"` and a fresh copy for atomics builds
(`digest(data: Uint8Array<ArrayBuffer>)` hinted `view`):

```rs
pub fn digest(data: &Uint8Array) -> Result<(), JsValue>;
pub fn digest_with_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]) -> Result<(), JsValue>;
#[cfg(not(target_feature = "atomics"))]
pub fn digest_with_data_slice(#[wasm_bindgen(slice = "view")] data: &[u8]) -> Result<(), JsValue>;
#[cfg(target_feature = "atomics")]
pub fn digest_with_data_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]) -> Result<(), JsValue>;
```

The split is on the whole function because wasm-bindgen doesn't evaluate
a `cfg_attr` on a parameter.

### Typed-array unions

A typed array beside an array of its numbers is how wasm-bindgen
declares a numeric slice argument, and how libraries accept either form.
The IR states the enum of the two alone
([LOWERING.md](LOWERING.md#typed-array-unions)), and the typed array's
copy is Rust's to derive ([IR.md §11](IR.md#11-sequences-and-memory)):
each typed array a parameter takes, as its type or an arm of its enum
(or of an enum that is an arm of it, holding a list of numbers too), is
also a slice of its element, a binding after the parameter's arms,
unless a `@js(args)` template passes something computed from the
parameter rather than the parameter itself, the element is `f16`, the
parameter already takes a copy of it, or another overload takes the
plain `Array` of it there. A cancellable call's data
(`@js(args = (data, init? { signal = ctl.signal }), ...)`) keeps its
copy. The slice is tagged `#[wasm_bindgen(slice = "copy")]` so JS
receives a fresh typed array it owns rather than a view of linear memory
(which would dangle if the callee retained it or memory grew during the
call). The enum's list of numbers is the copy's to pass, so it binds
nothing of its own, an `arr<bigint>` beside a 64-bit array and a list
of the typed array's own element (`Float32Array | arr<f32>`) included:

```rs
pub fn take(values: &Uint8Array) -> Result<(), JsValue>;
pub fn take_with_slice(#[wasm_bindgen(slice = "copy")] values: &[u8]) -> Result<(), JsValue>; // a fresh `Uint8Array`
pub fn take64(values: &BigInt64Array) -> Result<(), JsValue>;
pub fn take64_with_slice(#[wasm_bindgen(slice = "copy")] values: &[i64]) -> Result<(), JsValue>; // a fresh `BigInt64Array`
```

The enum itself is one more binding where the program holds one
([Reads and writes](#reads-and-writes)), as a property's is, and takes
the bare name: `weights: Float32List` has `set_weights(&Float32List)`,
`set_weights_with_float32_array(&Float32Array)` and
`set_weights_with_slice(&[f32])`.

An enum of a typed array and an `arr<f64>`, as `Uint8ClampedArray |
number[]` is, has the plain `Array` of numbers for its array:

```rs
pub fn fill(data: &Uint8ClampedArray) -> Result<(), JsValue>;
pub fn fill_with_slice(#[wasm_bindgen(slice = "array")] data: &[f64]) -> Result<(), JsValue>;
```

Where `undefined` cannot be omitted the slice keeps it
(`Option<&[u8]>`). Modes are per-argument, so an `arr<str>` or
`arr<f64>` parameter in the same overload doesn't affect the typed
slice.

A bare typed array's copy binds the same way (`f(data: Uint8Array)` is
`f(&Uint8Array)` and `f_with_slice(&[u8])`), and so does a setter's and
its builder method's (`set_bytes(&BigUint64Array)` and
`set_bytes_with_slice(&[u64])`). An `arr<bigint>` stays `&[BigInt]`
/ `Vec<BigInt>`, like a scalar `bigint`. A `Vec<i64>` return would
silently wrap values beyond 64 bits, and the argument matches it so a
getter's value can be passed back to the setter.

### Buffers

`buffer` is how a JS API says "bytes", `ArrayBuffer | ArrayBufferView`
however it's spelled ([IR.md §11](IR.md#11-sequences-and-memory),
[LOWERING.md](LOWERING.md#buffers)). Per-monomorphization it is one
argument, `impl js_sys::BufferSourceLike`, suffixed `_with_buffer` beside
other alternatives. Bytes (`&[u8]`, `Vec<u8>`) and every buffer class
(`ArrayBuffer`, each typed array, `DataView`, owned or borrowed) cross
through the one import, a class as itself (`digest(data: buffer)`,
`put(key: str, value: PutValue)` of `enum PutValue { Str(str);
Buffer(buffer); }`, `join(parts: arr<buffer>): Blob`):
```rs
pub async fn digest(#[wasm_bindgen(slice = "copy")] data: impl ::js_sys::BufferSourceLike) -> Result<ArrayBuffer, JsValue>;
pub fn put(key: impl ::wasm_bindgen::JsStringLike, value: impl ::wasm_bindgen::JsStringLike);
pub fn put_with_buffer(key: impl ::wasm_bindgen::JsStringLike, #[wasm_bindgen(slice = "copy")] value: impl ::js_sys::BufferSourceLike);
pub fn join(parts: &[impl ::js_sys::BufferSourceLike]) -> Blob;
```

```rs
digest(&bytes[..]);        // a fresh `Uint8Array` of the bytes
digest(&array_buffer);     // the `ArrayBuffer` itself
digest(float32_array);     // the typed array itself
```

`slice = "copy"` makes the bytes a fresh `Uint8Array` the callee owns,
and is a no-op for the classes. A `{@slice view}` hint, the author
asserting the callee reads the bytes before it returns, makes them a
view of linear memory instead (`slice = "view"`). `impl BufferSourceLike`
takes a shared `&[u8]`, so under `{@slice mut view}` its bytes stay a
copy, and the `&mut [u8]` view is the `_with_slice` overload's. Where `undefined`
can't be omitted the argument is `Option<impl js_sys::BufferSourceLike>`,
still taking a class, and a `None` names its type (`None::<&[u8]>`). A
list's elements arrive as an `Array` of buffers, bytes as `Uint8Array`
copies.

Without `--experimental-generic-mono` the two classes keep an overload
each (`_with_array_buffer`, `_with_typed_array`), since
`BufferSourceLike` isn't in a released js-sys. The bytes are one more
overload after them, `_with_slice`, as beside a
[typed array](#typed-array-unions):

```rs
pub fn put_with_array_buffer(key: &str, value: &ArrayBuffer);
pub fn put_with_typed_array(key: &str, value: &Object);
pub fn put_with_slice(key: &str, #[wasm_bindgen(slice = "copy")] value: &[u8]);
```

A named alias of the union is the same `buffer` in the IR, under any
name (`type BufferSource = buffer`), so a parameter or setter typed by
one binds as the union written out does: `digest(data: BufferSource)`
above per monomorphization, and without the flag an overload per class
and the bytes:

```rs
pub async fn digest(data: &ArrayBuffer) -> Result<ArrayBuffer, JsValue>;
pub async fn digest_with_typed_array(data: &Object) -> Result<ArrayBuffer, JsValue>;
pub async fn digest_with_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]) -> Result<ArrayBuffer, JsValue>;
```

The alias itself is an alias of the enum a buffer's handle reads as,
below: `pub type BufferSource = Buffer;`.

A named union that holds the buffer beside other arms (`type Body =
string | ArrayBuffer | ArrayBufferView`) is an enum in the IR, with the
`buffer` as one arm, and a parameter of it takes [the enum](#unions) in
both modes: `send(body: &Body)`, of `pub enum Body { String(String),
ArrayBuffer(ArrayBuffer), Uint8Array(Uint8Array) }`.

A buffer's bytes are one slice, a copy or the `{@slice view}` hint's
view: the IR states the view as an overload beside the `buffer`'s
(`peek(data: buffer)`, `peek(data: *u8[])`), which is then that buffer's
bytes rather than a second slice.

A typed array named beside the buffer (`ArrayBuffer | ArrayBufferView |
Uint8Array`) keeps a handle overload of its own (`_with_uint8_array`) in
both modes, and the copy the IR states for it (`_with_slice`), as
[a typed array](#typed-array-unions) alone does. A `{@slice view}` beside
that copy is named after it, by its parameter (`_with_data_slice`), and
per-monomorphization is the `impl BufferSourceLike`'s.

A `buffer` result reads as its bytes in both modes: a view contributes
its own window of its `ArrayBuffer`, whatever its element (a
`Float32Array` of two elements is eight bytes), and an `ArrayBuffer` all
of it. The handle stays available as a `_js_buffer` twin, the two
classes (`read(key: str): buffer?`):
```rs
pub fn read(key: &str) -> Option<Vec<u8>>;
pub fn read_js_buffer(key: &str) -> Option<Buffer>;
```

This is a function's, method's, getter's or variable's own result,
under `Option`, `Result` and `async`. A `buffer` inside a list, another
union's enum or a `Promise<T>` handle stays the two classes. The helper
that reads the bytes is declared once, at the root of the output, which
every module's `use super::*` reaches.

## Function types

A function type, the IR's `fn(P…) -> R`, lowers to wasm-bindgen's typed
`Function<fn(P…) -> R>`, with parameters and return in their
inside-generic forms (`Number`, `JsString`, `Boolean`, `Undefined` for
no result), borrowed in argument position (`onTick(callback: fn(f64,
str) -> bool)`):
```rust
pub fn on_tick(this: &Timer, callback: &Function<fn(Number, JsString) -> Boolean>);
```

Two shapes lower to the untyped `Function` instead, which any
`js_sys::Function` (a `Promise` executor's `resolve`, a `Closure`'s
`as_ref()`) satisfies without a cast:

* A signature whose parameters and return are all `any` / `unknown`
  carries no type information.
* A signature with a rest parameter (`(...args: any[]) => void`,
  `(first: string, ...rest: number[]) => void`): a `fn` pointer type
  has fixed arity, so there is no typed spelling of it.

Parameters beyond the eighth are dropped from the typed form. What a
function type `throws` has no Rust spelling either: `fn(str) -> f64
throws` is `Function<fn(JsString) -> Number>`.

## Outer-type ABI fan-out

Some Rust-idiomatic outer-type lowerings imply a copy across the
Wasm boundary for large data:

* `&str` arguments incur a UTF-8 conversion vs the JS-side
  `String`/`JsString` representation.
* `&[String]` / `&[f64]` arguments are copied into a JS `Array`
  (`&[f64]` via `slice = "array"`).

Rather than emit dual variants for every callable, ts-gen
**defers to the TS author** to pick the form of a sequence, which is
exposed as a distinct TS spelling:

| TS arg form        | Rust arg-pos       | Rust return-pos | Notes                                  |
| ------------------ | ------------------ | --------------- | -------------------------------------- |
| `string`, `String` | `&str`             | `String`        | Idiomatic Rust; UTF-8 copy on boundary |
| `T[]` / `Array<T>` / `ReadonlyArray<T>` | `&[T]` | `Vec<T>` | Idiomatic Rust slice / owned vec |
| `ArrayLike<T>`     | `&Array<U>`        | `Array<U>`      | Zero-copy JS array handle              |

Where `U` is the element's inner-position lowering (`JsString`
for `string`, `Number` for `number`, `Foo` for a named ref).

`ArrayLike<T>` (a genuinely wider type) gets the JS-array reference
form, while the array types themselves get the Rust slice form —
`Array<T>` and `T[]` are one TS type, so their spelling carries no
intent. A string has no such pair: `String`, the JS wrapper class,
lowers to `str` as `string` does, and binds as `&str` / `String`. Under
`--experimental-generic-mono` a string argument takes `impl
JsStringLike`, which accepts a `JsString` handle as it is, and a string
return has a `_js_string` variant (see
[In-scope generic type parameters](#in-scope-generic-type-parameters)).

Other arg lowerings are independent of this rule:

* `&Foo` / `&Uint8Array` / `&Headers` — already JS references.
* `bool` / `f64` / `i64` — pass-by-value primitives.

## Property accessors

A `get` member binds a getter and a `set` member a setter, named
`set_<snake_case>` ([IR.md §6](IR.md#member-forms)). `get bar(): str;`,
`get baz(): f64;` and `set baz(value: f64);` of an `interface Foo` emit:
```rust
#[wasm_bindgen(method, getter)]
pub fn bar(this: &Foo) -> String;

#[wasm_bindgen(method, getter)]
pub fn baz(this: &Foo) -> f64;
#[wasm_bindgen(method, setter)]
pub fn set_baz(this: &Foo, val: f64);
```

A getter or setter method, an accessor pair that is no field, binds as
the property it reads or writes, named for the property and not the
method: `@js(getter, name = "classList") getClassList(): DOMTokenList;`
and `@js(setter, name = "classList") setClassList(value: str);` are

```rust
#[wasm_bindgen(method, getter, js_name = "classList")]
pub fn class_list(this: &Element) -> DomTokenList;
#[wasm_bindgen(method, setter, js_name = "classList")]
pub fn set_class_list(this: &Element, val: &str);
```

A top-level getter or setter method reads or writes the
[variable](#variables) of its name.

## Variables

A variable is a `get` at the top level, in a namespace or in a module,
and a `set` where JS can assign it
([LOWERING.md](LOWERING.md#variables)). Each binds as a function that
reaches JS on every call, so a read sees what JS holds now and a write
is seen there: `get innerWidth(): i32;`, `set innerWidth(value: i32);`
and `get depth(): f64;`, `set depth(value: f64);` of a `namespace
Settings` emit

```rust
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(getter, js_name = "innerWidth")]
    pub fn inner_width() -> i32;
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(setter, js_name = "innerWidth")]
    pub fn set_inner_width(val: i32);
}
pub mod settings {
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = "Settings", getter)]
        pub fn depth() -> f64;
    }
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = "Settings", setter)]
        pub fn set_depth(val: f64);
    }
}
```

No variable is a `static`: wasm-bindgen reads one from JS once and
keeps the value, which is stale for `innerWidth` and can't be written
or caught.

* The getter and the setter are a property's without `this`, bound as a
  class's static accessors are: the same types and nullability, the
  [forms a result is read in](#reads) (`label_js_string()` under mono,
  a `buffer` as its bytes beside `_js_buffer()`), a setter's
  [arms](#union-setters) (`set_absent_with_null()`), and the
  [names](#naming-conversion) a function has.
* A read is infallible unless the IR states that it throws: `get
  guarded(): f64 throws RangeErr;` is `#[wasm_bindgen(getter, catch)]
  pub fn guarded() -> Result<f64, RangeError>`, [as a getter's
  is](#throws-x-on-getters). A variable's accessors catch by the rule a
  property's do: a write the IR names the classes of (`set
  guarded(value: f64) throws RangeErr;`) is `setter, catch` returning
  `Result<(), RangeError>`, and a bare `throws` on a read or a write
  catches as `Result<_, JsValue>`. `set_x()` of a global JS has not defined
  throws a `ReferenceError`, the assignment being strict mode code, which
  is caught only where the IR states `throws` on the write.
* A getter with no setter (`declare const`, a module's export) is the
  same function: nothing a variable's IR states says its value is
  constant in JS, so none is cached.
* A module's own binding has no setter: `import { count } from "m"` is
  read-only in JS, where only `m` assigns `count`. The producer lowers
  none, and a `set` the IR states there is skipped with a warning. A
  variable of a namespace the module exports is a property of that
  object, which is assigned.

  ```rust
  #[wasm_bindgen(module = "m")]
  extern "C" {
      #[wasm_bindgen(getter)]
      pub fn count() -> f64;
  }
  ```

## Indexed access

Element access ([IR.md §6](IR.md#member-forms)) binds as wasm-bindgen's
indexing imports, which take the key where a method takes its
arguments: `@js(index)` with one parameter is an `indexing_getter`
(`o[k]`), with two an `indexing_setter` (`o[k] = v`), and `@js(delete)`
an `indexing_deleter` (`delete o[k]`). An index signature lowers to the
first two, `at` and, unless it is `readonly`, `setAt`, so
`interface StringMap { [key: string]: string }` is

```rust
#[wasm_bindgen(method, indexing_getter)]
pub fn at(this: &StringMap, key: &str) -> Option<String>;
#[wasm_bindgen(method, indexing_setter)]
pub fn set_at(this: &StringMap, key: &str, value: &str);
```

and a `@js(delete) removeAt(key: str);` beside them

```rust
#[wasm_bindgen(method, indexing_deleter)]
pub fn remove_at(this: &StringMap, key: &str);
```

A missing key reads as `undefined`, which the IR states as a nullable
result, so a read is an `Option`.

Each is a member like any other: its types, its docs, its overloads
and what it throws bind as a method's do, and a parent's are
[inherited](#inherited-members) as its methods are.

* **Names** are the IR's, in snake case (`at`, `set_at`), and never
  web-sys's `get`, `set` and `delete`, which are names methods have. An
  access named as a method or a property is takes `_index`, the member
  keeping its name: beside a method `at`, the access is `at_index`. A
  property's `set_` name counts with it, whether a setter has it or the
  private one a [factory](#dictionary-builders) writes a `readonly`
  field through, so beside a property `at` the access is `at_index` and
  `set_at_index`. The members that count are the type's own, those of
  the parents it declares, and those its deref reaches
  ([Inherited members](#inherited-members)), which the access would
  otherwise shadow. An access a parent has by the same key is the
  type's own to declare again, as a method is.
* **Inherited**: an access is one of its name and its key's type, so a
  type's `[i: number]` beside a parent's `[key: string]` has both, as
  the children of two such parents have. One block declares the
  accesses of one name, as overloads, the parent's first: an access the
  deref reaches is declared on the type again where the type declares
  one by another key, or a member of its name, which a method call
  would find in its place. So
  `interface KeyedIndexed extends Keyed { [i: number]: Item }` has
  `at(key: &str)` and `at_with_i(i: u32)`, and a child of `Keyed` with
  a method `at` has `Keyed`'s access as `at_index` beside it.
* **Overloads**: access by a number and by a string are one callable's
  [variants](#variant-names), the first declared with the bare name:
  `at(i: u32)` and `at_with_key(key: &str)`, `set_at` and
  `set_at_with_key`, or with the string signature first `at(key: &str)`
  and `at_with_i(i: u32)`. The setter of a value that may be
  `null` passes it [through a wrapper](#inline-wrappers),
  `set_at_with_null(key)`.
* **Throws**: the IR's `throws` is the [method
  rule](#a-callable-that-throws-returns-a-result), a catching binding
  that returns a `Result`. An index signature lowers without one, so its
  access doesn't catch.
* **A rest parameter** has no element to be, and the member is skipped
  with a warning.
* **Statics**: `@js(index) static at(key: str): f64?;`, as of a
  `static [key: string]: number`, reads the class's own property,
  `C[key]`, through `static_method_of`, and is `at_static` beside an
  instance member `at`.
* **Outside a type** the object is the globals or a namespace
  ([IR.md §6](IR.md#member-forms)), which an indexing import has no
  receiver for: the member is skipped with a warning.
* **`Record`** stays an `Object` of its values: the interface the
  producer declares for it binds nothing.

## Callable interfaces (`@js(call)`)

An `@js(call)` method on a class or interface invokes the JS receiver directly
(`o(a, b)`) rather than calling a named method (`o.call(a, b)`).

Because `wasm-bindgen` has no direct `callable` attribute and JS Proxies
intercept `.call` as a property lookup rather than invoking the proxy's `apply`
trap, `ts-gen-wasm-bindgen` emits an `impl` method with a single positional
import of `Function.prototype.call.call(self, undefined, ...)`:

```rust
impl GreeterLoopback {
    pub fn call(&self, opts: &GreeterCallOptions) -> Result<GreeterStub, JsValue> {
        #[wasm_bindgen]
        extern "C" {
            #[wasm_bindgen(
                js_namespace = ["Function", "prototype", "call"],
                js_name = call,
                catch
            )]
            fn __call(
                target: &GreeterLoopback,
                this_arg: &::wasm_bindgen::JsValue,
                opts: &__GreeterCallOptionsJs,
            ) -> Result<GreeterStub, JsValue>;
        }
        __call(
            self,
            &::wasm_bindgen::JsValue::UNDEFINED,
            &GreeterCallOptions::__to_js(opts),
        )
    }
}
```

* One JS crossing with no temporary array, works on generic interfaces as well
  as zero-argument, fixed, and variadic (`variadic`) signatures.
* Composes with `struct` parameters/results (`@tw-struct`), `args`/`let`,
  overloads, optional parameters, `Promise<T>` returns, and `@throws` error
  rules like any regular method.
* **Callable fields on structs**: when a `struct` (`@tw-struct`) has a field
  whose type carries `@js(call)` methods (such as `LoopbackExports.Greeter`),
  `ts-gen-wasm-bindgen` emits a forwarding method of the same name on `impl S`
  (leveraging Rust's separate field and method namespaces). Fields starting
  with an ASCII uppercase letter (class/export names like `Greeter` or binding
  names like `MY_KV`) keep their exact casing under `#[allow(non_snake_case)]`.
  A field of a generic type gets no forwarding method, since its signatures
  name type parameters the struct doesn't declare; call it through the field.
  Pure-data structs whose fields all implement `Default` derive `Default`, and
  single-field wrapper structs (`struct GreeterCallOptions { pub props: GreeterProps }`)
  implement `From<T>` / `From<&T>` / `From<&Self>` so forwarding methods accept
  `impl Into<Opts>`:

```rust
let plain = exports.Greeter.greet("World").await?;
let custom = exports
    .Greeter(GreeterProps {
        prefix: Some("Welcome".into()),
        ..Default::default()
    })?
    .greet("World")
    .await?;
```

## Constants

A constant member ([IR.md §6](IR.md#member-forms)), a number the IR
states with its type, is a `pub const` of that value. Nothing is
imported for it: no getter and no enum. Its doc comment is the item's.

```
class Node {
  /// An element.
  static const ELEMENT_NODE: u16 = 1;
  static const TIMEOUT_IGNORED: f64 = -1;
}
namespace GPUBufferUsage { const MAP_READ: u32 = 1; }
const VERSION: f64 = 3;
```
```rust
impl Node {
    /// An element.
    pub const ELEMENT_NODE: u16 = 1;
    pub const TIMEOUT_IGNORED: f64 = -1.0;
}
pub mod gpu_buffer_usage {
    pub const MAP_READ: u32 = 1;
}
pub const VERSION: f64 = 3.0;
```

A constant stands where its container's other values do, the same with
and without `--experimental-generic-mono`:

| Container | Rust |
|---|---|
| a class or an interface (`static const`) | an associated constant, in one `impl` after the type's extern block |
| the top level, a `namespace`, a `module` block | an item of the Rust module, where the IR declares it |
| an enum (`static const`) | an item of the module of the enum's name, as its static functions are: `node_filter::FILTER_ACCEPT` beside `enum NodeFilter` |

* The `impl` is of the bare type, `impl Holder { … }` for `class
  Holder<T>`. That is the type at its parameters' defaults, so
  `Holder::LIMIT` names the constant with no type annotation, as it
  names a static function.
* A constant is emitted where a static getter in its place would be: a
  class emitted as a type only is without its constants
  ([Global scope](#global-scope)), a top-level one is emitted as an
  export, and a module's once per name the module exports it under
  (`export { LEVEL, LEVEL as depth }` is `LEVEL` and `DEPTH`). One a
  namespace redeclares is emitted once.
* A constant is its declaration's alone: an interface's is in the
  interface's `impl`, and in none of a class that
  [implements](#classes) it. Such a class's member of the
  interface's property is a getter of its own, beside a constant the
  class declares of the name: `Context::DEPTH` and `context.depth()`.

Its type is the Rust scalar a binding reads, where a literal is one:

| IR | Rust |
|---|---|
| `i8`, `u8`, `i16`, `u16`, `i32`, `u32`, `i64`, `u64`, `f32`, `f64` | the same |
| `i53`, `u53` | `i64`, `u64` |
| `f16` | `f64` |

A binding reads `i53` as `SafeInteger<i64>`, which no literal
initialises; it compares with its integer and is `From` it.

The literal has no suffix. An integer type's is the integer (`1`, `-1`,
`-9223372036854775808`). A float type's has its point or its exponent:
`1.0` and `-1.0` for the IR's `1` and `-1`, `0.5`, `4294967296.0`,
`1e21`. An `f32`'s is the shortest that reads back as its value, `0.1`
for the IR's `0.10000000149011612`. The IR holds the value to its type,
so each is exact.

A constant is named in `UPPER_SNAKE_CASE`, as `web-sys` names one: the
words of its JS name, set apart as those of every name are
([Naming conversion](#naming-conversion)), in upper case. A name written
that way is itself (`ELEMENT_NODE`, `TEXTURE_2D`, `UNSIGNED_SHORT_5_6_5`),
and any other is recased (`maxValue` → `MAX_VALUE`, `FLOAT_MAT2x3` →
`FLOAT_MAT2X3`, `innerHTML` → `INNER_HTML`, `__PRIVATE` → `PRIVATE`),
sanitised as every name is (`2D` → `_2D`).

* Constants that convert alike are numbered as functions are: the one
  whose JS name is the Rust name keeps it, and the rest follow in
  declaration order. `maxValue`, `MAX_VALUE` and `max_value` are
  `MAX_VALUE_2`, `MAX_VALUE` and `MAX_VALUE_3`.
* A module's constants share its value namespace with its functions and
  [variables](#variables), a `pub const` and a `pub fn` being one kind
  of name in Rust, and a type's share its `impl`s' with its methods and
  accessors. Those claim their names first, a variable's `set_` name
  with them, and are `snake_case`, so only a name without letter case
  meets one: a constant `値` beside a function `値`, or a constant `$値`
  beside a variable `値`, is `値_2`. A function of the constant's own JS
  name is apart from it (`f()` and `F`), as is a variable that only
  differs in case: `let maxValue` and `const MAX_VALUE` are
  `max_value()`, `set_max_value()` and `MAX_VALUE`. A type or a `pub
  mod` of the name is in Rust's type namespace, and doesn't clash.
* A parameter can't be named as a constant in scope, which it would be
  read as: one spelled so, or split by wasm-bindgen into one (`a_1` …
  `a_4`), takes a trailing underscore. It is compared as the identifier
  it is written as, a dictionary's factory parameter too: a field `_1`
  beside a constant `_1` is `new(_1_: &str)`. One named like a function
  or a variable shadows it, and keeps its name.

A constant states `@deprecated` and `@feature` as any member does
([Deprecation](#deprecation), [Features](#features)): `#[deprecated]`,
with its note, on the `pub const`, and with `--cargo-features` a gate on
its own features and its container's.

```
@feature("dom")
class Node {
  static const ELEMENT_NODE: u16 = 1;
  @feature("text") @deprecated("Use `nodeType`.")
  static const TEXT_NODE: u16 = 3;
}
```
```rust
#[cfg(feature = "dom")]
impl Node {
    /// *This API requires the crate feature `dom`.*
    pub const ELEMENT_NODE: u16 = 1;
    #[cfg(feature = "text")]
    /// *This API requires the crate features `dom` and `text`.*
    #[deprecated(note = "Use `nodeType`.")]
    pub const TEXT_NODE: u16 = 3;
}
```

A constant whose value is no number of its type, which a valid IR
doesn't hold, is skipped with a warning.

## Naming conversion

* The IR names everything in JS style: a name that binds JS is the JS
  name, and one the producer makes is spelled the same way
  ([IR.md](IR.md)). A Rust identifier is such a name, or one made from
  such names, cased by the kind of thing it names, as `web-sys` cases
  it, and no identifier is cased any other way. The name's words are
  set apart first: `HTML` ends a word (`HTML` → `HTML_`), and `1D`,
  `2D` and `3D` are words of their own (`2D` → `_2d`) unless a
  lowercase letter follows, where the `D` starts the next word:
  `D1Database` is `D1` and `Database`, not `D` and `1D`. Then:
  * a type (class, interface, dictionary, enum, alias, type parameter,
    associated type) is the `UpperCamelCase` of that, as heck's
    `to_upper_camel_case`: a run of capitals is one word, and
    underscores are dropped;
  * an arm of an enum is cased as a type is, so a string enum's
    `BGRA` is `Bgra`, while `NoReferrer` and `Empty` are as the IR has
    them. An arm of a number literal is the number
    ([Variants](#variants));
  * a value (method, getter, setter, function, variable, parameter,
    namespace) is its `snake_case`, as heck's `to_snake_case`. A digit
    followed by letters is no word boundary. A `declare const` that
    lowers to a getter is a [variable](#variables), cased as a value;
  * a [constant](#constants) member, a `pub const`, is its
    `UPPER_SNAKE_CASE`, as heck's `to_shouty_snake_case`: the words of
    its `snake_case`, in upper case. A name that has those words in
    upper case, an underscore between each two, is itself, as a
    constant of WebIDL is, and any other is respelled.

  | JS name                    | Rust type                  |
  | -------------------------- | -------------------------- |
  | `URL`                      | `Url`                      |
  | `DOMException`             | `DomException`             |
  | `XMLHttpRequest`           | `XmlHttpRequest`           |
  | `HTMLHRElement`            | `HtmlHrElement`            |
  | `SVGGElement`              | `SvggElement`              |
  | `WebGL2RenderingContext`   | `WebGl2RenderingContext`   |
  | `CanvasRenderingContext2D` | `CanvasRenderingContext2d` |
  | `WEBGL_draw_buffers`       | `WebglDrawBuffers`         |
  | `D1Database`               | `D1Database`               |
  | `Element`                  | `Element`                  |

  | IR arm       | Rust variant |
  | ------------ | ------------ |
  | `BGRA`       | `Bgra`       |
  | `N1D`        | `N1d`        |
  | `NoReferrer` | `NoReferrer` |
  | `Empty`      | `Empty`      |
  | `404`        | `_404`       |

  | JS member               | Rust fn                    |
  | ----------------------- | -------------------------- |
  | `scale3d`               | `scale3d`                  |
  | `uniform1f`             | `uniform1f`                |
  | `uniformMatrix2x3fv`    | `uniform_matrix2x3fv`      |
  | `texImage2D`            | `tex_image_2d`             |
  | `is2D`                  | `is_2d`                    |
  | `maxTextureDimension2D` | `max_texture_dimension_2d` |
  | `getS3Data`             | `get_s3_data`              |
  | `getElementById`        | `get_element_by_id`        |

  | JS constant            | Rust const             |
  | ---------------------- | ---------------------- |
  | `ELEMENT_NODE`         | `ELEMENT_NODE`         |
  | `TEXTURE_2D`           | `TEXTURE_2D`           |
  | `UNSIGNED_SHORT_5_6_5` | `UNSIGNED_SHORT_5_6_5` |
  | `DEPTH24_STENCIL8`     | `DEPTH24_STENCIL8`     |
  | `FLOAT_MAT2x3`         | `FLOAT_MAT2X3`         |
  | `maxValue`             | `MAX_VALUE`            |
  | `texImage2D`           | `TEX_IMAGE_2D`         |
  | `innerHTML`            | `INNER_HTML`           |
  | `__PRIVATE`            | `PRIVATE`              |
  | `2D`                   | `_2D`                  |

  This is the one rule, for every input. An `--external` mapping is
  still keyed by the JS name, and the path a mapping of a module or a
  namespace gives a type ends in its Rust name
  ([External type mapping](#external-type-mapping-and-web-platform-defaults)).
* The name cased is the declaration's IR name, and `js_name` binds the
  JS name wherever the Rust identifier isn't it: `class DOMTokenList` is
  `#[wasm_bindgen(js_name = "DOMTokenList")] pub type DomTokenList;`,
  its constructors and statics bound with `js_class = "DOMTokenList"`.
  An interface takes no `js_name`, as it binds no JS class to be an
  instance of, and its constructor and statics are bound with `js_class`
  as a class's are.
  `@js(name = …)` binds another JS name: `@js(name = "Queue") class Q` is
  `#[wasm_bindgen(js_name = "Queue")] pub type Q;`. A type its module
  exports under its JS name is named by that, and a namespace is named by
  its JS name.
* A name made from a type's name is made from its Rust name: the builder
  of `DOMTokenList` is `DomTokenListBuilder`, a variant holding it is
  `DomTokenList(DomTokenList)`, the module of an event map's keys is the
  map's Rust name in snake case, and an external type is used under its
  JS name cased (`use ::web_sys::DomException;`).
* Types of one Rust module whose names case alike are numbered. The
  one spelled as the Rust name keeps it, and then the first declared:
  beside `Url`, `URL` is `Url2`, bound with `js_name = "URL"`, in either
  order, and `URL` and `url` alone are `Url` and `Url2`. Every type the
  IR declares there counts, in the output (`--export`) or not, so what
  is exported renames no type. A type a module exports claims before
  one it doesn't. The `use` of an external type is
  numbered the same way where a type the output declares, or the `use`
  of another path, has its name. Arms of one enum that case alike are
  numbered too, the first declared keeping the name: `BGRA` is `Bgra`
  and a `Bgra` after it `Bgra2`. So are type parameters in scope
  together, a class's and its member's: `<T, _T>` is `<T, T2>`, and a
  parameter the generator adds is named past them. A type parameter
  cased as a name the output spells bare, one of the `js_sys` glob
  import or of a prelude
  ([below](#js-name-collisions-with-js_sys-glob-imports)), or as
  `Self`, would shadow it, so it is numbered too, wherever it is
  declared: `class Bag<array>` is `Bag<Array2>`, `pick<promise>(x:
  promise): Promise<promise>` returns `Promise<Promise2>`, and `type
  Items<array> = array[]` is `pub type Items<Array2> = Array<Array2>;`.
* The functions that `declare const` / `let` / `var` lower to keep the
  same `snake_case` conversion (`caches` → `pub fn caches()`,
  `innerWidth` → `inner_width()` / `set_inner_width()`).
* A redeclared variable (`declare var console` in several input files)
  is emitted once, from its first declaration, including that
  declaration's doc comment. The same name under different `module =
  "..."` specifiers or `js_namespace`s (`Ns.x` and `ns.x`, which share
  `mod ns`) is a distinct binding.
* Distinct JS names that collide after conversion and sanitisation are
  numbered. The name goes to the JS name spelled the same in Rust, then
  to one that only changes case, then to one that loses or spells out
  characters, and within each of those to the first declared. So `ajax`
  keeps `ajax` and `$ajax` becomes `ajax_2` in either order, and
  reordering a `.d.ts` only renames bindings within one of those groups.
  A declared name also outranks a derived one: a method `load_promise()`
  keeps its name, and `load()`'s un-awaited form becomes `load_promise_2`.
  * Free functions and variables share their module's value namespace:
    a function `foo_bar` and variables `fooBar` and `FOO_BAR` become
    `foo_bar`, `foo_bar_2` and `foo_bar_3`. A function and a variable of
    one JS name, which no `.d.ts` declares but an IR may, are two
    bindings: the first declared keeps the name and the other is
    numbered (`name()` and `name_2()`). A variable's setter is named
    from its getter as a property's is, `set_<name>`: derived, so it
    yields to a declared `set_level` and is numbered alone
    (`set_level_2`). A constructor variable is its class, and declares
    no function ([Module-scoped constructor
    variables](#module-scoped-constructor-variables)).
  * A type's properties and methods are named together. The getter,
    `set_` setter, and a dictionary's factory parameter and builder method
    all follow the property's name (`data` and `$data` give `data` /
    `set_data` and `data_2` / `set_data_2`). The setter's name is derived,
    so it yields to a declared one and is numbered alone: a method
    `setTimeout()` keeps `set_timeout` and a property `timeout` beside it
    gets `timeout` / `set_timeout_2`. A read-only property has no setter to
    number.
  * A property named like one of the type's generated names, a
    constructor's `new` or a dictionary's `new`, `builder` and `build`,
    can only clash with that one name, so it takes a trailing underscore
    instead: `new_` / `set_new`, with `new_` as its factory parameter and
    builder method. A method's derived names (`new_with_x`, `new_promise`)
    can clash more than once, so a method `new()` is numbered `new_2`.
  * Instance and static members share one extern block, and an instance
    member keeps its name whatever the declaration order: a static named
    like one takes `_static`, MDN's spelling for the same clash.
    `Response.json(data)` → `json_static(data)` /
    `json_static_with_init(data, init)` beside `response.json()` →
    `json(this)`, and a `static readonly ok` beside an instance `ok` →
    `ok_static()`.
  * A dictionary helper's parameter named like its `inner` local takes a
    trailing underscore (`inner_`). A parameter named like a function or
    variable in scope keeps its name: it shadows the function. One named
    like a [constant](#constants) in scope takes the underscore.
  * A parameter list numbers without the underscore (`a` and `$a` give
    `a` and `a2`), since wasm-bindgen's generated code names the ABI
    parts of a parameter `a` `a_1` to `a_4`.
* Reserved Rust keywords in fn, method, variable and accessor names get
  a trailing underscore (`type()` → `type_`). In parameters they
  are emitted as raw identifiers (`r#type`, `r#loop`), except `self`,
  `Self`, `super`, and `crate`, which cannot be raw and become `self_` etc.
* Names that are not valid Rust identifiers are sanitised (`0` → `_0`,
  `$public` → `public`), and a character no identifier holds separates
  words (`@cf/openai/whisper` → `cf_openai_whisper`).
  Names with no alphanumeric characters would sanitise to nothing, so
  their symbols are spelled out instead: `$` → `dollar`, `$$` →
  `dollar_dollar`, `_` → `underscore`, and `DollarUnderscore` for a type
  or enum variant named `$_`.
* `js_name = "..."` is emitted whenever the final Rust ident (after all of
  the above) no longer spells the JS name, so `wasm-bindgen` binds to the
  correct runtime name. This applies to types (other than
  [shapes](#shapes-have-no-runtime-class), which name no JS class),
  methods, free functions, variables, getters, and setters (whose JS name `wasm-bindgen` infers by
  stripping `set_`, so `set_0` needs no `js_name` but `set_public` for
  `$public` does). Raw identifiers already bind to their unraw name.
* `wasm-bindgen` resolves the JS class of constructors and static members
  from the return type / `static_method_of` ident and the item's own
  `js_namespace`, ignoring the type's attributes. So when a type's Rust
  ident differs from its JS name (`DOMException` → `DomException`,
  `$Store` → `Store`, or a collision rename like `Global_`) they carry
  `js_class = "<js name>"`, and inside a namespace they repeat
  `js_namespace`.

## JS-name collisions with `js_sys` glob imports

The generated preamble does `use js_sys::*;`, which brings every `js_sys`
type into scope. A locally declared type whose Rust name is one of those
(e.g. `WebAssembly.Global` vs `js_sys::Global`) would be ambiguous at
every reference. We resolve this by:

1. Picking a suffixed Rust ident (`Global` → `Global_`) for the
   internal declaration.
2. Keeping `js_name = "Global"` on the type, and `js_class = "Global"` on
   its constructors and static members, so the JS-side binding is
   unaffected (see [Naming conversion](#naming-conversion)).
3. Re-exporting under the original name so the public Rust path is
   unchanged: `pub use Global_ as Global;`

```rust
pub mod web_assembly {
    use super::*;
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(extends = Object, js_name = "Global", js_namespace = "WebAssembly")]
        pub type Global_;
        #[wasm_bindgen(constructor, js_class = "Global", js_namespace = "WebAssembly", catch)]
        pub fn new(...) -> Result<Global_, JsValue>;
    }
    pub use Global_ as Global;   // public face
}
```

Consumers always write `web_assembly::Global`. The `_` suffix is an
internal detail.

The bindings also spell the Rust prelude bare (`Result<T, JsValue>` on
every fallible binding, `String`, `Option<T>`, `From`/`Default`/`Clone`
in impls), so a declaration named like anything the 2021 prelude exports
(`Result`, `Option`, `Box`, `Default`, `From`, …; the full list is
`RUST_PRELUDE_RESERVED` in `wasm-bindgen/src/names.rs`) is suffixed the same
way, as is one cased as wasm-bindgen's `JsValue` or `JsCast` (`class
JSValue` is `JsValue_`). It is not re-exported, since `pub use Result_ as Result;` would
shadow the prelude `Result` again, so consumers write `Result_`.

## Classes

A `class`, as `class Greeter { new(name: str) throws; greet(): str
throws; }`, emits a `pub type Greeter;` plus method bindings inside an
`extern "C"` block. Constructors get `#[wasm_bindgen(constructor, catch)]`
because JS constructors can always throw.

Every constructor overload (`new`, `new_with_name`, …) binds the same
attributes. wasm-bindgen calls `new <class>(…)` for a constructor, the
class taken from `js_class` or the type it returns, never from the
function's own `js_name`, so none is emitted:

```rust
#[wasm_bindgen(constructor, js_namespace = "Temporal", catch)]
pub fn new(iso_year: f64, iso_month: f64, iso_day: f64) -> Result<PlainDate, JsValue>;
#[wasm_bindgen(constructor, js_namespace = "Temporal", catch)]
pub fn new_with_calendar(/* … */) -> Result<PlainDate, JsValue>;
```

A class the IR states no `new` for, an `abstract` one, has no
constructor.

A class extends one class and implements interfaces
([IR.md §4](IR.md#classes-and-interfaces)). Each type a value of it is
in the IR is a wasm-bindgen `extends =`, an upcast in one step (`AsRef`,
`From`, `Upcast::upcast` and `upcast_into`), listed once:

1. the classes of its chain, nearest first: the class it extends, the
   class that extends, and so on;
2. the interfaces it and each class of its chain implement, and what
   each of those extends;
3. `Object`.

The first is the type's `Deref`, which is the class it extends alone:
with none it is `Object`, written ahead of the interfaces.

```
class Widget { … }
class Button extends Widget implements Clickable, Titled { … }
class IconButton extends Button implements Hoverable { … }
class Surface implements Clickable { … }
interface Titled extends Labelled<Str> { … }
```

```rust
#[wasm_bindgen(extends = Widget, extends = Clickable, extends = Titled,
               extends = Labelled<JsString>, extends = Object)]
pub type Button;
pub fn click(this: &Button) -> Result<(), JsValue>; // the IR's own member of `Button`

#[wasm_bindgen(extends = Button, extends = Widget, extends = Hoverable,
               extends = Clickable, extends = Titled,
               extends = Labelled<JsString>, extends = Object)]
pub type IconButton;

#[wasm_bindgen(extends = Object, extends = Clickable)]
pub type Surface;
```

```rust
let widget: Widget = icon_button.clone().into();
let widget: &Widget = icon_button.as_ref();
fn attach(widget: impl AsRef<Widget>) {}
attach(icon_button);
```

The members of an interface are the class's own in the IR
([LOWERING.md](LOWERING.md#a-classs-parents)), so `button.click()` is a
binding of `Button` and no deref reaches for it, and an interface is
implemented for what takes one: `clicks(button.as_ref())`.

* **The `Deref` names its type bare**, which wasm-bindgen reads at the
  type's defaults (`extends = Map` is `Map<JsValue, JsValue>`). **Each
  after it is at its arguments**, a parent's type parameters the
  arguments its child extends it at: with `class Params extends
  Map<Str, Param>` and `class Named extends Params`, `Named` lists
  `extends = Params, extends = Map<JsString, Param>`.
* **An ancestor a lib IR declares, or `--external` maps, is listed by
  the path it resolves to**: `class Fault extends Error` and `class
  Denied extends Fault` are `extends = Fault, extends = Error` on
  `Denied`, `js_sys`'s `Error`.
* **The chain ends at a type whose parents the IR doesn't state.** The
  generator reads no crate: `class ClickError extends RangeError`, where
  no IR says what `RangeError` extends, is `extends = RangeError,
  extends = Object`, and `Error` is reached by `js_sys`'s own deref
  alone. So is a type `--external` maps that the input doesn't declare:
  with `--external Foreign=::js_sys::Date`, `interface Ext extends
  Foreign` is `extends = Foreign, extends = Object`.
* **The `Deref` is one of its own parents, or `Object`.** Where none of
  them is bound, a parent of a lib IR that no crate declares, the first
  is `Object` and the ancestors follow it.
* **Ancestors that are one Rust type are listed once**, at the first's
  arguments: std's `IteratorObject<T>` is `js_sys`'s `Iterator`, as the
  `Iterator<T>` it extends is, so an interface over it is `extends =
  Iterator, extends = Object`.
* **An ancestor beyond its own parents that no crate declares is left
  out**, without the error a parent of its own gets: std's
  `IteratorObject` extends `Disposable`, which `js_sys` lacks, and that
  is nothing the input names for `--external` to map.
* **An upcast is by the shape the IR states, not a test of the value.**
  A class that implements an interface that extends a class lists that
  class too, whether or not it is on its prototype chain: `class Cross
  extends Other implements Mixed` over `interface Mixed extends Widget`
  lists `extends = Other, extends = Mixed, extends = Widget`, and has
  `Widget`'s members as its own. `dyn_into::<Widget>()` is the test.
* An interface lists what it extends the same way, parents first and
  theirs after: `interface Named extends Tagged` over `interface Tagged
  extends Base` is `extends = Tagged, extends = Base`. A type is no
  ancestor of itself, by an interface that extends the class
  implementing it.

Each item carries its IR doc as `#[doc]` lines: the `pub type` of a
class or interface, an enum (a string enum's arms state none), an alias,
and each binding, a setter's included. A module's doc is its
namespace's, or for a `module "<spec>"` block ``Bindings of the
`cloudflare:email` module.``, and the module its scheme names, the
first of its path however deep the specifier, ``Bindings of the
`cloudflare:` modules.``

## Interfaces (class-like vs dictionary)

An interface is class-like or a dictionary by what the IR states for it
([LOWERING.md](LOWERING.md#classes-and-interfaces)):

* **Class-like** — no object constructor: emit `pub type Foo;` plus
  member bindings, just like a class. No constructor.
* **Dictionary** — an object constructor
  ([IR.md §7](IR.md#object-constructors)): emit `pub type Foo;` plus a
  Rust-side `new()` factory and (usually) a fluent builder.
  Setters/getters are still emitted as wasm-bindgen bindings, the
  builder just calls them. See [Dictionary builders](#dictionary-builders).
* **Type-level** — a `type interface`, which no value is: `pub type
  Foo;` alone, and only where the output names it. See [Type
  interfaces](#type-interfaces).

### Shapes have no runtime class

A class (including an interface merged with its `declare var`) is a JS
constructor, and `dyn_into` / `is_instance_of` test `instanceof` it. An
interface, dictionary or [discriminated union](#discriminated-unions)
only describes a shape: nothing named `Temporal.RoundingOptions` exists at
runtime, so an `instanceof` check would fail for every value, and in a
module the check would import a class the module doesn't export. Any
object can carry the shape, so the type checks for one instead, and drops
the `js_name` and `js_namespace` that would only have named the missing
class (its members are structural, so they never read them). For
`interface RoundingOptions` in `namespace Temporal`:
```rust
#[wasm_bindgen(extends = Object, is_type_of = JsValue::is_object)]
pub type RoundingOptions;
```

`JsValue::from(Object::new()).dyn_into::<RoundingOptions>()` succeeds;
a primitive, `null`, `undefined` or a function does not.

`is_type_of` drives `dyn_into`, `dyn_ref` and `has_type`, but not
`JsCast::is_instance_of`, which wasm-bindgen always lowers to a literal
`instanceof` of the type's Rust name, and no attribute overrides it.
For a global or namespaced shape that check is `false` for every value,
and for a shape exported from a module it imports a class the module
doesn't export, which fails the module's load. Test shapes with
`has_type` / `dyn_ref`, never `is_instance_of`.

A class that a module declares and doesn't export is a shape as well,
an interface in the IR: JS can't import it, so there is nothing to test
`instanceof` against, to construct or to call a static of. `declare
class Hidden { constructor(); static make(): Hidden; m(): void }` that
only `export declare function reveal(): Hidden` reaches is
`#[wasm_bindgen(extends = Object, is_type_of = JsValue::is_object)] pub
type Hidden;` with `m` alone.

In a [union's enum](#variants) a shape arm would take every object
listed after it, so shape arms dispatch last.

### An interface with a test

An interface with an `instance` ([IR.md §4](IR.md#instance)) is no shape:
a value is one by that test, which the type states as its `is_type_of`,
in wasm-bindgen's form of a test in JS: the type a value passes it by,
written as TypeScript writes one. Alternatives are joined by `|`, each
an object type, a class, or the two joined by `&`; a property is there
(`body`, which is `"body" in value`), `===` a literal (`kind: "fail"`),
or of a kind of value (`content: any[]`).

```
@js(instance = [body, bodyUsed])
interface R2ObjectBody extends R2Object { … }
@js(instance = [kind = "fail"] | [kind = "fatal", code = 1])
interface Failure { … }
@js(instance = Shape[sides = 4])
interface Square extends Shape { … }
```

```rust
#[wasm_bindgen(extends = R2Object, extends = Object, is_type_of = { body, bodyUsed })]
pub type R2ObjectBody;
#[wasm_bindgen(extends = Object, is_type_of = { kind: "fail" } | { kind: "fatal", code: 1 })]
pub type Failure;
#[wasm_bindgen(extends = Shape, extends = Object, is_type_of = Shape & { sides: 4 })]
pub type Square;
```

* It is the IR's test with each class and interface it names resolved:
  an interface with an `instance` named in a test is that test, so
  `Cube[lid]` over `@js(instance = [volume]) interface Cube` is
  `{ volume, lid }`.
* Alternatives that differ in the literal of one property alone are one
  object type, with the property a union of the literals, so a tag of
  several values is read once and the rest isn't repeated:
  `[role = "user", id] | [role = "system", id]` is
  `{ role: "user" | "system", id }`. They are of one class, or of
  none, with the same properties in the same order, each tested the
  same but that one; the object stands where the first of them does,
  its literals in the order they are written, and what two have made is
  one with a third the same way. It takes the values the alternatives
  did. Two that differ in more are two object types, as are two whose
  property is no literal in one of them (`{ at: string } | { at: 1 }`).
* A class is the Rust type that imports it. One the output declares
  is named by the path a signature written there names it by: `Shape`,
  `ns::Deep` for a namespace's. One another crate declares, for a
  class the IR doesn't, is named by its full path: `::js_sys::Date`,
  `::web_sys::DomException` for `DOMException`, and the path an
  `--external` maps a type, a qualified name or a module to, as it is
  given (`node_sys::buffer::Buffer`). A path given from `super` or
  `self` is read from the root of the output, where the `use` of a
  mapped type is written, so a test in a module below the root goes up
  to it first: under `x:foo=super::ext`, `super::ext::Foo` among the
  globals is `super::super::ext::Foo` in a namespace's module, and
  under `x:foo=self::ext` it is `super::ext::Foo` there. So the test
  brings no `use` into the output, and names that crate's type whatever
  the output declares under the class's name where the test is written:
  beside a library's own `class Map`, which is `Map_` and re-exported as
  `Map`, `@js(instance = Map[kind = "tagged"])` over the standard
  library's is `::js_sys::Map & { kind: "tagged" }`.
  wasm-bindgen tests `instanceof` the class that type's own declaration
  imports, by its `module`, `js_namespace` and `js_name`, so no name
  of JS is written and a test names the same class wherever it is
  written. A module's interface is told by a global class, or by a
  class of another module, as it is by its own:

  ```
  class Fault { … }
  module "shapes" {
    class Shape { … }
    @js(instance = Shape[kind = "square"]) interface Square extends Shape { … }
    @js(instance = Fault[reason = "denied"]) interface Denied extends Fault { … }
    export { Shape, Square, Denied };
  }
  ```

  ```rust
  pub mod shapes {
      #[wasm_bindgen(module = "shapes")]
      extern "C" {
          #[wasm_bindgen(extends = Shape, extends = Object, is_type_of = Shape & { kind: "square" })]
          pub type Square;
          #[wasm_bindgen(extends = super::Fault, extends = Object, is_type_of = super::Fault & { reason: "denied" })]
          pub type Denied;
      }
  }
  ```

  With properties a class is `Shape & { sides: 4 }`. A class alone is
  written `R2Object & {}`, since a path alone is a Rust function to
  `is_type_of`; among alternatives it stands bare
  (`Shape | ::js_sys::TypeError`). Type arguments aren't written, as they
  change nothing: a `Box<T>` is `Box_`, the name its type has in Rust
  beside the prelude's `Box`. A class the runtime doesn't define makes
  its alternative false.
* One word that is a type in TypeScript is no class to the macro:
  `string`, `number`, `boolean`, `bigint`, `any`, `unknown`, `symbol`,
  `object`, `function`, `undefined`, `never` and `void`, and `null`. A
  class of such a name is a Rust type as any is cased, so its path is no
  such word: `class string` is `String_` and heads a test as
  `String_ & { … }`.
* A property is written by its name, as any word of JS is one (`type`,
  `true`, `null`), or as a string where its name is no identifier in
  Rust (`"$ref"`, `"_"`). One that only has to be there is its name
  alone, among the others: `{ body, kind: "ok" }`.
* An object type names a property once. A test written in terms of
  another may ask two things of one property, and the narrower of the
  two is its type, a literal being of its kind and a kind being there.
  Where no value is both, as two literals or a string and a number,
  no value passes the alternative, which is left out: over
  `@js(instance = [kind = "a"] | [kind = "b"]) interface Wide`,
  `Wide[kind = "b"]` is `{ kind: "b" }`. An integer is the number JS
  reads it as, and is written as that number: past 2^53,
  `9007199254740993` is `9007199254740992`, so a property asked to be
  both is asked for one thing, and two alternatives that differ in
  them alone are one.
* An alternative of an interface with no test is left out as well: no
  value is an instance of one ([IR.md §4](IR.md#instance)).
* A test with each of its alternatives left out is one no value
  passes, which no type says: it is the Rust function that is false,
  `is_type_of = |_| false`. No value is the type, as none is in the IR,
  so a cast to it fails and an arm of it in a
  [union's enum](#variants) is never read, and it is no shape. It is
  warned of, with the test as its alternatives are, `Wide[kind = "c"]`
  here (`` `Neither`: no value is one, as its test `[kind = "a",
  kind = "c"] | [kind = "b", kind = "c"]` passes no value ``).
* A test isn't stated where it can't be written, and the type is then
  tested as one with no `instance` is, an interface as a
  [shape](#shapes-have-no-runtime-class) and a class by `instanceof`
  alone. Each is warned of, with the test and the reason
  (`` `Lost`: any object is one, as its test `Nowhere[kind = "a"]`
  isn't stated, which names a class that has no type in Rust ``):
  * It names a class that has no type in Rust: a class of the IR that
    no `--export` holds, which the output declares no type for, or a
    global the IR doesn't declare that no crate is known to declare,
    by `js_sys`, an `--external` or the web platform's defaults. A
    value of a module that is no class of the IR (`"m".Blob`, where
    the module declares a variable of the name, or isn't declared) is
    what the module exports and no global of its name: it has the
    type an `--external` of the module gives it
    (`m=crate::m` makes it `crate::m::Blob`), and none without one.
  * It tests one property in two ways that are no one type: an array
    that is an instance of a class, or an instance of two classes
    neither of which extends the other.
* A property of a kind ([IR.md §4](IR.md#instance)) is written with
  the type TypeScript has for the kind, or the class by its Rust path
  as a test's own class is:

  | IR kind  | `is_type_of`      | Test of the property            |
  | -------- | ----------------- | ------------------------------- |
  | `str`    | `name: string`    | `typeof` is `"string"`          |
  | `f64`    | `count: number`   | `typeof` is `"number"`          |
  | `bool`   | `done: boolean`   | `typeof` is `"boolean"`         |
  | `bigint` | `size: bigint`    | `typeof` is `"bigint"`          |
  | `arr`    | `content: any[]`  | `Array.isArray`                 |
  | a class  | `at: temporal::Instant` | `instanceof` the class    |
* A property read that throws, a getter's or a proxy's, makes its
  alternative false, and the next is tried: the test is a question of
  the value. To a bridge the same read throws from the conversion
  ([IR.md §4](IR.md#instance)).
* An alternative with no class takes `typeof value === "object"` that
  isn't `null`. A function isn't one, where the IR's test of any object
  takes a function too ([IR.md §8](IR.md#8-enums)): a function with the
  properties is the interface to a bridge and not to `is_type_of`.
* As for a shape, it drives `dyn_into`, `dyn_ref` and `has_type`, and
  the arm of a [union's enum](#variants), and not `is_instance_of`. A
  plain read doesn't run it: `fn head() -> R2ObjectBody` is unchecked,
  as every read of an imported type is.
* A class with an `instance` states it the same way, beside its
  `js_name` and `js_namespace`, and names itself in it by its own type:
  `Shape & { sides: 4 }` on `Shape`.
* [`--error-enum`](#--error-enum-name--throws-types-become-one-enum)
  still leaves every interface out.

### Inherited members

Every `extends` parent of an interface becomes a wasm-bindgen `extends
=`, as does each of its ancestors ([Classes](#classes)), but
wasm-bindgen derefs to the *first* one only; the others are reachable
through `AsRef` alone. A [class](#classes) has one, and the
members of what it implements are its own in the IR. So the members of
every parent of an interface beyond the first
(and of their ancestors) are declared on the child itself, with the
parent's type parameters substituted by the arguments the `extends`
clause passes. A member the child redeclares wins; between siblings
that declare the same member, the earliest parent in `extends` order
provides it.

```ts
interface Base { a: string; }
interface Geo { country?: string; }
interface Child extends Base, Geo { c: number; }
interface Named extends Tagged, Box<string> {}
```

```rust
#[wasm_bindgen(extends = Base, extends = Geo, extends = Object, is_type_of = JsValue::is_object)]
pub type Child;
pub fn country(this: &Child) -> Option<String>;   // from Geo
pub fn c(this: &Child) -> f64;
pub fn value(this: &Named) -> String;             // Box<T>.value with T = string
```

`Child.a()` is reached through the deref to `Base`. A dictionary's
factory sets the fields of all its parents, first chain included:
`Child::new(a, c)`, `Child::builder(a, c).country(..)`.

Rust finds a method by its name, the child's before the one its deref
reaches. So a setter of the first parent that shares its name with
another member, as the setter of `a` does with a getter `setA`, is
declared on the child again with that member, where its block numbers
them apart (`set_a`, the getter, and `set_a_2`): the name the child's
factory sets the field by. A factory's private setter of a parent's
`readonly` field is numbered there too.

As in TypeScript, `extends` inherits instance members only: properties,
methods and index signatures. A class parent's constructor and statics
stay on its own JS global, so `interface Handle extends Base, Resource {}`
(or `type Handle = Base & Resource`) declares `Resource`'s `id` and
`close` on `Handle`, but not `Handle::new` or `Handle::open`, which would
call a `Handle` global that doesn't exist.

### Type interfaces

A [`type interface`](IR.md#type-interfaces) is an interface that the
declarations name only as a map, the `M` of a `keyof M` and of
an `M[K]` ([LOWERING.md](LOWERING.md#reach)): no value is one, so it
binds nothing. In Rust it is the bare type a `_typed` twin names
([Keyed members](#keyed-members)), and nothing else of an interface:

```ts
interface SocketEventMap {
  message: MessageEvent;
  close: Event;
}
declare class Socket {
  addEventListener<K extends keyof SocketEventMap>(type: K, listener: (event: SocketEventMap[K]) => void): void;
}
```

```rust
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(is_type_of = |_| false)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub type SocketEventMap;
}
pub mod socket_event_map {
    pub struct Message; // impl MapKey<SocketEventMap>: Value = MessageEvent, KEY = "message"
    pub struct Close;
}
impl Socket {
    pub fn add_event_listener_typed<K: MapKey<SocketEventMap>>(&self, listener: &Function<fn(K::Value) -> Undefined>) -> Result<(), JsValue>;
}
```

Were it a value's, `SocketEventMap` would be a dictionary: getter and
setter imports for `message` and `close`, and
`SocketEventMap::new(message, close)`, for an object no API takes or
returns.

* It has no getter, no setter, no factory, no builder and no `extends`:
  no import is made for it. A map that extends a map has a marker per
  key, its parents' with its own, and derefs to none.
* It is an imported type because a map is a type argument of one
  (`EventTarget<SocketEventMap>`): the parameter of a generic imported
  type is bounded by `JsGeneric`
  (`pub type EventTarget<EventMap: JsGeneric>`, a bound only
  `--experimental-generic-mono` omits), which needs of the map what the
  macro implements for an imported type and a type declared in Rust
  lacks: `JsCast`, `ErasableGeneric` and the upcasts. `MapKey<M>`
  bounds its `M` by nothing, so the twins alone would take any type.
  `is_type_of` holds for no value, so `dyn_into` and
  `dyn_ref` to it never succeed and no `instanceof` is imported; only
  `unchecked_into`, which checks nothing of any type, makes one.
* It is declared only where the output names it: as the map of a twin,
  with its marker module, or as a type argument
  (`EventTarget<SocketEventMap>`). A name is read as `rustc` reads it,
  by the module it is written in and the path it is written with
  (`Keys`, `super::Keys`, `events::Keys`), so a map isn't declared for
  a type of its name in another module. A path from outside the output,
  as an `--external` can state one (`crate::events::Keys`), names every
  map of its name. **A map nothing of the output names
  emits nothing at all**, no type and no marker module:
  * one whose only index is a keyed return, which has no twin
    ([Keyed members](#keyed-members)):
    `createElement<K extends keyof HTMLElementTagNameMap>(tagName: K):
    HTMLElementTagNameMap[K]` binds `create_element(tag_name: &str) ->
    HTMLElement`, and `HTMLElementTagNameMap` isn't in the output.
    (lib.dom's own is still a dictionary: its `ElementTagNameMap`
    is an alias of an intersection with it, [a value's
    reference](LOWERING.md#reach));
  * one only a `keyof` names (`has<K extends keyof Flags>(key: K):
    boolean`), whose key is the `&str` it was.
* A lib's are all declared, for the crates that name them.
* Its [features](#features) gate the type, its markers and its twins,
  and its [deprecation](#deprecation) is a line of the type's doc.
* An interface a signature takes or returns, a class implements or a
  value-reached interface extends is a value, and binds whole however
  its keys are named. So does one nothing reaches at all, and one the
  user names a root (`ts-gen --root Name`, or `-- --export Name`), which
  is the way to keep a dictionary whose values cross only where the
  declarations name no type.
* The generator itself, given an IR, warns of an `--export` that names
  a `type interface` of it, which declares nothing by itself: the root
  is `ts-gen`'s to keep whole (`--root Name`).

## Dictionary builders

A dictionary's factories are the object constructors the IR states for
it ([IR.md §7](IR.md#object-constructors)), which take the properties it
requires.
Required properties go in via the constructor; optional properties chain
fluently through a wrapper that ends in `build()`. Required-ness is
enforced by the type system, so neither `new` nor `build` needs to
return a `Result`. What a dictionary requires beside an index
signature, of a `readonly` property or of one whose name is no
identifier is the IR's to say: a factory takes what its constructor
takes, each parameter named as its getter and setter are.

```rust
MixedWithIndex::new(name: &str)       // `{ name: string; [key: string]: any }`
Req::builder(messages: &[String]).model("m").build()
StreamingRequest::new(name: &str)     // `MixedWithIndex & { stream: true }`: sets `stream`
WithRecordParent::new(colo: &str)     // `extends Record<string, unknown>`
HeaderInit::new(content_type: &str, cf_a_b: &str, plain: f64) // `"content-type"`, `"@cf/a-b"`
```

### Why `builder(reqs)` instead of arg-free `builder()`

The common Rust idiom (`derive_builder`, `bon`, `typed-builder`) is an
arg-free `Foo::builder()` followed by fluent setters and a fallible
`build() -> Result<Foo, Error>`. Those crates take that shape because
*derive macros* can't reliably infer which fields are required without
extra annotations, so they degrade to runtime checks.

ts-gen has the required/optional split directly from the TS source
(`?` markers on each property), so we use it: required fields go in
the constructor signature, optionals stay fluent. The trade-off is one
syntactic step away from `Foo::builder().req_a(x).req_b(y).build()?`
toward `Foo::builder(x, y).build()` — but in exchange every required
field is checked at compile time and `build()` is infallible.

Precedent for the constructor-takes-required-args shape exists in
e.g. `tokio::process::Command::new(program)` and
`http::Request::Builder::method(_)`-style chains. It's not the most
common Rust idiom but it's not unprecedented — and it's the only
shape that captures the "required" half of TypeScript's optional-marker
information.

### Required + optional properties → `new(reqs)` and `builder(reqs)`

For `@js(object = { from = from, to = to, subject = subject }) new(from:
str, to: str, subject: str);` beside the optional `text` and `html`:
```rust
impl SendEmailMessage {
    pub fn new(from: &str, to: &str, subject: &str) -> Self {
        Self::builder(from, to, subject).build()
    }

    pub fn builder(from: &str, to: &str, subject: &str) -> SendEmailMessageBuilder {
        let inner = <js_sys::Object as JsCast>::unchecked_into::<Self>(js_sys::Object::new());
        inner.set_from(from);
        inner.set_to(to);
        inner.set_subject(subject);
        SendEmailMessageBuilder { inner }
    }
}

pub struct SendEmailMessageBuilder { inner: SendEmailMessage }
impl SendEmailMessageBuilder {
    pub fn text(self, val: &str) -> Self { self.inner.set_text(val); self }
    pub fn html(self, val: &str) -> Self { self.inner.set_html(val); self }
    pub fn build(self) -> SendEmailMessage { self.inner }
}
```

Two call patterns:

```rust
// All required, no optionals
let msg = SendEmailMessage::new(from, to, subject);

// Required + some optionals
let msg = SendEmailMessage::builder(from, to, subject)
    .text("hi")
    .build();
```

`new(reqs)` and `builder(reqs)` always take the same arguments — `new`
is just `Self::builder(reqs).build()` for the no-optionals case.

The builder is `<Dictionary>Builder`. Beside a type declared under that
name it is moved aside: the enum of `Plan`'s `builder?: "make" | "ninja"`
is `PlanBuilder`, and `Plan::builder()` gives a `PlanBuilder_`.

### All-optional properties → `new()` and `builder()`

A dictionary that requires nothing (`@js(object) new();`, as
`interface ResponseInit { status?: number; headers?: Headers }` is)
emits the same shape as above, but with zero-arg `new()` and
`builder()`:
```rust
let init = ResponseInit::builder().status(200.0).build();
let init = ResponseInit::new();  // empty object
let init = ResponseInit::default();  // the same
```

`impl Default` calls `new()`, so such a dictionary works with
`..Default::default()`-style helpers and `#[derive(Default)]` containers.

If every property is required (no optionals), the builder would carry
only `build()` and is suppressed — only `new(reqs)` is emitted, with
construction inlined. A required field typed as a union of literals is
one such argument, of [the enum its getter reads](#union-setters):

```rust
impl TransitionOptions {
    pub fn new(direction: TransitionOptionsDirection) -> TransitionOptions {
        let inner: TransitionOptions = JsCast::unchecked_into(js_sys::Object::new());
        inner.set_direction(direction);
        inner
    }
}
```

### Continuing from an existing dictionary

`build()` consumes the builder and the builder has no getters, so a
helper that needs to read what was set so far (append to a `headers`
field, apply a preset) would otherwise have to rebuild the object field
by field. Every builder therefore implements `From<Dict>`:

```rust
impl From<ResponseInit> for ResponseInitBuilder {
    fn from(inner: ResponseInit) -> Self { Self { inner } }
}
```

The dictionary's generated getters and setters are the read/modify step,
and `.into()` resumes chaining:

```rust
fn header(builder: ResponseInitBuilder, name: &str, value: &str) -> ResponseInitBuilder {
    let init = builder.build();
    let headers = /* normalize init.headers() */;
    headers.set(name, value);
    init.set_headers(&headers);
    init.into()
}
```

### Required-property cartesian product across union types

When a constructor takes a required property of a payload enum
(e.g. `from: string | EmailAddress`), each combination of arms across
required fields produces a distinct `new*` / `builder*` pair. The
naming follows the standard
[`_with_X` / `_with_X_and_Y` rule](#signature-flattening). For
`SendEmailBuilder` with `from: string | EmailAddress` and
`to: string | string[]`:

```rust
SendEmailBuilder::new(from: &str, to: &str, subject: &str)
SendEmailBuilder::new_with_slice(from: &str, to: &[String], subject: &str)
SendEmailBuilder::new_with_email_address(from: &EmailAddress, to: &str, subject: &str)
SendEmailBuilder::new_with_email_address_and_slice(from: &EmailAddress, to: &[String], subject: &str)
// … and each with the held enum of a field whole:
SendEmailBuilder::new_with_send_email_builder_from(from: &SendEmailBuilderFrom, to: &str, subject: &str)
// matching builder*, builder_with_*, etc.
```

A dictionary whose factories would multiply past the 64-binding limit
has one per constructor, with a warning: each argument is one type, an
enum whole and no `null` in place of a value. Four required fields of
`enum V { Text(str); Number(f64); Flag(bool); }` would be 81 factories
of their arms alone:

```rust
Wide::new(a: &V, b: &V, c: &V, d: &V)
// setters stay per arm, beside the enum's: set_a(&str), set_a_with_f64(f64),
// set_a_with_bool(bool), set_a_with_v(&V)
```

Each such argument is written through the setter of the enum
(`set_a_with_v(val: &V)`).

### Generated doc comments

Every `new*` and `builder*` variant ships with a doc block listing
exactly what it does. Headings use `##` (h2) and bullets use ` - ` to
separate the field name from its description, matching the format
used elsewhere when JSDoc is rendered to Rust:

* A summary sentence naming each literal the factory fills in itself
  (these don't appear as parameters): ``Construct with `disposition:
  "inline"`.``, and ``Start a builder with …`` on a `builder*` variant.
  A factory that fills in none says ``Construct a new [`T`].`` or
  ``Start building a new [`T`].``
* `## Inlined fields` — bullets `` `field_name: literal_value` `` with
  the field's JSDoc, when one of those literals' fields has any.
* The caller-supplied fields with JSDoc, as bullets `` `field_name` ``
  in signature order, under `## Arguments`.

A bullet has the first paragraph of the field's doc, its wrapped lines
indented to stay in the bullet; the rest of the doc, sections and all,
is on the field's getter. A doc that opens with a section gives the
bullet no text.

The builder says ``Builds a new [`T`]: set its optional fields, then
[`build`](Self::build) it.``, each of its methods has the doc of the
field it sets, and `build` says ``The [`T`] built.``

For example:

```rust
/// Construct with `disposition: "inline"`.
///
/// ## Inlined fields
///
/// * `disposition: "inline"` - One of "inline" (default) or "attachment"
///
/// ## Arguments
///
/// * `content` - A file attachment for an email message
/// * `filename` - ...
/// * `type` - ...
pub fn new_inline(content: &str, filename: &str, r#type: &str) -> EmailAttachment
```

### Literal-type discriminator collapse

A field the constructor fills with a constant offers no choice: each
factory writes it, and it is not a parameter. For `@js(object = { kind =
"user", name = name }) new(name: str);`, of a required `kind: "user"`:
```rust
impl User {
    pub fn new(name: &str) -> User { Self::builder(name).build() }
    pub fn builder(name: &str) -> UserBuilder {
        let inner: User = JsCast::unchecked_into(js_sys::Object::new());
        inner.set_kind_user();
        inner.set_name(name);
        UserBuilder { inner }
    }
}
```

A dictionary whose required fields are all single literals
(`certPresented: "0"`) therefore gets a plain `new()`, and
`impl Default` with it.

The branches of a [discriminated union](#discriminated-unions) each
fill one literal, which names each branch's factory (`new_inline`,
`new_attachment`).
A constant is written through the property's
[setter of that constant](#union-setters), `inner.set_kind_user()`, or else
its public setter where that takes the constant's primitive:
`inner.set_done(false)`, and a number as a float literal matching the
`f64` setter, `inner.set_code(200.0)`. Where the property has no such
setter, because its setter takes an enum (`disposition` above reads and
writes its `EmailAttachmentDisposition`) or it is `readonly`, the
constant goes through a private `__set_<field>_<str|f64|bool|null>`
setter, declared in a private `extern "C"` block after the `impl`:

```rust
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(method, setter, js_name = "disposition")]
    fn __set_disposition_str(this: &EmailAttachment, val: &str);
}
// in new_inline:
inner.__set_disposition_str("inline");
```

A number names its branch's factory by its digits, with a leading `-`
spelled out: `code: 200 | -1` across two branches is `new_200` and
`new_neg1`, setting `200.0` and `-1.0`.

A required property typed as a *union* of literals (`direction: "next"
| "previous"`) is a value the caller chooses: it is one parameter, of
[the enum its getter reads](#union-setters)
(`TransitionOptions::new(direction: TransitionOptionsDirection)`), and no factory is
named for a literal of it. It is one parameter however the other fields
expand: when a dictionary's factories multiply past the limit and each
argument is one type, the literal union still takes every literal.

A union with a `string` member beside its literals (`disposition:
"inline" | string`) is an open set of literals, an enum with no arm to
bind apart, which the factory borrows as its setter does, in both
modes:

```rust
EmailAttachment::new(disposition: &EmailAttachmentDisposition, content, filename, r#type)
```

Literals of more than one kind are one enum in the IR, which the
factory takes whole [as its setter does](#union-setters): an `Options`
of `digits: "auto" | 0 | 1 | 2` has `new(digits: OptionsDigits)`
alone, and one of `mode: true | "x" | "y"` has `new(mode:
OptionsMode)`. One of a `readonly count: 1 | 2 | "auto"` beside
`width: number | "auto"`, whose `width` is a parameter of
`enum OptionsWidth { F64(f64); @js("auto") Auto; }`, has `new(count:
OptionsCount, width: f64)` and `new_auto(count: OptionsCount)`, which
fills `width`: a factory that fills a literal where `new` is taken is
named for the literals it fills.

A literal beside an enum that already holds it is that enum: `code: Code
| "a"` has `new(code: Code)` alone. A parameter of a payload enum with
string literals has a factory per literal and one per other arm, [as its
setter does](#union-setters), and one of the enum the getter reads: `mode:
"x" | "y" | number | false` in `Options` has `new_x()`, `new_y()`,
`new(mode: f64)`, `new_with_bool(mode: bool)` and
`new_with_options_mode(mode: &OptionsMode)`.

A dictionary whose constructors the IR leaves open
([IR lowering warnings](LOWERING.md#ir-lowering-warnings)) has `new()` alone, and
each required field is a method of its builder. An interface the IR
states no constructor for has no factory: `interface Sealed { label:
string; seal: never }` has `set_label` and no `Sealed::new`.

### A `readonly` property is a factory argument

A required `readonly` property is a constructor parameter with no
setter in the IR ([IR.md §7](IR.md#object-constructors)): the object a
factory makes is a new one, which the factory fills, through a private
setter declared in a private `extern "C"` block after the `impl`. For
`interface FooWithReadonly { readonly id: string; name: string; note?:
string }`:
```rust
impl FooWithReadonly {
    pub fn new(id: &str, name: &str) -> FooWithReadonly {
        Self::builder(id, name).build()
    }
    pub fn builder(id: &str, name: &str) -> FooWithReadonlyBuilder {
        let inner: FooWithReadonly = JsCast::unchecked_into(js_sys::Object::new());
        inner.set_id(id);
        inner.set_name(name);
        FooWithReadonlyBuilder { inner }
    }
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(method, setter)]
    fn set_id(this: &FooWithReadonly, val: &str);
}
```

A union-typed `readonly` field expands as a writable one does (`new`,
`new_with_array_buffer`), each over a private setter of its own, and a
wrapper over a private setter is a private `fn` too: `readonly value:
-1 | 1 | null` in `Feedback` has `new(value: FeedbackValue)` and
`new_with_null()` and no public `set_value_with_null`. The
builder wrapper has the writable optional fields (`note` above): an
optional `readonly` field has no builder method, and a dictionary with
no other optional field has no builder.

### A setter that catches is written through one that doesn't

A factory and a builder return no `Result`, so a write of theirs is
never caught. Where the setter of a property
[catches](#throws-x-on-getters), they write it through a private setter
of the same property that doesn't, `<setter>_uncaught`, declared in the
private `extern "C"` block. What the write throws leaves the helper as
JS threw it, as it does for any other property of a dictionary: no
error is made of it, so the type of
[`--error-type`](#--error-type-path--configurable-default-error) has
only to be `From<JsValue>` here too. For `get text(): str?; set
text(value: str) throws;`:

```rust
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(method, setter, catch)]
    pub fn set_text(this: &Init, val: &str) -> Result<(), JsValue>;
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(method, setter, js_name = "text")]
    fn set_text_uncaught(this: &Init, val: &str);
}
impl InitBuilder {
    pub fn text(self, val: &str) -> Self { self.inner.set_text_uncaught(val); self }
}
```

Each binding of the setter that a helper calls has its own
(`set_text_with_null_uncaught`), and a parent's setter has one on the
dictionary that inherits it. The name is one of the type's own block,
so it is numbered where a member has it (`set_text_uncaught_2`). A
setter that doesn't catch is written through as it is, and the output
of a dictionary with none that does is unchanged.

### Union setters

A setter is a callable like any other, and takes what the IR's setter
does ([LOWERING.md](LOWERING.md#a-setters-union)), the enum its getter
reads: Rust merges and widens none. A value of a payload enum is a
setter of the enum whole, which takes the bare name, as [any held
enum](#reads-and-writes) does, and one per arm with the standard
`_with_<type>` suffix, and so are an optional property's builder
methods: `headers?: Headers | Record<string, string>` has
`headers(&FetchOptionsHeaders)`, `headers_with_headers` and
`headers_with_record`. Calling more than one of them on the same
builder overwrites earlier values.

```ts
interface Options {
  mode: true | "x" | "y";
  inline: "x" | "y";
  level: 0 | 1 | 2;
  digits?: "auto" | 0 | 1 | 2 | 3;
  width?: number | "auto";
  open?: "x" | string;
  kind?: "text";
}
```

```
get mode(): OptionsMode;
set mode(value: OptionsMode);
get digits(): OptionsDigits?;
set digits(value: OptionsDigits);
get width(): OptionsWidth?;
set width(value: OptionsWidth);
get open(): OptionsOpen?;
set open(value: OptionsOpen);
get kind(): OptionsKind?;
set kind(value: OptionsKind);

enum OptionsMode { @js(true) True; @js("x") X; @js("y") Y; }
enum OptionsDigits { @js("auto") Auto; 0; 1; 2; 3; }
enum OptionsWidth { F64(f64); @js("auto") Auto; }
enum OptionsKind { @js("text") Text; }
```

```rust
pub fn mode(this: &Options) -> OptionsMode;
pub fn set_mode(this: &Options, val: &OptionsMode);
pub fn set_inline(this: &Options, val: OptionsInline);
pub fn set_level(this: &Options, val: OptionsLevel);
pub fn digits(this: &Options) -> Option<OptionsDigits>;
pub fn set_digits(this: &Options, val: &OptionsDigits);
pub fn set_width(this: &Options, val: &OptionsWidth);
pub fn set_width_with_f64(this: &Options, val: f64);
pub fn set_width_auto(&self);
pub fn set_open(this: &Options, val: &OptionsOpen);
pub fn set_kind(this: &Options, val: OptionsKind);
pub fn set_kind_text(&self);
```

* A literal arm is a setter of no argument,
  [as a literal parameter is](#inline-wrappers), named for the literal:
  `set_width_auto()`, and `set_kind_text()` for an enum of one literal.
  It is a wrapper passing the literal to a private import of the
  setter. No setter takes the literal's primitive, which would accept
  any string.
* An enum with no arm to bind apart is its type: one of string literals
  by value (`set_inline(OptionsInline)`, `set_kind(OptionsKind)`) and
  an open set of them borrowed (`set_open(&OptionsOpen)`), which is the
  [enum](#unions) the getter reads, so its value can be passed straight
  back.
* An enum of literals of more than one kind is taken whole and by value
  too, [each literal a variant](#a-literal-that-is-no-string):
  `set_mode(OptionsMode)` takes `OptionsMode::X` and
  `OptionsMode::True`, and `set_digits(OptionsDigits)`
  `OptionsDigits::Auto` and `OptionsDigits::_2`.
* A value of a payload enum binds as [a method's parameter
  does](#signature-flattening), a string literal arm being a constant,
  and the enum the getter reads whole: `set_width(&OptionsWidth)`,
  `set_width_with_f64(f64)` and `set_width_auto()`.
* Literal enums beside each other, or beside more literals, are one
  enum of them all in the IR, and one setter: `country?: Code | "T1"` has
  `set_country(OptionsCountry)`, and `unit?: DateUnit | TimeUnit` has
  `set_unit(OptionsUnit)`.
* Builder methods for optional fields follow their setter:
  `digits(&OptionsDigits)`, `width(f64)`, `width_auto()` and
  `width_with_options_width(&OptionsWidth)`, and `kind_text()` beside
  `kind(OptionsKind)`.

## Anonymous interface synthesis

An inline `{ … }` type the producer hoists is a named interface in the
IR ([LOWERING.md](LOWERING.md#anonymous-interface-synthesis)), and binds
as one written out: a [dictionary](#dictionary-builders) with its
factory, or a [discriminated union](#discriminated-unions).

An intersection's interface extends its named parts, `extends = A,
extends = B` on the wasm-bindgen side, with the dictionary builder for
the own members. Through [inherited members](#inherited-members) every
part's members are reachable on the result: `cf.country()` resolves on
`IncomingRequestCfProperties`, and `EmailMessageBuilder =
EmailReplyMessageBuilder & EmailDestinations` gets a factory over both
parts' fields. `options: R2GetOptions & { onlyIf: R2Conditional | Headers
}` and `type D1Result<T = unknown> = D1Response & { results: T[] }` are
`interface R2BucketOptions extends R2GetOptions` and `interface
D1Result<T = Any> extends D1Response`:

```rust
#[wasm_bindgen(extends = R2GetOptions, extends = Object, is_type_of = JsValue::is_object)]
pub type R2BucketOptions;
pub fn new(only_if: &R2Conditional) -> R2BucketOptions;
pub fn new_with_headers(only_if: &Headers) -> R2BucketOptions;

#[wasm_bindgen(extends = D1Response, extends = Object, is_type_of = { success: true, results })]
pub type D1Result<T>;
pub fn results<T>(this: &D1Result<T>) -> Vec<T>;
```

A parent no input declares is an empty class in the IR
([IR lowering warnings](LOWERING.md#ir-lowering-warnings)) and stays a
parent: `type X = Missing & { a: string }` is `extends = Missing,
extends = Object` beside `pub type Missing;`. A generic first parent is
spelled bare in `extends`, which
wasm-bindgen reads as `Parent<JsValue>`; the type still derives `Eq`
(see [Type-level
generics](#type-level-generics-propagate-to-every-binding-site)).

Two literals in a property's union are an interface each, shapes a
read can't tell apart ([Variants](#variants)): an optional property `p`
of `Nested` typed `{ … } | { … }` reads `Option<NestedP>`, an enum
of the one `Object` variant, and `{ … } | { … } | string` one of
`String` and `Object`, with a warning. Its setters take each interface.

## Discriminated unions

A discriminated union is an interface with a named object constructor
per branch in the IR ([IR.md §7](IR.md#object-constructors)), each
filling its discriminant as a constant, over the getters and setters of
the merged shape ([LOWERING.md](LOWERING.md#discriminated-unions)):

```
interface EmailAttachment {
  @js(object = { disposition = "inline", contentId = contentId, … })
  new inline(contentId: str, filename: str, type: str, content: EmailAttachmentContent);
  @js(object = { disposition = "attachment", … })
  new attachment(filename: str, type: str, content: EmailAttachmentContent);
  get disposition(): EmailAttachmentDisposition;
  get contentId(): str?;
  …
}
```

### Codegen shape

The extern block is the same as for any other dictionary — a single
`pub type Foo;` plus getter/setter bindings for the merged shape.

The `impl Foo` block emits a `new_*` and (when useful) a `builder_*`
factory per constructor. Each takes what **its own constructor** takes,
not what the merged shape requires — so the `inline` branch's
`contentId: str` is an argument of `new_inline(...)` even though the
merged shape reads `contentId` as optional.

```rust
EmailAttachment::new_inline(content_id: &str, filename: &str, r#type: &str, content: &str)
EmailAttachment::new_inline_with_array_buffer(content_id: &str, filename: &str, r#type: &str, content: &ArrayBuffer)

EmailAttachment::new_attachment(filename: &str, r#type: &str, content: &str)
EmailAttachment::new_attachment_with_array_buffer(filename: &str, r#type: &str, content: &ArrayBuffer)
```

The literal-collapse, value-union expansion, and `_with_<type>`
suffixing rules described in [Dictionary builders](#dictionary-builders)
all apply *within each branch* — branches don't influence each
other's suffix decisions.

Each branch narrows its discriminant to one literal, which its factory
fills as [a constant](#literal-type-discriminator-collapse). The merged
shape's setter takes the enum of every branch's literal, so the constant
goes through a private setter of its primitive, and a boolean
discriminant, whose merged setter takes `bool`, through the public one:

```rust
pub fn set_disposition(this: &EmailAttachment, val: EmailAttachmentDisposition);
fn __set_disposition_str(this: &EmailAttachment, val: &str);
// in new_inline:
inner.__set_disposition_str("inline");
// in Status::new_200:
inner.__set_code_f64(200.0);
// in ReadableStreamReadResult::new_false:
inner.set_done(false);
```

Likewise a field a branch narrows to one member of the merged union
(`data: ArrayBuffer` of `string | ArrayBuffer`) calls that member's
overload, `inner.set_data_with_array_buffer(data)`, not the first one.

A branch's factory passes `null` only where that branch's own
constructor fills it. With `{ kind: "file"; path: string } | { kind:
"none"; path?: null }` the merged `path` has a `set_path_with_null`
overload, and the factories are `new_file(path: &str)` and
`new_none()`: there is no `new_file_with_null`.

### Wrapper builder remains merged

The wrapper struct (`EmailAttachmentBuilder`) and its fluent setters
are computed from the **merged-shape optional set**, not per branch.
For `EmailAttachment` this means
`EmailAttachmentBuilder::content_id(self, val)` is always available,
even after `builder_attachment(...)`. The branch invariant is enforced
at the `new_<discriminator>` boundary; once you're past that, the
wrapper exposes the runtime-permissive view of the type. Calling
`.content_id(x)` after `builder_attachment(...)` writes through to
the JS object exactly as `set_content_id` would on the bare type —
no special branch enforcement.

### `builder_<branch>` suppression

A `builder_<branch>` goes with each `new_<branch>` when the wrapper has
a method to chain: a writable field that **not every branch fills**.
Every branch then has one, the branch that fills the field included,
and each `new_<branch>` goes through it:

```rust
// `contentId` is the wrapper's one method; the inline branch fills it and still has builder_inline:
EmailAttachment::new_inline(content_id, filename, r#type, content) {
    Self::builder_inline(content_id, filename, r#type, content).build()
}

// attachment branch leaves `contentId` to the wrapper:
EmailAttachment::new_attachment(filename, r#type, content) {
    Self::builder_attachment(filename, r#type, content).build()
}
```

This collapses to the existing all-required dictionary rule (see
[Dictionary builders](#dictionary-builders)) when the type has no
optional fields at all — there's nothing to chain, so `new(reqs)` is
emitted with an inlined body and no builder type is generated.

## Module-scoped constructor variables

A module's constructor variable is a class of the module in the IR,
under the name it is exported by
([LOWERING.md](LOWERING.md#module-scoped-constructor-variables)).
When `cloudflare:email` is listed in `--export`, it is emitted in the
module's `pub mod`, with its `#[wasm_bindgen(module = "cloudflare:email")]`
attribute attached to the extern block:

```rust
pub mod cloudflare {
    pub mod email {
        #[wasm_bindgen(module = "cloudflare:email")]
        extern "C" {
            pub type EmailMessage;
            #[wasm_bindgen(constructor, catch)]
            pub fn new(from: &str, to: &str, raw: &str) -> Result<EmailMessage, JsValue>;
            // ...
        }
    }
}
```

References from elsewhere are qualified, `cloudflare::email::EmailMessage`. See
[Module declarations and namespace
nesting](#module-declarations-and-namespace-nesting) for the
`--export` / `--external` knobs.

### Constructor variables named by a type alias

A constructor the IR states with `@js(new = path)` runs `new` on the
value at that path, and returns the type that declares it
([IR.md §6](IR.md#member-forms)): `@js(new =
"cloudflare:workers".RpcStub) new(value: T) throws;` in `interface
Stub<T>` of `namespace Rpc`
([LOWERING.md](LOWERING.md#constructor-variables-named-by-a-type-alias)).
The alias stays the type, and the constructor binds in the variable's
module with `js_class` naming the variable, keeping its own type
parameters:

```rust
pub type RpcStub<T> = super::super::rpc::Stub<T>;
#[wasm_bindgen(module = "cloudflare:workers")]
extern "C" {
    #[wasm_bindgen(constructor, js_class = "RpcStub", catch)]
    pub fn new<T: JsGeneric>(value: &T) -> Result<super::super::rpc::Stub<T>, JsValue>;
}
```

`RpcStub::new(&value)?` runs `new RpcStub(value)` and returns a stub that
any `Rpc.Stub<T>` parameter accepts. Overloads constructing the same type
are named like a class's (`new`, `new_with_*`), and each type takes its
own names. A literal with members besides its construct signatures and
`prototype` is no constructor variable: it binds as a value instead
(`pub fn extra() -> Object`).

## Signature flattening

A callable's overloads in the IR state every shape of arguments it
accepts ([IR.md §7](IR.md#7-overloads-and-the-js-call-dsl),
[LOWERING.md](LOWERING.md#overloads-and-parameters)): explicit
overloads, an optional parameter's prefixes, parameters of a payload
enum and spread variadics. One shared pipeline binds them (`ir_callables::build`
in `ts-gen-wasm-bindgen`), so the binding names and dedup behaviour stay
consistent across the four.

Each overload is a declaration of its own, so each expansion keeps its
own overload's return type, type parameters, doc and `throws`. The
overloads of merged declarations are in TypeScript's overload order,
the later declaration's first, so the later one gets the bare name (the
`parse` and `Stream` of LOWERING.md's examples):

```rust
#[wasm_bindgen(catch)]
pub fn parse(input: &str) -> Result<Object, JsValue>;
#[wasm_bindgen(catch, js_name = "parse")]
pub fn parse_with_array_buffer(input: &ArrayBuffer) -> Result<Object, JsValue>;
#[wasm_bindgen(catch, js_name = "parse")]
pub fn parse_with_reviver(input: &str, reviver: &Function) -> Result<Object, JsValue>;
#[wasm_bindgen(method, catch)]
pub fn write(this: &Stream, data: f64) -> Result<(), JsValue>;
#[wasm_bindgen(method, catch, js_name = "write")]
pub fn write_with_str(this: &Stream, data: &str) -> Result<(), JsValue>;
#[wasm_bindgen(method, catch)]
pub fn now(this: &Stream) -> Result<Date, JsValue>;
```

### The pipeline

A callable is bound from the overloads the IR states for it, and from
nothing else: what TypeScript alone decides (the order of merged
declarations, an optional parameter's prefixes, which unions expand,
the constants of a call) is settled there.

For every JS callable, `ts-gen`:

1. **Per-overload expansion**: Each overload gives one binding per
   combination of its parameters' arms. A parameter of a payload enum
   has an arm per arm of its enum (`enum Body { Str(str);
   ArrayBuffer(ArrayBuffer); }` → `[(string), (ArrayBuffer)]`), a string
   literal arm being a constant of its binding, so `make(fill: Fill)`
   with `enum Fill
   { @js("off") Off; @js("on") On; Str(str); }` is `make(&str)` beside
   the constants `make_off()` and `make_on()`; a
   `buffer` has its classes and its bytes (see [Buffers](#buffers));
   every other parameter is the one arm. A trailing variadic stays
   trailing. Unions inside generic type arguments do not distribute:
   `Array<A | B>` and `Record<K, A | B>` are each one parameter shape,
   not `Array<A> | Array<B>` or `Record<K, A> | Record<K, B>`.
   A parameter followed by another argument that the call can leave
   `undefined` (the `b: f64?` of `f(a: str, b: f64?, c: bool)`) takes
   `Option`, on its first arm alone where a shorter overload omits it
   (see [writes](#writes)). A
   parameter of an enum of literals alone, or of an open set of them,
   has no arm to bind apart and does not expand: it takes the enum (see
   [Unions](#reads-and-writes)). The expansion is the
   same under `--experimental-generic-mono` (see
   [primitive union arguments](#primitive-union-arguments)). An
   overload whose arms multiply past 64 bindings takes each enum
   whole, with a warning. The count is of the bindings the
   overload makes, a `!` parameter's `null` arm among them.
2. **Cross-overload dedup**: When two bindings take the same parameter
   list, as the IR types it or as Rust renders it, and pass the same
   constants, the later is dropped. Two overloads that both come down to
   `(callback)` produce only one binding. Bindings that differ only in
   the string literal they pass are each kept, and a lone literal stays
   apart from another overload's `string` in its place (see
   [literal-keyed overloads](#inline-wrappers)).
3. **Suffix assignment**: The bindings passing the same literals are a
   group, named among themselves; a group's literals name it
   (`get_json`) where another group passes others or none. Within a
   group, compute `_with_X` / `_with_X_and_Y` suffixes that disambiguate
   its bindings. The primary variant gets `""`; the others are named
   after the parameters that distinguish them (see
   [variant names](#variant-names)).

   The primary is the first overload's shortest binding, unless a
   shorter binding matches its leading parameters (names and types),
   in which case that one is the primary. An empty binding matches
   any prefix, so a zero-argument overload always takes the bare name.
   Declaration order alone would let a required-options overload claim
   the bare name for its longer form:

   ```ts
   get(key: string, options: Conditional): Promise<string | null>;
   get(key: string, options?: GetOptions): Promise<string>;
   put(key: string, value: string, options?: PutOptions): Promise<void>;
   put(entries: Record<string, string>, options?: PutOptions): Promise<void>;
   ```

   ```rust
   pub async fn get(this: &Store, key: &str) -> …;              // prefix of (key, options)
   pub async fn get_with_conditional(this: &Store, key: &str, options: &Conditional) -> …;
   pub async fn get_with_get_options(this: &Store, key: &str, options: &GetOptions) -> …;
   pub async fn put(this: &Store, key: &str, value: &str) -> …;  // first overload keeps it
   pub async fn put_with_entries(this: &Store, entries: &Object<JsString>) -> …;
   ```

The output is a list of `{ overload, name_suffix, params }`, each with
the constants it passes — a focused parameter-axis result. The
per-callable layer (`signatures::build_signatures`) then
handles the orthogonal decisions (base name, async-ness, `catch`, doc,
error type), reading each from the binding's own
overload. A setter is not a callable in this sense: it is bound with its
property (see [Property accessors](#property-accessors)).

### Examples

Optional truncation (`f(a: str)`, `f(a: str, b: f64)` and `f(a: str,
b: f64?, c: bool)`):

```rust
pub fn f(a: &str);
pub fn f_with_b(a: &str, b: f64);
pub fn f_with_b_and_c(a: &str, b: Option<f64>, c: bool); // `None` passes `undefined`
```

A parameter of a payload enum (`send(body: Body)`, of `enum Body {
Str(str); ArrayBuffer(ArrayBuffer); }`):

```rust
pub fn send(body: &str);
pub fn send_with_array_buffer(body: &ArrayBuffer);
```

Variadic (`log(...args: arr<Any>)`) — when it's the
only differentiator from a sibling overload, the parameter name becomes
the suffix:

```rust
#[wasm_bindgen(variadic)]
pub fn log(args: &[JsValue]);
```

Mixed inputs — overload + optional + union:

```ts
function show(): void;
function show(value: string | number, opts?: ShowOpts): void;
```

The IR states three overloads: `show()`, `show(value: ShowValue)`
and `show(value: ShowValue, opts: ShowOpts)`, of `enum ShowValue {
Str(str); F64(f64); }`. Step 1 expands the
last two over the enum's arms to four bindings: `(string)`, `(number)`,
`(string, opts)`, `(number, opts)`. Step 2 finds none the same as the
empty `()`. Step 3 assigns suffixes:

```rust
pub fn show() -> Result<(), JsValue>;
pub fn show_with_str(value: &str) -> Result<(), JsValue>;
pub fn show_with_f64(value: f64) -> Result<(), JsValue>;
pub fn show_with_str_and_opts(value: &str, opts: &ShowOpts) -> Result<(), JsValue>;
pub fn show_with_f64_and_opts(value: f64, opts: &ShowOpts) -> Result<(), JsValue>;
```

`variant_names_with` in `abi/src/naming.rs` handles the suffix
disambiguation, including readability adjustments when the same
parameter name appears in multiple alternatives.

### Variant names

A variant's suffix names what it adds beyond the bare form: the
parameters where it departs from the primary, by name where the primary
lacks the parameter, by type where a sibling has the same parameter with
another type.

```ts
until(other: PlainDate | string, options?: DifferenceOptions): Duration;
```

```rust
pub fn until(this: &PlainDate, other: &PlainDate) -> Result<Duration, JsValue>;
pub fn until_with_str(this: &PlainDate, other: &str) -> Result<Duration, JsValue>;
pub fn until_with_options(this: &PlainDate, other: &PlainDate, options: &DifferenceOptions) -> Result<Duration, JsValue>;
pub fn until_with_str_and_options(this: &PlainDate, other: &str, options: &DifferenceOptions) -> Result<Duration, JsValue>;
```

The `other` of `until_with_options` is the primary's own, so it goes
unnamed; `until_with_str_and_options` departs in both. Where two
variants would add the same thing at different positions, each is named
in full instead: `compare(one: A | B, two: A | B)` gives
`compare_with_b_and_a` and `compare_with_a_and_b`, never a lone
`compare_with_b` for one of them.

The same holds across overloads: `put(key, value, options?)` beside
`put(entries, options?)` gives `put_with_options` for the first with
options, and `put_with_entries` and `put_with_entries_and_options` for
the second, which departs from the primary in its parameter names.

A parameter's only dictionary type is the parameter spelled out, so it
takes the parameter's name, while the other types keep their own:

```ts
decrypt(algorithm: string | EncryptAlgorithm, data: BufferSource): Promise<ArrayBuffer>;
addEventListener(type: string, options?: ListenerOptions | boolean): void;
```

```rust
pub fn decrypt(this: &Crypto, algorithm: &str, ...);
pub fn decrypt_with_algorithm(this: &Crypto, algorithm: &EncryptAlgorithm, ...);
pub fn add_event_listener(this: &Target, r#type: &str) -> Result<(), JsValue>;
pub fn add_event_listener_with_options(this: &Target, r#type: &str, options: &ListenerOptions) -> Result<(), JsValue>;
pub fn add_event_listener_with_bool(this: &Target, r#type: &str, options: bool) -> Result<(), JsValue>;
```

Two dictionaries at one parameter are told apart by their type names, as
any other two types are.

Another type is another type in the IR, not another spelling. A callback
with a rest parameter is the untyped `Function` however the rest is
typed, so `setTimeout(callback: (...args: any[]) => void, msDelay?)`
beside `setTimeout<Args>(callback: (...args: Args) => void, msDelay?,
...args: Args)` shares its `callback` with the primary and is
`set_timeout_with_ms_delay_and_args`.

A base name that already reads `with` (`with`, `set_with`) continues the
suffix with `_and_`: `with(fields, options?)` gives `with` and
`with_and_options`, not `with_with_options`.

### `_with_<type>` suffix vocabulary

When a union expansion drives the suffix (same parameter name,
different types), the suffix mirrors the **Rust** lowering rather
than the TypeScript spelling, so the resulting binding name lines
up with what callers see in the function signature:

| TypeScript      | Rust (arg)       | Suffix          |
| --------------- | ---------------- | --------------- |
| `string`        | `&str`           | `_with_str`     |
| `"x"`, or `3` or `true` alone | (a constant of the call — see [literal-keyed overloads](#inline-wrappers)) | `_x`, `_3`, `_true` |
| `number` / `1` beside a type | `f64` | `_with_f64`  |
| a sized scalar (`i32`, `u8`, …) | `i32` | `_with_i32` |
| `boolean` / `true` beside a type | `bool` | `_with_bool` |
| `bigint`        | `BigInt`         | `_with_big_int` |
| `symbol`        | `&Symbol`        | `_with_symbol`  |
| `Array<T>` / `T[]` | `&[T]`        | `_with_slice`   |
| `Uint8Array`    | `&Uint8Array`    | `_with_uint8_array` |
| `Uint8Array` (its copy) | `&[u8]`  | `_with_slice`   |
| `Uint8Array` (its `{@slice view}`) | `&[u8]` / `&mut [u8]` | `_with_<param>_slice` |
| `ArrayBuffer \| ArrayBufferView` (per-monomorphization) | `impl BufferSourceLike` | `_with_buffer` |
| `Foo` (named)   | `&Foo`           | `_with_foo`     |
| `A.X` (qualified) | `&a::X`        | `_with_a_x`     |
| the union whole (a [held enum](#reads-and-writes)) | `&TimeZoneLike` | the bare name |
| `null`          | (dropped — see [Optional and nullable types](#optional-and-nullable-types)) | – |
| `undefined`     | (dropped, same)  | – |
| `unit` (a parameter of its own) | `Undefined` | `_with_undefined` |
| `any` / `unknown` | `&JsValue`     | `_with_js_value`|

For named JS types the snake-cased name doubles as the Rust
identifier (`Uint8Array` → `uint8_array`, also `&Uint8Array` in
the rendered type), so there's no separate translation table —
the same convention works in both directions. A qualified name
snake-cases its full path, like its Rust path (`A.X` → `a::X` →
`a_x`), so `A.X` and `B.X` don't collide. An arm of a parameter's
enum is named as its use would write it: `C` beside it in
`NS` is `_with_c`, and `_with_ns_c` from outside.

## A callable that throws returns a `Result`

A callable the IR states `throws` can throw
([IR.md §15](IR.md#15-exceptions)), and TypeScript carries no throw
information, so every function, method and constructor is `throws`
unless [annotated](LOWERING.md#throws-jsdoc). The binding of one that
throws catches, and returns what was thrown as the `Err` of a `Result`;
one the IR states no `throws` for is a plain call:

```rust
// frobnicate(): str throws;
#[wasm_bindgen(method, catch)]
pub fn frobnicate(this: &Foo) -> Result<String, JsValue>;

// measure(): f64;
#[wasm_bindgen(method)]
pub fn measure(this: &Foo) -> f64;
```

* A callable has one binding, under its own name: no trapping form
  stands beside the catching one. Each of its expansions (flattened
  overloads, `_with_` forms, the `_js_string` return variant) is a
  single catching form too.
* The error is what the IR says is thrown: `@throws {T}` → `T`,
  otherwise `JsValue`, or the
  [`--error-type`](#--error-type-path--configurable-default-error)
  default.
* [`@throws {never}`](#throws-never--a-callable-that-never-throws) is
  the only way to a plain binding (no `catch`, a bare `T`), for a
  constructor as for a method. A throw out of one aborts, as out of any
  import that doesn't catch.
* A getter or a setter catches by the same rule. A property of a
  `.d.ts` lowers without a `throws`, so its accessors are plain unless
  the getter is annotated (see
  [`@throws {X}` on getters](#throws-x-on-getters)).
* An async callable fails with its promise's rejection, and its sync
  [`<name>_promise` form](#name_promise--the-un-awaited-form) catches
  like any other sync binding: it stays a `Promise<T>`, which a
  synchronous throw rejects.
* A parameterless `toString()` that throws is `try_to_string`, since
  `to_string` is [`ToString`'s](#tostring-is-display).

A method an object needn't have (`@js(optional) stop(): f64 throws;`,
TypeScript's `stop?()`) binds as any other: its call throws where the
object has none, which `stop()` returns as its `Err`.

### A `never` return always catches

A callable whose return type is `never` cannot complete normally: it
throws (`valueOf(): never` on the Temporal classes), or never returns at
all (`process.exit(): never`, an assertion helper). A plain binding
could only trap, so a function, method or static method returning
`never`, a variable typed as such a function included, catches whatever
the IR states of its `throws`, and its success type is `()`.

```ts
declare class PlainDate {
  valueOf(): never;
}
declare function rejectLater(message: string): Promise<never>;
```

```rust
#[wasm_bindgen(method, catch, js_name = "valueOf")]
pub fn value_of(this: &PlainDate) -> Result<(), JsValue>;

// `Promise<never>`: the usual async pair, awaiting `()`
#[wasm_bindgen(catch, js_name = "rejectLater")]
pub async fn reject_later(message: &str) -> Result<(), JsValue>;
#[wasm_bindgen(catch, js_name = "rejectLater")]
pub fn reject_later_promise(message: &str) -> Promise<Undefined>;
```

* The callable is still bound: one that never returns without throwing
  is still worth calling, and `Ok(())` is simply never observed.
* The error type follows the usual rules: `@throws {T}` → `T`,
  otherwise the `--error-type` default.
* `@throws {never}` contradicts a `never` return. The return type wins
  and the annotation is ignored: the binding catches with the default
  error type.
* `Promise<never>` keeps its `async fn` and `_promise` forms, which
  both catch, even under `@throws {never}`.
  Both are typed as for `Promise<void>`: `Result<(), E>` and
  `Promise<Undefined>`. Under `--promise-returns promise` it is a
  catching `Promise<()>`, even under `@throws {never}`, in either
  generics mode: it never resolves, so its argument needn't be a JS type.
* The rule applies per overload and per expansion: where
  `check(value: string): string` and `check(value: number): never` are
  both annotated `@throws {never}`, the string form is a plain `check`
  and the number form a catching `check_with_f64`. The arms of a
  [literal-keyed cohort](#inline-wrappers) follow suit:
  `read(kind: "fail"): never` is a catching `read_fail()` wrapper over a
  catching `__read_fail` binding.
* Only a literal `never` return counts, not an alias of it. A property
  typed `never` has no binding, as the IR doesn't declare it
  ([IR lowering warnings](LOWERING.md#ir-lowering-warnings)).
* Inside a type `never` is any value: nothing is read as it, and the
  type that holds it is still one Rust names. A function type's
  `never` result is `JsValue`, a `future<never>` a type holds is the
  bare `Promise`, and a getter the IR does state as `never` reads
  `JsValue` (`get onfail(): fn(str) -> never;`, `get pending():
  arr<future<never>>;`, `get gone(): never;` of an `interface Task`):
  ```rust
  pub fn onfail(this: &Task) -> Function<fn(JsString) -> JsValue>;
  pub fn pending(this: &Task) -> Vec<Promise>;
  pub fn gone(this: &Task) -> JsValue;
  ```

### `toString()` is `Display`

A parameterless `toString(): string` method is the type's
`core::fmt::Display`. An inherent `to_string(&self) -> String` would
shadow the blanket `ToString` (clippy's `inherent_to_string`), so none
is declared: `format!("{x}")` and `x.to_string()` call JS `toString()`
through `Display`.

```ts
declare class PlainDate {
  toString(options?: PlainDateToStringOptions): string;
}
```

```rust
#[wasm_bindgen(method, catch, js_name = "toString")]
pub fn try_to_string(this: &PlainDate) -> Result<String, JsValue>;
#[wasm_bindgen(method, catch, js_name = "toString")]
pub fn to_string_with_options(
    this: &PlainDate,
    options: &PlainDateToStringOptions,
) -> Result<String, JsValue>;

impl core::fmt::Display for PlainDate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.try_to_string().map_err(|_| core::fmt::Error)?)
    }
}
```

* Only the parameterless binding is renamed. Its catching form is
  `try_to_string`, since `to_string` belongs to `ToString`, typed by the
  error model (`@throws`, `--error-type`), and is the form that keeps
  the JS error. A throwing `toString` makes `fmt` return `fmt::Error`,
  which `format!` and `.to_string()` turn into a panic.
* `@throws {never}` leaves no public catching form, so `fmt` calls a
  private `__to_string` extern instead, which catches.
* The overloads with parameters (`to_string_with_options`) and the
  per-monomorphization `to_string_js_string` variant keep their
  bindings.
* A `toString` that takes a required parameter or doesn't return
  `string` is an ordinary method.
* `Display` is not inherited by a subclass, but `.to_string()` is still
  found on the parent through `Deref`.

## `Promise<T>` returns become `async fn`

A callable whose result is a `future<T, E>`
([IR.md §16](IR.md#16-async)), as a `Promise<T>` return lowers
(`fetch(url: str): future<Response>`), emits an async signature with
`catch` (beside the sync
[`_promise` form](#name_promise--the-un-awaited-form)):

```rust
#[wasm_bindgen(catch)]
pub async fn fetch(url: &str) -> Result<Response, JsValue>;
```

* Its `Err` is the promise's rejection, or what the function throws
  before it returns a promise. Its `_promise` form, or
  `--promise-returns promise`, reports that throw as the promise's
  rejection.
* `wasm-bindgen` rewraps the `T` as `Promise<T>` on the JS side.
* Constructors and setters never become async.
* A `Promise`-typed *property* is a getter of the promise itself.

How a promise return is bound is the Rust generator's choice,
[`--promise-returns`](#--promise-returns): this pair is the default,
`both`.

### `<name>_promise` — the un-awaited form

An `async fn` import calls into JS only when the returned future is
first polled. Some callers need the JS call to have *started* by the
time the statement ends: a Durable Object constructor gating itself on
`blockConcurrencyWhile`, `ctx.waitUntil(promise)`, or a `Promise.race`
against a signal. Every `Promise`-returning callable therefore also
emits a sync sibling returning the typed promise itself:

```rust
#[wasm_bindgen(catch)]
pub async fn fetch(url: &str) -> Result<Response, JsValue>;
#[wasm_bindgen(catch, js_name = "fetch")]
pub fn fetch_promise(url: &str) -> Promise<Response>;
```

* The suffix is appended after any `_with_X` disambiguator
  (`fetch_with_init_promise`), as `_js_string` is.
* A function whose result is a promise is an async function, and its
  failures are the rejection
  ([IR.md §16](IR.md#16-async)), which travels inside the promise
  (`Promise<T, E>: IntoFuture<Output = Result<T, E>>`). So the form
  returns `Promise<T>`, wherever the callable is bound (a module, the
  global object) and whether or not it is declared `async`. It catches,
  like every other sync binding of what throws, and wasm-bindgen returns
  a synchronous throw as a promise rejected with it. `@throws {never}`
  makes it plain.
* The `async fn` returns a synchronous throw as its `Err` too, as it
  does a rejection.
* Only where the IR states the throw apart from the rejection
  (`future<T, E> throws X`, which no `.d.ts` lowers to) is the catching
  form a `Result<Promise<T, E>, E>`, whose `Err` is the throw.
* The promise rejects with what the `async fn` returns as `Err`:
  `@throws {T}` → `Promise<R, T>`, `--errors-as-error` →
  `Promise<R, Error>`, the `--error-enum` when one is generated, and
  `JsValue` (left implicit) otherwise or under `@throws {never}`. A
  `Promise<R, T>` upcasts to `Promise<R>` where a JS API takes one.
* A `Promise`-typed *property* is already a sync getter and gets no
  sibling.

### `--promise-returns`

`--promise-returns both | promise | async`
(`GenerateOptions::promise_returns`) chooses the binding of every
`Promise`-returning method and function. The IR says only
`future<T, E>`, so every mode binds the same JS calls.

```ts
/** @throws {TypeError} */
function parse(input: string): Promise<number>;
function text(): Promise<string>;
```

```rust
// both (the default)
#[wasm_bindgen(catch)]
pub async fn parse(input: &str) -> Result<f64, TypeError>;
#[wasm_bindgen(catch, js_name = "parse")]
pub fn parse_promise(input: &str) -> Promise<Number, TypeError>;
#[wasm_bindgen(catch)]
pub async fn text() -> Result<String, JsValue>;
#[wasm_bindgen(catch, js_name = "text")]
pub fn text_promise() -> Promise<JsString>;

// promise
#[wasm_bindgen(catch)]
pub fn parse(input: &str) -> Promise<f64, TypeError>;
#[wasm_bindgen(catch)]
pub fn text() -> Promise<String>;

// async
#[wasm_bindgen(catch)]
pub async fn parse(input: &str) -> Result<f64, TypeError>;
#[wasm_bindgen(catch)]
pub async fn text() -> Result<String, JsValue>;
```

* **`both`** is the pair above.
* **`promise`** binds one sync `name()` returning `Promise<T, E>`, with
  no `async fn` and no `_promise` suffix.
  * The call starts when the binding is called, so the promise can be
    handed on at once, and callers write `name().await`.
  * It is a catching import whose synchronous throw becomes the
    promise's rejection, and awaiting it yields `Result<T, E>`.
  * `E` is typed like any catching form, and `@throws {never}` drops
    `catch`: a plain `Promise<T>`.
  * Awaiting converts the settled value through `FromWasmAbi`, so `T`
    takes the `async fn`'s lowering (below) rather than the `_promise`
    form's handle. A promise of a Rust value is still a JS promise:
    `Promise<String>` upcasts to `Promise<JsString>` and to `Promise`,
    so it can be passed to JS APIs that take one.
* **`async`** binds the `async fn name()` alone, for an API surface with
  no sync forms. The promise is then only reachable by awaiting.

A literal-keyed cohort's wrappers, a `null` arm's and the `_js_string`
variants follow the mode: each is an `async fn` awaiting its binding, or
a sync function returning its promise.

### Awaited values lower like sync returns

The resolved value of an `async fn` import does not cross the boundary
as a `Promise<T>` payload: wasm-bindgen awaits the promise through
`JsFuture<T>`, whose resolve closure takes `T` by `FromWasmAbi`, the
same conversion a sync return gets, and awaiting a `promise`-mode
`Promise<T, E>` converts the same way. Both therefore use the top-level
return lowering, and only the `_promise` form, which hands out the JS
promise object itself, keeps the inside-generic wrappers:

| TypeScript                      | `async fn`                    | `promise` mode                | `_promise` form              |
| ------------------------------- | ----------------------------- | ----------------------------- | ---------------------------- |
| `Promise<boolean>`              | `Result<bool, E>`             | `Promise<bool>`               | `Promise<Boolean>`           |
| `Promise<number>`               | `Result<f64, E>`              | `Promise<f64>`                | `Promise<Number>`            |
| `Promise<string>`               | `Result<String, E>`           | `Promise<String>`             | `Promise<JsString>`          |
| `Promise<void>`                 | `Result<(), E>`               | `Promise<Undefined>`, or `Promise<()>` under `--experimental-generic-mono` | `Promise<Undefined>` |
| `Promise<string \| null>`       | `Result<Option<String>, E>`   | `Promise<Option<String>>`     | `Promise<JsNullable<JsString>>` |
| `Promise<number \| undefined>`  | `Result<Option<f64>, E>`      | `Promise<Option<f64>>`        | `Promise<JsOption<Number>>`  |
| `Promise<Foo[]>`                | `Result<Vec<Foo>, E>`         | `Promise<Vec<Foo>>`           | `Promise<Array<Foo>>`        |
| `Promise<A \| B>`, an enum `AB` | `Result<Ab, E>`               | `Promise<Ab>`                 | `Promise`, of any value      |
| `Promise<Foo>` (named JS type)  | `Result<Foo, E>`              | `Promise<Foo>`                | `Promise<Foo>`               |

The awaited value's own empties use the [read carrier](#reads)
(`Option<T>`) around that form; the `_promise` form's are an
[inner position](#inner-positions), which per-monomorphization gives
the carrier (`Promise<Option<JsString>>`, see
[the table](#per-monomorphization)). The exception is a list over an
in-scope type parameter: `get<T>(): Promise<T[]>` stays
`Result<Array<T>, E>` (`Promise<Array<T>>`), because awaiting converts
through `<Vec<T> as FromWasmAbi>`, which `T: JsGeneric` does not provide,
whereas a sync import erases `T` to its concrete representation first. A
JS value that contradicts the declaration (a number where
`Promise<string>` was declared) aborts at the conversion, exactly as a
sync `-> String` import would.

The `_promise` form keeps JS-typed parameters because the promise is a
JS object that flows into JS APIs (`waitUntil`, `Promise.race`), which
need `T: JsGeneric` to upcast it to `Promise<JsValue>`.

## `Iterator<T>` / `IterableIterator<T>` map to `js_sys::Iterator<T>`

Already-iterator types — anything that exposes the `next()` /
`{value, done}` protocol directly — map straight to the
`wasm-bindgen` typed iterator wrappers. Both the sync and async
families share a single dispatch:

| TypeScript               | Rust                            |
| ------------------------ | ------------------------------- |
| `Iterator<T>`            | `js_sys::Iterator<T>`           |
| `IterableIterator<T>`    | `js_sys::Iterator<T>`           |
| `IteratorObject<T>`      | `js_sys::Iterator<T>`           |
| `ArrayIterator<T>`, `MapIterator<T>`, `SetIterator<T>` | `js_sys::Iterator<T>` |
| `AsyncIterator<T>`       | `js_sys::AsyncIterator<T>`      |
| `AsyncIterableIterator<T>` | `js_sys::AsyncIterator<T>`    |
| `AsyncIteratorObject<T>` | `js_sys::AsyncIterator<T>`      |

The inner `T` lowers like any other generic argument: type
parameters lower to a bare ident (with the surrounding method or
type carrying a `<T: ::wasm_bindgen::JsGeneric>` bound), tuples
become `ArrayTuple<…>` (a tuple of one keeps its comma,
`ArrayTuple<(T,)>`), primitives become their JS wrapper forms.

The iterator objects are what the built-ins return (`Map.keys()` is a
`MapIterator<K>`), and what the web platform's own iterators extend. A
type that extends one extends the js-sys type, at `JsValue` as the
attribute takes a bare path, so it has its `next()`:

```ts
interface HeadersIterator<T> extends IteratorObject<T, BuiltinIteratorReturn, unknown> {
  [Symbol.iterator](): HeadersIterator<T>;
}
```

```rust
#[wasm_bindgen(extends = Iterator, extends = Object, is_type_of = JsValue::is_object)]
pub type HeadersIterator<T: ::wasm_bindgen::JsGeneric = JsValue>;
```

## `Iterable<T>` returns synthesize a wrapper with `[Symbol.iterator]()`

wasm-bindgen has no inline way to express the `Iterable<T>` protocol;
the IR states a top-level occurrence in return position as a
synthesized interface
([LOWERING.md](LOWERING.md#iterablet-returns)) whose one member is the
symbol's (`@js(symbol = iterator) iterator(): Iterator<Tuple<str, T>>`,
[IR.md §6](IR.md#member-forms)), bound as an extern type:
```rust
pub type SyncKvStorageList<T: ::wasm_bindgen::JsGeneric = JsValue>;

#[wasm_bindgen(method, catch, js_name = "[Symbol.iterator]")]
pub fn iterator<T: ::wasm_bindgen::JsGeneric>(
    this: &SyncKvStorageList<T>,
) -> Result<Iterator<ArrayTuple<(JsString, T)>>, JsValue>;

#[wasm_bindgen(method, catch)]
pub fn list(this: &SyncKvStorage) -> Result<SyncKvStorageList, JsValue>;
```

The bracketed `js_name` form matches wasm-bindgen's computed-property
syntax for symbol-keyed methods. An `Iterable<T>` the IR leaves in place
(inside unions, arrays, etc.) erases to `JsValue`. The method returning
the wrapper still has no argument to infer `T` from, so it hands back
the wrapper at its default (see [uninferrable type
parameters](#uninferrable-method-type-parameters)).

## `[Symbol.iterator]()` makes a reference iterable

A declared `[Symbol.iterator]()` binds as `iterator()`, like the one a
synthesized `Iterable<T>` wrapper has, and either makes a reference to
the type iterable:

```ts
declare class Headers {
  [Symbol.iterator](): IterableIterator<[key: string, value: string]>;
}
```

```rust
for (name, value) in &headers {
    // name: JsString, value: JsString
}
```

The item is what the iterator yields: a tuple `[K, V]` as the Rust tuple
`(K, V)`, any other as itself (`SqlStorageCursor<T>` yields `T`). A
throwing `[Symbol.iterator]()` or `next()` rethrows, as `for…of` does;
`iterator()` and `Iterator::next()` catch it. The impl reads the
iterator through a private `__iterator` import that doesn't catch, where
`iterator()` does. Beside a method of the JS name `iterator`, which is
the type's `iterator()`, the symbol's is `iterator_2()`, and the
reference iterates a private import of it.

On a generic type the impl bounds each item type that names a parameter
by `JsGeneric + FromWasmAbi`, which is what js-sys needs to read it out
of the iterator with and without `js_sys_unstable_apis`. Async iteration
has no such impl: a declared `[Symbol.asyncIterator]()` binds as
`async_iterator()`, under `js_name = "[Symbol.asyncIterator]"`,
returning the type it declares.
A method of any other well-known symbol binds the same way, named for
the symbol whatever the IR names the member: `@js(symbol = hasInstance)
test(value: Any): bool` is `has_instance(value)` under
`js_name = "[Symbol.hasInstance]"`. A symbol-keyed accessor has no
binding.

## In-scope generic type parameters

Bare type-parameter references (`T` in `put<T>(key: str, value: T)`
and `get<T = Any>(key: str): T?`) survive codegen as
`<T: ::wasm_bindgen::JsGeneric>` declarations rather than being erased:
```rust
pub fn put<T: ::wasm_bindgen::JsGeneric>(this: &KeyValueStore, key: &str, value: &T);
pub fn get<T: ::wasm_bindgen::JsGeneric>(this: &KeyValueStore, key: &str) -> Option<T>;
```

Passing `--experimental-generic-mono` selects wasm-bindgen's experimental
per-monomorphization path. Every generated extern block receives
`experimental_generic_mono`, type parameters omit the `JsGeneric` bound, and
bare type-parameter arguments are passed by value so each concrete Rust type
uses its native ABI representation. Each import states the ABI bounds it
needs, so a generic caller can read them off the declaration: `IntoWasmAbi`
for an argument (`T: RefIntoWasmAbi` for a borrowed `&T` and for the element
of a borrowed `&[T]`), `FromWasmAbi` for a return,
`Option<T>: IntoWasmAbi`/`Option<T>: FromWasmAbi` for an `Option<T>`,
`NullableIntoWasmAbi` for a written `Nullable<T>` (and
`NullableFromWasmAbi` for a `T?!` read's), and `'static`
when awaited. Imported types such as `Holder<T>` need only `'static`:

```rust
#[wasm_bindgen(experimental_generic_mono)]
extern "C" {
    pub fn identity<T>(value: T) -> T
    where
        T: IntoWasmAbi + FromWasmAbi;
    pub async fn load_holder<T>(this: &Store<T>) -> Result<Holder<T>, JsValue>
    where
        T: 'static;
}
```

Generated dictionary helpers call their extern setters from ordinary Rust, so
their type parameters carry the narrower ABI bound required at those call
sites. The extern declarations themselves remain unconstrained:

```rust
impl<T: ::wasm_bindgen::convert::IntoWasmAbi> EvaluationDetails<T> { /* … */ }
pub struct EvaluationDetailsBuilder<T> { /* … */ }
impl<T: ::wasm_bindgen::convert::IntoWasmAbi> EvaluationDetailsBuilder<T> { /* … */ }
```

The ABI bound stays on helper `impl` blocks whose methods call generated
setters. It is not attached to the builder struct itself, so merely storing or
returning a builder does not constrain its type parameter.

Array-buffer-view helper parameters retain their `TypedArray` widening bound.
In per-monomorphization mode the helper also repeats the reference ABI bound
that the import it calls states:

```rust
pub fn new<T: ::js_sys::TypedArray>(value: &T) -> TypedArrayOptions
where
    T: ::wasm_bindgen::convert::RefIntoWasmAbi,
{ /* … */ }
```

Concrete primitive arguments to locally declared generic types use native Rust
ABIs in this mode: `Details<boolean>`, `Details<number>`, and `Details<string>`
become `Details<bool>`, `Details<f64>`, and `Details<String>`. Aliases resolve
first, so `Details<Id>` with `type Id = string` is also `Details<String>`.
[Enums](#string-and-numeric-enums) are native leaves too,
so they stay named (`Details<Mode>`, `Details<Level>`, and `Details<"a" | "b">`
is `Details<AOrB>`, the enum of its literals), and an awaited
`Promise<Mode>` resolves to `Mode`. The IR's `unit` (`undefined`, `void`)
is `()` (`Pair<(), ()>`), as `Promise<void>` awaits `()`. A type parameter that shadows an alias
stays a type parameter. This native-leaf rule is deliberately limited to user
declarations. Built-in JS containers, tuples, iterators, and callbacks retain
their established wrapper elements (`Array<JsString>`,
`Map<JsString, JsString>`, and so on), except for the string leaves of an
argument, below.

Direct string arguments use argument-position `impl JsStringLike`, allowing
`&str`, `String`, `&JsString`, and `JsString` without caller-side conversion.
Each occurrence is an independent anonymous type parameter, so different
string arguments may use different representations without generated names
that could shadow source declarations. String returns remain concrete and get
one additive zero-copy variant bound to the same JS name:

```rust
pub fn value(default_value: impl ::wasm_bindgen::JsStringLike) -> String;
#[wasm_bindgen(js_name = "value")]
pub fn value_js_string(default_value: impl ::wasm_bindgen::JsStringLike) -> JsString;
```

The return transform preserves nullable, fallible, async, and locally declared
generic wrappers, using the same alias and union resolution as generic
arguments. If a return has multiple eligible string leaves, one `_js_string`
method replaces all of them rather than generating a Cartesian set of
variants:

```rust
pub fn details() -> Pair<f64, String>;
#[wasm_bindgen(js_name = "details")]
pub fn details_js_string() -> Pair<f64, JsString>;
```

Getters, including static getters, get the same additive variant:

```rust
#[wasm_bindgen(method, getter, js_name = "flagKey")]
pub fn flag_key<T>(this: &EvaluationDetails<T>) -> String;
#[wasm_bindgen(method, getter, js_name = "flagKey")]
pub fn flag_key_js_string<T>(this: &EvaluationDetails<T>) -> JsString;
```

No variant is generated when the return's only string leaves are inside
built-in containers (a `Promise<Array<string>>` getter or
[`_promise` form](#name_promise--the-un-awaited-form) keeps its single binding),
except for a top-level string list (below), or when the return is an
[enum](#unions): `"a" | "b"` returns its enum only.

Lists and built-in containers follow the same split between Rust strings and
JS handles. In an argument, every string leaf reached through slices and
built-in containers (`ArrayLike`, `Set`, `Map`, `Promise`, `Iterator`,
`AsyncIterator`) takes `impl JsStringLike`, which wasm-bindgen lowers per
instantiation. A `string[]` accepts `&[String]`, `&[&str]` or `&[JsString]`,
and an empty list needs its element type (`&[] as &[&str]`). Container
handles accept `JsString` elements, and also `String` under
`js_sys_unstable_apis`, where js-sys container elements are real generics
(`Array<String>`, `Set<String>`). A variadic rest array, a constructor's
included, lowers like any other list argument (`...parts: string[]` takes
`&[impl JsStringLike]`, `...values: number[]` takes `&[f64]`), since
wasm-bindgen spreads any sequence. A string list return, sync or awaited,
and its carrier (`Option<Vec<String>>`) get a
`_js_string` variant returning the list as one handle rather than decoding
every element:

```rust
pub fn set_tags(tags: &[impl ::wasm_bindgen::JsStringLike]);
pub fn set_tags_like(tags: &Array<impl ::wasm_bindgen::JsStringLike>);
pub fn set_rows(rows: &[Array<impl ::wasm_bindgen::JsStringLike>]);
pub fn lookup(values: &Map<impl ::wasm_bindgen::JsStringLike, Number>);
#[wasm_bindgen(variadic)]
pub fn join(parts: &[impl ::wasm_bindgen::JsStringLike]) -> String;
pub fn get_tags() -> Vec<String>;
#[wasm_bindgen(js_name = "getTags")]
pub fn get_tags_js_string() -> Array<JsString>;
pub async fn fetch_tags() -> Result<Vec<String>, JsValue>;
#[wasm_bindgen(js_name = "fetchTags")]
pub async fn fetch_tags_js_string() -> Result<Array<JsString>, JsValue>;
```

Async returns use the top-level return lowering in both modes, so this mode
only adds the `_js_string` variant, on the same terms as a sync return:

| TypeScript | Default | `--experimental-generic-mono` |
|---|---|---|
| `Promise<string>` | `Result<String, _>` | `Result<String, _>` + `_js_string` |
| `Promise<string \| undefined>` | `Result<Option<String>, _>` | `Result<Option<String>, _>` + `_js_string` |
| `Promise<Details<string>>` | `Result<Details<JsString>, _>` | `Result<Details<String>, _>` + `_js_string` |
| `Promise<Array<string>>` | `Result<Vec<String>, _>` | `Result<Vec<String>, _>` + `_js_string` |
| `Promise<string[] \| null>` | `Result<Option<Vec<String>>, _>` | `Result<Option<Vec<String>>, _>` + `_js_string` |

The `_js_string` variant of an awaited value resolves the `JsString` form
(`Result<Array<JsString>, _>`, `Result<Option<Array<JsString>>, _>`). The
`_promise` form gets no variant: its string leaves are already inside the
`Promise` handle (`Promise<Array<JsString>>`). Under `--promise-returns
promise` the variant is the promise (`Promise<Array<JsString>>` beside
`Promise<Vec<String>>`).

This can increase code size because wasm-bindgen generates a separate shim and
descriptor for every instantiation. The option is experimental and tracks the
upstream attribute of the same name.

Parse-time, every type-parameter-bearing declaration (class,
interface, type alias, method, function, namespace) creates a child
**body scope** with its `<T, ...>` bound as
`Binding::TypeParam`. Codegen consults `scopes.resolve_binding` at
each name-emission site — when a name resolves to a type parameter,
it lowers to a bare Rust ident; otherwise it goes through the
regular declared-type / external-map / `JsValue` fallback path.

Methods redeclare every type parameter mentioned in their signature,
even those inherited from the surrounding type. `js_sys` follows the
same convention (see `js_sys::Array::for_each<T: JsGeneric>`).

A type parameter a member declares and its signature never names is in
scope for none of it and declared by no binding. Among the parameters in
scope a bare name is a parameter's, so a type of the module named like
one is named from the module: `class Item {}` beside
`class Box<Item> extends .Item { put(v: Item): .Item; }` extends
`self::Item`, and `put` takes an `Item` and returns a `self::Item`, where
`pick<Item>(v: .Item)` is `pick(v: &Item)`.

A parameter named as the type that declares it, or whose member does,
would leave that type no name, so it takes the first letter from `T` that
the class names nothing by: `class Stack<Stack> { push(item: Stack):
Stack; }` is `pub type Stack<T>` with `push(this: &Stack<T>, item: &T) ->
T`, and `each<Queue>(item: Queue)` in a `class Queue` is
`each<T>(this: &Queue, item: &T)`.

### Uninferrable method type parameters

A callable-level parameter that no argument mentions once lowered would
have to be named at every call, so it gets two bindings: the plain name
reads it at its default and needs no annotation, and a `_typed` twin
keeps it for the caller to name. The rule, per parameter:

1. Mentioned by an argument: kept, inferred at the call, with no twin. A
   callback counts as it lowers: its parameters and its return count, but a
   callback with a rest parameter is the untyped `Function` and
   mentions nothing. A variadic rest likewise counts as it lowers: by default
   it is `&[JsValue]` and mentions nothing, while under
   `--experimental-generic-mono` a rest array lowers to a slice, so
   `of<T>(...items: T[]): Row<T>` keeps `T` (`fn of<T>(items: &[T]) ->
   Result<Row<T>, JsValue>`) where the default has `of(items:
   &[JsValue]) -> Result<Row, JsValue>` and `of_typed::<T>`.
2. Otherwise the plain name reads it as TypeScript infers it with
   nothing to go on: the default declared by the generic type `T`
   instantiates in the return (`Row<T = Record<string, unknown>>` →
   `Object`), else the method's own default (`list<T = unknown>` →
   `JsValue`), else its class or interface bound (`pick<T extends
   Cursor>` → `Cursor`), else `any`. A type's default that names that
   type's own parameters (`U = Box<T>`) is skipped, since those names
   are unbound in the method.
3. The `_typed` twin keeps the parameters the return mentions:
   `storage.get_typed::<JsString>(key)`, `stmt.all_typed::<Row>()`. One
   the return never mentions is dropped from both, and a twin whose
   lowered return is the plain one's is left out.

`_typed` closes the binding's name, after any `_with_` suffix and before
the forms derived from it: `first_with_col_name_typed`,
`list_typed_promise`. Each overload of a method or free
function applies the rule to its own type parameters, and so does each
arm of a [literal-keyed overload](#inline-wrappers): workers-types'
`get(key, "json")` is `get_json(key)` beside `get_json_typed::<Row>(key)`.

```ts
interface Store {
  put<T>(key: string, value: T): Promise<void>;
  get<T = unknown>(key: string): Promise<T | undefined>;
  transaction<T>(closure: (tx: Store) => Promise<T>): Promise<T>;
  run<T = unknown>(): Promise<Row<T>>;
  list<T = unknown>(): Promise<Map<string, T>>;
  schedule<Args extends unknown[]>(callback: (...args: Args) => void, ...args: Args): number;
}
```

```rust
pub async fn put<T: JsGeneric>(this: &Store, key: &str, value: &T) -> Result<(), JsValue>;
pub async fn get(this: &Store, key: &str) -> Result<JsValue, JsValue>;
pub async fn get_typed<T: JsGeneric>(this: &Store, key: &str) -> Result<Option<T>, JsValue>
where
    Option<T>: FromWasmAbi;
pub async fn transaction<T: JsGeneric + FromWasmAbi>(this: &Store, closure: &Function<fn(Store) -> Promise<T>>) -> Result<T, JsValue>;
pub async fn run(this: &Store) -> Result<Row, JsValue>; // Row<Object>, the default
pub async fn run_typed<T: JsGeneric>(this: &Store) -> Result<Row<T>, JsValue>;
pub async fn list(this: &Store) -> Result<Map<JsString, JsValue>, JsValue>;
pub async fn list_typed<T: JsGeneric>(this: &Store) -> Result<Map<JsString, T>, JsValue>;
pub fn schedule(this: &Store, callback: &Function, args: &[JsValue]) -> Result<f64, JsValue>;
```

### Keyed members

A type parameter bounded by `keyof` a map, where another argument is
typed by an index of that map, ties a string to a type: the key passed
picks the property that types the rest of the call. The plain name reads
it erased, as it always has: the key is a `&str`, and the index is the
type the IR states for it, `M[K] = T`
([LOWERING.md](LOWERING.md#what-a-lookup-reads-as-with-its-key-erased)):
the one type the map's properties are, the class they extend, or the
enum of them, which binds as any [enum](#unions) does. A `_typed` twin
states the relation. It takes the
key as a type argument in place of the string, a marker type that
implements `MapKey` for the map, and reads each index as that marker's
`Value`.

```ts
interface SocketEventMap {
  message: MessageEvent;
  close: Event;
}
declare class EventTarget<EventMap extends Record<string, Event> = Record<string, Event>> {
  addEventListener<Type extends keyof EventMap>(type: Type, handler: (event: EventMap[Type]) => void): void;
}
declare class Socket extends EventTarget<SocketEventMap> {}
```

```rust
pub trait MapKey<M: ?Sized> {
    type Value: JsGeneric;
    const KEY: &'static str;
}
pub mod socket_event_map {
    pub struct Message;
    impl MapKey<SocketEventMap> for Message {
        type Value = MessageEvent;
        const KEY: &'static str = "message";
    }
    pub struct Close; // Value = Event, KEY = "close"
}
impl<EventMap: JsGeneric> EventTarget<EventMap> {
    pub fn add_event_listener_typed<K: MapKey<EventMap>>(&self, handler: &Function<fn(K::Value) -> Undefined>) -> Result<(), JsValue>;
}
impl Socket {
    pub fn add_event_listener_typed<K: MapKey<SocketEventMap>>(&self, handler: &Function<fn(K::Value) -> Undefined>) -> Result<(), JsValue>;
}

socket.add_event_listener_typed::<socket_event_map::Message>(&on_message)?; // fn(MessageEvent)
socket.add_event_listener("message", &on_event)?; // fn(Event), as before
```

* `MapKey` is emitted once, with a module per declared map a twin can
  be called with: the map's name in snake case, holding a marker per
  property, its key cased as a type is and numbered as types are where
  two case alike (`Url` and, for `URL`, `Url2`). A property whose type
  isn't a non-generic class or interface has no marker.
* The twin wraps the plain binding, passing `K::KEY` for the key, so it
  is the same under `--experimental-generic-mono`. `_typed` closes the
  name as it does for an
  [uninferrable parameter](#uninferrable-method-type-parameters):
  `add_event_listener_typed`,
  `add_event_listener_with_event_listener_object_typed`.
* A subclass derefs to its parent at the parent's default map, so where
  the map is the parent's type parameter, each non-generic class that
  extends the parent at a declared map has the twin over that map
  (`Socket` above).
* An open map (`Record<string, Event>`) has no markers, since any
  string is a key: the plain name is its only reading.
* A map only keys and indexes name is a [type
  interface](#type-interfaces): the type `MapKey<M>` is over and its
  marker module, and no dictionary. One that nothing of the output
  names, as the map of a twin or as a type argument, isn't declared.
* A member keeps the plain name alone where the twin couldn't state it:
  a keyed return, a chained or literal index
  (`AiModelList[Name]["inputs"]`), an argument whose index states an
  enum, which a marker's value doesn't cast to (`value: &SizesKind`), a
  literal-keyed overload, a member
  of a declared module or namespace, and a callable that already has a
  `_typed` twin for an uninferrable parameter.

### Type-level generics propagate to every binding site

When the surrounding *type* declares parameters
(`interface Foo<T> { … }` / `declare class Foo<T> { … }`), those
parameters thread through every site that mentions `Foo`:

* The `pub type` declaration in the extern block —
  `pub type Foo<T: ::wasm_bindgen::JsGeneric = JsValue>;`. Every
  parameter carries a Rust default: the lowered TS default when one is
  declared (`EventTarget<EventMap = Record<string, Event>>` →
  `= Object<Event>`), otherwise `JsValue`. Upstream declarations use
  type parameters mostly as phantom refinements
  (`Request<CfHostMetadata, Cf>`, `ReadableStream<R>`), and the
  defaults keep the bare name usable everywhere the parameter is
  irrelevant: in `extends = Foo`, in return types of other bindings,
  and in user code. A default lowers like an inner type argument
  (`string` → `JsString`, named types by reference, earlier parameters
  by name); when its target erases to `JsValue` (an unresolved name,
  a [union's enum](#lists-and-inner-positions), a type argument with no binding) the
  whole default is `JsValue`, type arguments included. Under `--experimental-generic-mono` a `string`,
  `number` or `boolean` default is the native type a written argument
  is there: `declare class Foo<T = string>` is
  `pub type Foo<T = String>;`, a `number` default is `f64` and a
  `boolean` one `bool`, so the bare `Foo` reads its value as a
  `String`. Any other default is the same in both modes (`T = Date`,
  `T = unknown`): an enum declared as the default is the `JsString` it
  is without the flag (`T = Kind` with `type Kind = "a" | "b"`, and `T =
  "x" | "y"`, the enum of its literals). Rust
  accepts defaults only on the type
  definition, so dictionary builders and helper `impl`s keep the plain
  form.
* Every reference to the type leaves the trailing arguments that equal
  the declared Rust defaults to them, in both modes. `fetch(input:
  RequestInfo)` instantiates `Request<unknown, CfProperties<unknown>>`,
  which lowers to `Request<JsValue, JsValue>` and, where
  [generic hoisting](#generic-hoisting-for-parameters) leaves it, is
  written `Request`, and `Foo<string, unknown>` with `B = unknown` is `Foo<JsString>`. A
  default naming an earlier parameter is read with that parameter's
  argument, so `Holder<string, Box<string>>` with `U = Box<T>` is
  `Holder<JsString>`. Only the trailing run goes, as Rust can't skip a
  middle argument (`Holder<unknown, Box<string>>` stays
  `Holder<JsValue, Box_<JsString>>`), and the comparison is with the
  Rust spelling. Under `--experimental-generic-mono` a written
  `Foo<string>` is the `Foo<String>` a declared `T = string` defaults
  to there, so it is the bare `Foo`, and `Foo<number>` against it
  stays `Foo<f64>`. A result the IR states at its declared defaults
  (`Foo<Str>`) is the bare name in one binding, with no `_js_string`
  variant, as the bare name writes no string to return as a handle. A
  default naming an earlier parameter isn't the argument the IR states
  for it, so `Pair<string, string>` with `B = A` is `Pair` beside a
  variant returning `Pair<JsString>`. The argument and the default are
  compared as the declarations they name, the default where its type
  is declared: with `T = D` in a namespace `NS` that has a `D` of its
  own, `NS.Foo<NS.D>` is the bare `ns::Foo` from anywhere, and
  `NS.Foo<D>` written outside `NS` names the `D` there and stays
  `ns::Foo<D>`. An
  `undefined` argument, `()` there, is the `Undefined` its parameter
  defaults to: `Fetcher<undefined>` with `T = undefined` is `Fetcher`
  in both modes, as is a `Fetcher<T>` whose `T` no argument infers.
* Every getter / setter / method `fn` — redeclares
  `<T: ::wasm_bindgen::JsGeneric>` on the `fn` and uses
  `this: &Foo<T>`. The redeclaration is mandatory because each
  `extern "C"` `pub fn` is independent — the bound on `pub type`
  doesn't propagate to its sibling functions.
* Constructors, static methods and static accessors have no `this`, so
  they declare only the type-level parameters their own signature
  mentions: one a signature doesn't name is one no call could infer. Of
  `class Cache<K, V>`, `static get shared(): Cache<str, V>;` declares
  `V` alone and `static set limit(value: f64);` none:
  ```rust
  #[wasm_bindgen(static_method_of = Cache, getter)]
  pub fn shared<V: JsGeneric>() -> Cache<JsString, V>;
  #[wasm_bindgen(static_method_of = Cache, setter)]
  pub fn set_limit(val: f64);
  ```
  A
  constructor that mentions some returns `Foo<…>` with the mentioned
  parameters by name and the rest at their defaults; one that
  mentions none returns the bare `Foo`, so `Foo::new()` never needs a
  turbofish:
  ```rust
  pub fn new() -> Result<TransformStream, JsValue>;
  pub fn new_with_transformer<I: JsGeneric, O: JsGeneric>(
      transformer: &Transformer<I, O>,
  ) -> Result<TransformStream<I, O>, JsValue>;
  ```
  A default that names an earlier parameter takes that parameter's
  argument, so an unmentioned name never reaches the signature:
  ```ts
  declare class Chained<A = string, B = A, C = number> { constructor(c: C); }
  ```
  ```rust
  pub fn new<C: JsGeneric>(c: &C) -> Result<Chained<JsString, JsString, C>, JsValue>;
  ```
  A constructor that leaves a parameter at its default also gets a
  `_typed` twin binding every type-level parameter, for the instance
  the caller names. wasm-bindgen declares a constructor's type
  parameters on the type, so that is where they are written:
  ```rust
  pub fn new_typed<I: JsGeneric, O: JsGeneric>() -> Result<TransformStream<I, O>, JsValue>;
  pub fn new_typed<A: JsGeneric, B: JsGeneric, C: JsGeneric>(c: &C) -> Result<Chained<A, B, C>, JsValue>;
  ```
  ```rust
  let plain = TransformStream::new()?;
  let typed = TransformStream::<Uint8Array, JsString>::new_typed()?;
  ```
* A dictionary's `new` and `builder` factories follow the constructor
  rule: one whose required fields leave a parameter open makes the
  default instantiation, and `new_typed` / `builder_typed` any other.
  ```ts
  interface FetchOptions<Cf = string> { method?: string; cf?: Cf; }
  ```
  ```rust
  let plain: FetchOptions = FetchOptions::builder().method("GET").build();
  let typed = FetchOptions::<Number>::builder_typed().cf(&cf).build();
  ```
  A factory whose arguments mention every parameter stays one generic
  function (`EvaluationDetails::new(flag_key, &value)`).
* `extends Foo<X>` lowers to `extends = Foo` where it is the first, the
  `Deref`: wasm-bindgen builds that one at its defaults, which make the
  bare head valid. An ancestor after the first is listed at its
  arguments ([Classes](#classes)).
* A generic type derives `PartialEq, Eq` like any other imported type.
  wasm-bindgen emits both as handle identity with no bound on the type
  parameters (wasm-bindgen#5383), so `Foo<JsValue>`, a subclass of
  `Foo<{…}>` and a child of `Record<string, unknown>` all compare.
* An `async fn` whose resolved value is a bare type parameter bounds
  it `T: JsGeneric + FromWasmAbi` — `JsFuture<T>` converts the
  settled value through `FromWasmAbi`. This holds for methods,
  statics and free functions alike
  (`static load<T>(): Promise<T>` → `pub async fn load<T: JsGeneric +
  FromWasmAbi>() -> Result<T, JsValue>`). A returned promise of one
  keeps the plain bound (`pub fn load_promise<T: JsGeneric>() ->
  Promise<T>`): awaiting needs `T: FromWasmAbi`, which a concrete `T`
  has. A callback type keeps it too (`Function<fn() -> Promise<T>>`).
* For dictionaries: the factory `impl<T: ::wasm_bindgen::JsGeneric>
  Foo<T>` block, the wrapper struct
  `pub struct FooBuilder<T: ::wasm_bindgen::JsGeneric>`, and the
  builder `impl<T: ::wasm_bindgen::JsGeneric> FooBuilder<T>`.

Bounds are composed in a fixed order so the output is stable across
binding sites:

1. **Type-level params** (declared on `Foo<T, …>`), in declaration
   order. These come first so `<T: JsGeneric, U: JsGeneric>` aligns
   with `this: &Foo<T, U>`.
2. **Method-local params** collected from the callable's signature
   types (return type and parameters). A method's own
   `method<U>(…)` `U` lands here, behind any type-level params.
3. **ABV widening synthetics** (`<Tn: TypedArray>`) emitted by
   `generate_dictionary_params` for `ArrayBufferView` arguments.
   Always last. They take the first of `T, U, V, …` not already bound
   in scope, so `GenAbv<T>`'s setter is
   `set_data<T: JsGeneric, U: TypedArray>(this: &GenAbv<T>, val: &U)`.

`impl<T: …> Foo<T>` blocks (factories, builders) carry the type-level
bounds on the `impl` header; methods inside the impl do **not**
redeclare them (Rust forbids the duplicate). Only method-local
collected bounds and ABV synthetics appear on `fn`s inside an `impl`.

Return types are spelled out as `Foo<T>` / `FooBuilder<T>` rather than
`Self`, so the generic and non-generic factory paths emit the same
structural shape. The factory bodies use `Self::builder(…)` to
short-hand the static-method call (path position, not type position),
which works inside both kinds of `impl` blocks.

```ts
interface EvaluationDetails<T> {
  flagKey: string;
  value: T;
  variant?: string | undefined;
}
```

becomes

```rust
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(extends = Object, is_type_of = JsValue::is_object)]
    pub type EvaluationDetails<T: ::wasm_bindgen::JsGeneric>;
    #[wasm_bindgen(method, getter, js_name = "flagKey")]
    pub fn flag_key<T: ::wasm_bindgen::JsGeneric>(this: &EvaluationDetails<T>) -> String;
    #[wasm_bindgen(method, getter)]
    pub fn value<T: ::wasm_bindgen::JsGeneric>(this: &EvaluationDetails<T>) -> T;
    // … setters mirror the getters …
}
impl<T: ::wasm_bindgen::JsGeneric> EvaluationDetails<T> {
    pub fn new(flag_key: &str, value: &T) -> EvaluationDetails<T> {
        Self::builder(flag_key, value).build()
    }
    pub fn builder(flag_key: &str, value: &T) -> EvaluationDetailsBuilder<T> { … }
}
pub struct EvaluationDetailsBuilder<T: ::wasm_bindgen::JsGeneric> {
    inner: EvaluationDetails<T>,
}
impl<T: ::wasm_bindgen::JsGeneric> EvaluationDetailsBuilder<T> {
    pub fn variant(self, val: &str) -> Self { … }
    pub fn build(self) -> EvaluationDetails<T> { self.inner }
}
```

### Primitive-constrained parameters erase

A type parameter the producer erases isn't in the IR: it is dropped
from the declaration and from every reference, where it reads as the
primitive
([LOWERING.md](LOWERING.md#primitive-constrained-parameters-erase)), so
`interface KVNamespace<Key extends string>` is `interface KVNamespace`:
```rust
pub type KvNamespace;
pub async fn get(this: &KvNamespace, key: &str) -> Result<Option<String>, JsValue>;
pub async fn list(this: &KvNamespace) -> Result<KvNamespaceListResult, JsValue>;
pub fn typed(this: &Env) -> KvNamespace;
```

(`list`'s own `Metadata` reads at its default, as no argument infers it,
beside `list_typed`; see [uninferrable type
parameters](#uninferrable-method-type-parameters).)

In per-monomorphization mode, the erased `Key` therefore adds no
`list_js_string` variant. An alias that keeps its parameters, `type
Params<P = Any> = Record<ParamsKind>;`, is `pub type Params =
Object;`.

### Generic hoisting for parameters

TypeScript accepts any `Request<M, C>` where `Request<unknown,
CfProperties>` is expected, through covariance. The erased Rust form
`&Request<JsValue, JsValue>` would take only that one instantiation,
so a caller holding a `Request<MyMeta, MyCf>` would have to upcast it
and lose its type. So when a parameter's own type is a generic class or
class-like interface and one of its argument positions lowers to the
top type `JsValue` (a default, `unknown`/`any`, a union's enum), that
position takes a fresh type parameter on the binding instead:

```ts
declare function fetch(input: RequestInfo | URL, init?: RequestInit<RequestInitCfProperties>): Promise<Response>;
```

```rust
pub async fn fetch<CfHostMetadata: ::wasm_bindgen::JsGeneric, Cf: ::wasm_bindgen::JsGeneric>(
    input: &Request<CfHostMetadata, Cf>,
) -> Result<Response, JsValue>;
#[wasm_bindgen(catch, js_name = "fetch")]
pub async fn fetch_with_str(input: &str) -> Result<Response, JsValue>;
```

Under `--experimental-generic-mono` the fresh parameters are unbounded,
like the owning type's own: each mono position states the ABI bound it
crosses at, and a handle's type arguments cross at none, so JS handles and
native leaves alike are accepted (`Envelope<String, f64>`).

* Free functions, constructors, methods and static methods hoist, sync,
  `async` and `_promise` forms alike. Only parameters do: a return keeps
  the [declared defaults](#type-level-generics-propagate-to-every-binding-site)
  (`fn copy(…) -> Envelope`), as does a setter's value.
* Only the parameter's own type hoists, including each arm a union
  [expands](#signature-flattening) to (`fetch` above, beside
  `fetch_with_str`). Inside `Option<…>` or any other wrapper the
  defaults stay: Rust's fn generics have no defaults, so a caller
  passing `None` would need a turbofish.
* Positions holding anything else keep it (`Envelope<string>` is
  `&Envelope<JsString, Body>`), and a trailing one equal to its default
  is left to it, read against the hoisted parameters.
* A dictionary (and a discriminated union) doesn't hoist. It is built
  through its generated factory, whose type parameters only the
  parameter it is passed to pins, so `f(&Options::new())` keeps
  compiling without an annotation.
* Each fresh parameter is named after the declaration's type parameter,
  numbered (`Meta2`) past the binding's own parameters, a method's
  class parameters included, and past any declared type it would
  shadow (`QueueEvent<Body = unknown>` hoists `Body2` beside the
  `Body` interface). They are declared after the bounds listed above:

```rust
pub fn forward<Meta: JsGeneric, Body: JsGeneric, Meta2: JsGeneric, Body2: JsGeneric>(
    this: &Envelope<Meta, Body>,
    other: &Envelope<Meta2, Body2>,
) -> String;
```

### Primitive union arguments

In per-monomorphization mode, primitive union arguments expand per member
through [signature flattening](#signature-flattening), exactly as without
it, so the names are the same in both modes. Only the argument types
differ: a string member takes `impl JsStringLike`.

```ts
function setValue(value: string | number): void;
function hasKey(key: PropertyKey): boolean;
function send(to: Target | string | number): void;
```

```rust
#[wasm_bindgen(catch, js_name = "setValue")]
pub fn set_value(value: impl ::wasm_bindgen::JsStringLike) -> Result<(), JsValue>;
#[wasm_bindgen(catch, js_name = "setValue")]
pub fn set_value_with_f64(value: f64) -> Result<(), JsValue>;
#[wasm_bindgen(catch, js_name = "hasKey")]
pub fn has_key(key: impl ::wasm_bindgen::JsStringLike) -> Result<bool, JsValue>;
#[wasm_bindgen(catch, js_name = "hasKey")]
pub fn has_key_with_f64(key: f64) -> Result<bool, JsValue>;
#[wasm_bindgen(catch, js_name = "hasKey")]
pub fn has_key_with_symbol(key: &Symbol) -> Result<bool, JsValue>;
#[wasm_bindgen(catch)]
pub fn send(to: &Target) -> Result<(), JsValue>;
#[wasm_bindgen(catch, js_name = "send")]
pub fn send_with_str(to: impl ::wasm_bindgen::JsStringLike) -> Result<(), JsValue>;
#[wasm_bindgen(catch, js_name = "send")]
pub fn send_with_f64(to: f64) -> Result<(), JsValue>;
```

A parameter of a named alias expands the same way (`lookup(id: Id)`
with `type Id = string | number` is `lookup(id: impl JsStringLike)` and
`lookup_with_f64(id: f64)`), and a list of it borrows the enum in both
modes (`&[Id]`, see [Unions](#reads-and-writes)). The `js_sys`
primitive-union marker traits (`JsNumberOrStringLike` and the rest) are
not emitted.

## `@throws` JSDoc → typed error

A member's `throws E`, or its future's `future<T, E>`, names what it
fails with ([IR.md §15](IR.md#15-exceptions), [§16](IR.md#16-async)):
an enum of the classes a `@throws` tag names
([LOWERING.md](LOWERING.md#throws-jsdoc)). `upload(file: File):
future<ImageMetadata, ImagesErr>` emits `Result<ImageMetadata,
ImagesError>` instead of `Result<_, JsValue>`, and the IR's doc renders
with its `## Errors` section.

Only a throws enum types an error: one extending `err`, or one of
message arms closed by its own fallback. A member whose `throws`, or
whose future, names any other enum has no binding and is skipped with a
warning (`` no binding for `throws E`, which isn't a throws enum ``).
A member that throws several classes fails with their nearest common
ancestor, and the output imports that class alone.

### `--error-type <path>` — configurable default error

Without `@throws`, a catching binding defaults to `Result<T, JsValue>`.
`--error-type <path>` (library: `GenerateOptions::error_type`) replaces
that default with any Rust type path. wasm-bindgen's `catch` lowers to
`take_last_exception()?`, so the type only has to implement
`From<JsValue>`; a project can route every untyped failure into its own
error enum. Bindings whose `@throws` JSDoc names a specific type still
use that type — the flag is purely about the *default*. For
`upload(file: File): future<unit>`:
```rust
// default
pub async fn upload(this: &Foo, file: &File) -> Result<(), JsValue>;
// with --error-type crate::Error
pub async fn upload(this: &Foo, file: &File) -> Result<(), crate::Error>;
```

The path is emitted verbatim, so it is resolved from the generated
module: use `crate::…` or a fully qualified `::some_crate::…` path.
An unparseable path is a hard error.

`--errors-as-error` is shorthand for `--error-type ::js_sys::Error`,
for environments that prefer the typed `Error` API (`message`,
`name`, `cause`, …) over raw `JsValue`. The trade-off is that
`js_sys::Error: From<JsValue>` is an unchecked cast, so JS code
throwing a non-Error value (`throw "oops"`) yields an `Error` whose
accessors misbehave; if you can't audit your sources for that, stay
with `JsValue` or use an enum with a checked `From<JsValue>`.

### `@throws {X}` on getters

A property of a `.d.ts` lowers to a getter and a setter with no
`throws`: property access in JS does not normally throw, and a `Result`
on every field read would be noise. A getter annotated `@throws {X}` is
the exception. It emits `getter, catch` returning `Result<T, X>`, for
instance and static getters and a [variable](#variables)'s read alike.
A getter the IR states a bare `throws` on (`get plain(): f64 throws;`),
which no `.d.ts` lowers to, catches as `Result<T, JsValue>`.
The annotation is the input's own: a side file's
or an `--attr`'s leaves the getter's IR without a `throws`
([LOWERING.md](LOWERING.md#--annotate-side-files)), so it stays
infallible.

```ts
declare class Body {
  /** @throws {RangeError} when the body was already consumed */
  readonly consumedText: string;
}
```

emits

```rust
#[wasm_bindgen(method, getter, js_name = "consumedText", catch)]
pub fn consumed_text(this: &Body) -> Result<String, RangeError>;
```

A setter catches by the same rule, on a `throws` only the IR states: no
`.d.ts` lowers to one ([LOWERING.md](LOWERING.md#throws-jsdoc)), and
`dom/dom.tw` has those `dom/throws.txt` lists as `Interface.property=`.
One that names its classes (`set href(value: str) throws UrlErr;`)
catches as a bare one does (`set href(value: str) throws;`). It emits
`setter, catch` returning `Result<(), E>`, `E` as a getter's is, for
instance and static setters and a [variable](#variables)'s write alike,
and for every binding of the value it takes (`set_x_with_null`,
`set_x_with_slice`):

```rust
// set href(value: str) throws;
#[wasm_bindgen(method, setter, catch)]
pub fn set_href(this: &URL, val: &str) -> Result<(), JsValue>;
```

A dictionary's factories and builder return no `Result`, and write such
a property through [a private setter that doesn't
catch](#a-setter-that-catches-is-written-through-one-that-doesnt).

### `--error-enum [NAME]` — `@throws` types become one enum

Without the flag, `@throws {TypeError | RangeError}` is the nearest
class both are, `Result<T, Error>`, and
the caller can no longer tell the two apart without `dyn_ref`. The
`js_sys` error classes' `From<JsValue>` are unchecked casts, so no
single `js_sys` type can carry a union faithfully. `--error-enum`
(library: `GenerateOptions::error_enum(name)`; the CLI default name is
`JsException`) instead emits one enum with a variant per error class the
IR's throws enums match ([IR.md §15](IR.md#15-exceptions)), across the output:

```rust
#[derive(Debug, Clone)]
pub enum JsException {
    QuotaError(QuotaError),
    TypeError(TypeError),
    RangeError(RangeError),
    DomException(DomException),
    Error(Error),
    Other(JsValue),
}
```

with `From<JsValue>` (a chain of `dyn_into` checks ending in `Other`),
`From<JsException> for JsValue`, `AsRef<JsValue>`, `Display` and
`std::error::Error`. `Display` is the `message` of an `Error` instance;
for any other throwable it is `String(value)` (`42`, `null`,
`[object Object]`), falling back to `Debug` if that conversion throws
(an object without `toString`). It never panics.

A class a `@throws` names has its own variant, `RangeError` as any other:
the IR's built-in `err` matches it with `TypeError`, so a throws enum
naming either has an arm per class instead (`TypeOrRangeErr`). Every
throws enum falls back to `Error`, so `Error` is a variant wherever a
`@throws` names a type; one naming neither of the two extends `err`,
whose `TypeError` is then a variant too. A class no `@throws` names lands
in its nearest ancestor with a variant: a `RangeError` thrown where only
`TypeError` is named is an `Error`.

Rules:

* Variants are ordered **most derived first**: a class precedes every
  ancestor in its chain (builtin table plus user `extends`), deeper
  chains go first, ties keep source order. A class whose ancestry is
  not visible (an `--external` mapping with no `extends` in the input)
  goes before every builtin-rooted class, since an external error class
  almost certainly extends `Error` and the `Error` arm would otherwise
  swallow it. Declare `extends` on such a class to place it exactly.
* The classes are variants only where a function, a method, a
  constructor, a getter, a setter or a variable's read or write of the
  output fails with an enum that has a class arm of its own, whether or
  not that member binds. An untyped `throws` names no class: with those
  alone the enum is `Other` and nothing else.
* Every binding with a `@throws` type returns `Result<T, JsException>`:
  unions and single types alike. A single type could keep its precise
  `Result<T, TypeError>`, but then a `?`-style caller needs a `From`
  per class; one enum everywhere means one `?`-able type, and the
  variant still identifies the class. The trade-off is that the static
  signature no longer says which classes a given call can throw — the
  rendered `## Errors` doc section still does.
* Bindings without a `@throws` type keep the `--error-type` default
  (or `JsValue`). A project that wants a single error type overall
  wraps both: `enum Error { Js(JsException), … }` with `From<JsException>` and
  `From<JsValue>`, and passes `--error-type crate::Error`.
* A `@throws` name resolves like a type reference from the declaration
  carrying it: `{Fault}` inside `namespace Ns` and `{Ns.Fault}` outside name
  the same class and share one variant. A declared class's variant is
  named by its Rust path, so `{A.Fault | B.Fault}` gives `AFault(a::Fault)`
  and `BFault(b::Fault)`.
* `Other` is reserved for the fallback arm, and an ident already taken
  is numbered in source order, first seen wins: a declared `class Other`
  is `Other2(Other)`, and `{AFault | A.Fault}` gives `AFault(AFault)` and
  `AFault2(a::Fault)`.
* A `@throws` name that is an interface (`interface AiError extends Error
  {}`) has no runtime class to test a thrown value against: its
  `dyn_into` accepts [any object](#shapes-have-no-runtime-class), so its
  arm would swallow every error. It is reported and omitted from the
  enum; its values land in another variant (`Error`, if one is named) or
  `Other`.
* A `@throws` name must be declared in the input, a `js_sys` error
  class (`Error`, `TypeError`, `RangeError`, `SyntaxError`,
  `ReferenceError`, `EvalError`, `UriError`), or mapped with
  `--external`. Anything else is an error diagnostic and is omitted
  from the enum; values of that class land in `Other`.
* The enum is emitted whenever the flag is given, even when no
  `@throws` exists, so downstream code can reference it
  unconditionally. A name that collides with a declared type is an
  error. The default is `JsException` rather than `JsError` because
  `wasm_bindgen::prelude::*` already exports a `JsError`, and a file
  that globs both the bindings and the prelude would find the name
  ambiguous.

### `@throws {never}` — a callable that never throws

A member the IR states no `throws` for, or whose future never rejects,
has a plain binding. `@throws {never}` is the annotation that
lowers to it ([LOWERING.md](LOWERING.md#throws-jsdoc)): `safeOp(x: f64):
str;`, `loaded(): future<Loaded, never>;` and `pureCompute(x: f64):
f64;` emit:
```rust
// Sync methods/functions: no `catch`, no `Result`.
#[wasm_bindgen(method, js_name = "safeOp")]
pub fn safe_op(this: &NeverThrows, x: f64) -> String;

// Async methods/functions: no `Result` wrapper, no `catch`.
#[wasm_bindgen(method)]
pub async fn loaded(this: &NeverThrows) -> Loaded;

#[wasm_bindgen(js_name = "pureCompute")]
pub fn pure_compute(x: f64) -> f64;
```

#### Rules

* **Async callables** (`foo(): future<T, never>`) drop the
  `Result<T, _>` wrapper and the `catch` attribute. The binding becomes
  `pub async fn foo() -> T`; its `foo_promise` form is plain too.
* **Constructors** catch by default (JS `new` can throw); annotated
  `@throws {never}` the binding drops `catch` and returns the type
  bare (`pub fn new(name: &str) -> Foo`). wasm-bindgen accepts a
  non-`catch` constructor; a throw then aborts like any other
  unguarded import.

## Inline wrappers

A constant of a call is no parameter in the IR: `@js(args = (key,
"json")) getJson(key: str)` passes the literal, and a `T!` parameter
admits `null` ([IR.md §7](IR.md#jsargs--),
[LOWERING.md](LOWERING.md#literal-parameters)). No extern signature
states either.

Everything ts-gen emits is an `extern "C"` binding, except where the
extern ABI cannot express the declared type. There, the extern binding
is emitted under a private name and a non-extern `pub fn` of the public
name converts over it. The rule is narrow on purpose: a wrapper is
never emitted for ergonomics, only where no extern signature can carry
the type, and the extern form stays reachable (within the module) under
a `__`-prefixed name (`__<name>`). Five constructs qualify today:

* **`null` arms.** The extern ABI has no type that only admits `null`,
  so `f(x: T | null)`'s `f_with_null()` binds `__f_with_null(x:
  &JsValue)` and passes `&JsValue::NULL` (see [Writes](#writes)).
* **`undefined` arguments.** A template's `undefined` is a value no
  caller gives, so `@js(args = (a, undefined, c)) f(a: A, c: A)` binds
  `__f(a: &A, arg1: &JsValue, c: &A)`, and `f(a, c)` passes
  `&JsValue::UNDEFINED` between them.
* **Overloads keyed by a string literal**, below.
* **Literal fields of a dictionary argument**, after it.
* **Structs**, which cross by value: [Structs](#structs).

A wrapper stands in an `impl` of its type, where `wasm-bindgen` declares
the import it calls: over the type's parameters for a method or a
constructor, and for a static on the type's defaults (`impl Foo`, the
wrapper declaring each parameter it names), but for one returning the
type itself, which is declared on that result: `static of<T>(…): Foo<T>`
in `impl<T> Foo<T>`, and `static text<U>(…): Foo<Str, U>` in `impl<U>
Foo<JsString, U>`.

**Overloads distinguished only by a string literal.** Rust has no
literal types, so `get(key, type: "json")` and `get(key, type:
"arrayBuffer")` both lower to `(key: &str, type: &str)` and used to
collapse into one binding with the first overload's return type. The
extern ABI cannot carry the literal; the wrapper can:

```ts
interface KVNamespace {
  get(key: string): Promise<string | null>;
  get(key: string, type: "text"): Promise<string | null>;
  get(key: string, type: "json"): Promise<any>;
  get(key: string, type: "arrayBuffer"): Promise<ArrayBuffer | null>;
  get(key: string[], type: "text"): Promise<Map<string, string | null>>;
  get(key: string[], type: "json"): Promise<Map<string, any>>;
}
```

```rust
extern "C" {
    pub async fn get(this: &KvNamespace, key: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_text(this: &KvNamespace, key: &str, arg1: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_json(this: &KvNamespace, key: &str, arg1: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_array_buffer(this: &KvNamespace, key: &str, arg1: &str) -> Result<Option<ArrayBuffer>, JsValue>;
    // …
}
impl KvNamespace {
    pub async fn get_text(&self, key: &str) -> Result<Option<String>, JsValue> {
        self.__get_text(key, "text").await
    }
    pub async fn get_json(&self, key: &str) -> Result<JsValue, JsValue> { /* "json" */ }
    pub async fn get_array_buffer(&self, key: &str) -> Result<Option<ArrayBuffer>, JsValue> { /* … */ }
    pub async fn get_text_with_slice(&self, key: &[String]) -> Result<Map<JsString, JsNullable<JsString>>, JsValue> { /* … */ }
    pub async fn get_json_with_slice(&self, key: &[String]) -> Result<Map<JsString, JsValue>, JsValue> { /* … */ }
}
```

* A **cohort** is the set of an overload set's bindings that each
  pass a string literal of their own, as the IR states them: one
  overload per literal (`@js(args = (_, "json")) get(key)`). One
  overload's literal union is the IR's enum, one parameter of it
  (`CompressionStream::new(format: CompressionStreamFormat)`), a
  number literal union a C-style one (`f(v: 0 | 1)` takes
  `enum Fv { _0 = 0, _1 = 1 }`),
  and it stays whole beside another overload's lone literal:
  `SubtleCrypto`'s `exportKey(format: "jwk", …)` beside
  `exportKey(format: "raw" | "pkcs8" | "spki", …)` is
  `export_key_jwk(key)` and
  `export_key(format: SubtleCryptoFormat, key)`. A union holding a
  plain `string` arm (`open(o: "a" | "b" | string)`), an open set of
  literals, is one parameter of its enum too, which the binding borrows
  (`open(o: &OpenO)`).
* A **lone literal** is the cohort of one: the IR's enum of the one
  literal (`getAll(name: SetCookie)`, [LOWERING.md](LOWERING.md#literal-parameters)),
  whose arm is a constant the binding passes, named for it. One an alias
  names is the same: `request(type?: WakeLockType)` with `type
  WakeLockType = "screen"` binds `request()` and `request_screen()`.
  Where the program [holds the enum](#reads-and-writes), it is taken
  whole too, as any other enum is.

  ```ts
  interface Headers { getAll(name: "Set-Cookie"): string[] }
  interface File {
    seek(whence: "start", offset?: number): void;
    close(how?: "now"): void;
  }
  interface BrowserRun {
    quickAction(action: "pdf", options: PdfOptions): Response;
    quickAction(action: "screenshot", options: ScreenshotOptions): Response;
  }
  ```

  ```rust
  extern "C" {
      #[wasm_bindgen(method, catch, js_name = "getAll")]
      fn __get_all_set_cookie(this: &Headers, name: &str) -> Result<Vec<String>, JsValue>;
      pub fn close(this: &File) -> Result<(), JsValue>;
      // …
  }
  impl Headers {
      pub fn get_all_set_cookie(&self) -> Result<Vec<String>, JsValue> {
          self.__get_all_set_cookie("Set-Cookie")
      }
  }
  impl File {
      pub fn seek_start(&self) -> Result<(), JsValue> { /* "start" */ }
      pub fn seek_start_with_offset(&self, offset: f64) -> Result<(), JsValue> { /* "start" */ }
      pub fn close_now(&self) -> Result<(), JsValue> { /* "now" */ }
  }
  impl BrowserRun {
      pub fn quick_action_pdf(&self, options: &PdfOptions) -> Result<Response, JsValue> { /* "pdf" */ }
      pub fn quick_action_screenshot(&self, options: &ScreenshotOptions) -> Result<Response, JsValue> { /* … */ }
  }
  ```

  The literal names each binding that passes it, as a cohort's arm is
  named, also where every binding of the callable passes it
  (`get_all_set_cookie()`, and `seek_start()` beside
  `seek_start_with_offset(offset)`), so another literal only adds a
  binding. It tells its own apart from the callable's other bindings:
  beside the call that omits it (`close()` and
  `close_now()`), a `null` or a value in its place (`reset_hard()` and
  `reset_with_null()`, `write_eof()` and `write(data)`), another
  literal's overload (`quick_action_pdf(options)`), or another overload's
  `string` (`get_a()` and `get(name)`, a binding of its own with its own
  return type). The `_with_` suffix follows the literal only as the
  remaining parameters earn it among the bindings passing that literal:
  `importKey(format: "jwk", …)` over several algorithm types is
  `import_key_jwk` and `import_key_jwk_with_rsa_hashed_import_params`,
  whatever the other formats' overload takes. The other expansions are
  named among themselves, as they are beside any cohort, so the bare
  name is theirs even where the literal's overload is declared first:
  `import_key(format, …)` is the overload taking the other formats' enum. A `string` in
  the literal's own union (`"a" | string`) makes it an open set of
  literals, taken whole, and no constant. Its extern is named after it (`__get_all_set_cookie`,
  `__close_now`). Constructors, statics and free functions follow, a
  `buffer` result still reads as its bytes beside its `_js_buffer`
  handle (see [Buffers](#buffers)), and an open generic class's
  constructor keeps its `_typed` twin (`LoneClass::<T>::new_only_typed()`).
* Literal unions repeated across overloads (`tag(m: "a" | "b")` beside
  `tag(m: "b" | "c")`) are an enum each, as the IR has one each: `tag(m:
  AOrB)` and `tag_with_b_or_c(m: BOrC)`. A merged
  declaration's copy of an overload is the one overload.
* Each wrapper is named `<base>_<literal>` in snake case, followed by
  the `_with_` suffix the remaining parameters earn among the plain
  expansions and the other cohorts' remaining parameters (`get_json`,
  `get_json_with_slice`). An arm left with no
  parameter to name earns none, since the literal already sets it apart:
  `describe(format: "jwk")` beside `describe(format: "raw")` gives
  `describe_jwk()` and `describe_raw()`. Every arm of several is named
  explicitly; none takes the bare base name, which stays with the
  literal-free overload (`get(key)`) when there is one.
  A literal that isn't an identifier is named by its words
  (`accept(type: "text/plain")` is `accept_text_plain()`). One without
  any is its symbols spelled out (`accept(type: "*")` is `accept_star()`),
  or `empty`.
* Each arm has an extern binding of its own, named after it behind a
  `__` prefix (`__describe_jwk`, `__describe_raw`, `__get_json`), as the
  IR has an overload for each. Its literal's position is named by its
  index (`arg1: &str`), since the IR names no parameter there.
* The `_promise` form follows per arm (`get_json_promise`) over its own
  extern (`__get_json_promise`), and so, under
  `--experimental-generic-mono`, does the `_js_string` return variant
  (`describe_raw_js_string` over `__describe_raw_js_string`). The prefix,
  rather than a suffix, keeps a private binding from reading as one of
  these public variants.
* A plain `null` arm beside the enum keeps `_with_null` (see
  [Writes](#writes)): `mode(m: "x" | "y" | null)` gives `mode(m:
  ModeM)` and `mode_with_null()`.
* A generic receiver (`KVStore<Key>`) gives `impl<Key: JsGeneric>
  KvStore<Key>`; the method's own type parameters stay on the wrapper
  fn. A static's wrappers go where wasm-bindgen puts the static: one
  returning its own type hoists those type arguments
  (`impl<T> Boxed<T>`), a bare one binds the type's defaults (`impl
  Boxed`). A wrapper repeats its extern's `where` clause, since it calls the
  extern under the same bounds: the ABI traits a generic import states
  under `--experimental-generic-mono` (`Key: IntoWasmAbi`), and an
  awaited carrier's (`Option<ExpectedValue>: FromWasmAbi` on
  `get_json`).
* A `null` arm beside the enum (`pick(mode: "a" | "b", x: T | null)`)
  is named `_with_null` as a lone `null` arm is. Its wrapper drops the
  `null` parameter and passes `&JsValue::NULL`, over a
  `__pick_with_null` extern taking `&JsValue` there; a type parameter
  only that position named is dropped from both:

  ```rust
  extern "C" {
      pub fn pick(this: &Picker, mode: PickerMode, x: &ArrayBuffer) -> Result<(), JsValue>;
      fn __pick_with_null(this: &Picker, mode: PickerMode, x: &JsValue) -> Result<(), JsValue>;
  }
  impl Picker {
      pub fn pick_with_null(&self, mode: PickerMode) -> Result<(), JsValue> {
          self.__pick_with_null(mode, &JsValue::NULL)
      }
  }
  ```
* Doc comments move to the wrappers; the extern binding is not `pub`.
* Setters are exempt: `set_disposition("inline")` takes the value.

**A literal a dictionary argument's type fixes.** `get(key, options:
GetOptions<"json">)` and its `"arrayBuffer"` sibling take the same
dictionary, whose `type: Type` field can hold only the literal. The IR
states the literal as a constant the call fills (IR.md §7), so each
overload is a binding of its own, named by the literal and then by the
parameters it keeps, whose wrapper sets the field on a copy of the
caller's options:

```ts
interface GetOptions<Type> { type: Type; cacheTtl?: number }
interface KVNamespace {
  get(key: string, options?: GetOptions<"text">): Promise<string | null>;
  get<T>(key: string, options?: GetOptions<"json">): Promise<T | null>;
  get(key: string, options?: GetOptions<"arrayBuffer">): Promise<ArrayBuffer | null>;
}
```

```rust
extern "C" {
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_array_buffer_with_options(this: &KvNamespace, key: &str, options: &GetOptions) -> Result<Option<ArrayBuffer>, JsValue>;
}
impl KvNamespace {
    pub async fn get_array_buffer_with_options(&self, key: &str, options: &GetOptions) -> Result<Option<ArrayBuffer>, JsValue> {
        let options: Object = Object::assign(&Object::new(), options.unchecked_ref());
        let _ = Reflect::set_str(&options, &"type".into(), &"arrayBuffer".into());
        self.__get_array_buffer_with_options(key, options.unchecked_ref()).await
    }
}
```

* The field is optional on the dictionary and its type argument is left
  open, so every arm takes `&GetOptions` and `GetOptions::new()` builds
  it without the literal. A value the caller sets is overridden, and the
  caller's object is not written.
* A single overload fills the same way under its plain name.
* A field the declaration types by a literal (`mode: "byob"`) is set
  by the dictionary's own factories too ([literal-type discriminator
  collapse](#literal-type-discriminator-collapse)).
* A dictionary whose every field is such a constant, declared literals
  included, leaves the caller nothing to set: its parameter is dropped
  and the wrapper makes the object. Where that collides with the
  overload omitting it, the literal names it.

```ts
getReader(): ReadableStreamDefaultReader;
getReader(options: { mode: "byob" }): ReadableStreamBYOBReader;
```

```rs
pub fn get_reader(this: &ReadableStream) -> Result<ReadableStreamDefaultReader, JsValue>;
impl ReadableStream {
    pub fn get_reader_byob(&self) -> Result<ReadableStreamByobReader, JsValue> {
        let options = Object::new();
        let _ = Reflect::set_str(&options, &"mode".into(), &"byob".into());
        self.__get_reader_byob(options.unchecked_ref())
    }
}
```

## Structs

A `struct` of the IR is a plain object that crosses by value: a copy of
its fields, with no identity ([IR.md §4](IR.md#structs)). A dictionary
tagged `@tw-struct` lowers to one ([LOWERING.md](LOWERING.md#structs)).
It is a Rust struct of public fields, and every binding that names it is
an [inline wrapper](#inline-wrappers) that converts it.

```ts
/** A point. @tw-struct */
interface Point { x: number; y: number; label?: string; }
/** @tw-struct */
interface Segment { from: Point; to: Point; tags: string[]; "line-width"?: number | null; }
declare class Canvas {
  draw(p: Point): Point;
  path(): Point[];
  segment(s?: Segment): Segment | undefined;
  measure(): Promise<Segment>;
}
```

```
struct Point { x: f64; y: f64; label: str?; }
struct Segment { from: Point; to: Point; tags: arr<str>; "line-width": f64?; }
```

```rust
/// A point.
#[derive(Clone, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub label: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Segment {
    pub from: Point,
    pub to: Point,
    pub tags: Vec<String>,
    pub line_width: Option<f64>,
}
```

* **A field is typed as a getter of its type reads**: the owned type of
  a result, so `str` is a `String`, `arr<T>` a `Vec<T>`, a class its
  handle, `T?` and `T!` an `Option<T>`, and `T?!` the carrier of
  [`--strict-nullable`](#--strict-nullable). A field of a struct is that
  struct, and of `arr<S>` a `Vec<S>`.
* **A field is named as a property's getter is**
  ([Naming conversion](#naming-conversion)): `"line-width"` is
  `line_width`, `fooBar` is `foo_bar`, `type` is `type_`. Two fields of
  one Rust name are numbered in the order declared (`a_b`, `a_b_2`). The
  property is the IR's name whatever Rust calls the field.
* **It derives `Clone` and `Debug`**, which every field's type does. A
  payload enum is no `PartialEq`, so no struct is.
* **Its docs, `@deprecated` and features are its own**, and each field
  keeps its doc and its `#[deprecated]`. A struct is whole only with
  every field, so it is gated on its fields' [features](#features) with
  its own, as everything that names it is.

**The object.** Beside the struct stands the type of its JS object,
`__<Name>`, hidden from the docs, with a private structural getter and
setter of each field under its JS name. The struct is named among the
types of its module ([Naming conversion](#naming-conversion)), and
numbered as one of them (`Url`, beside a class `URL` that is `Url2`),
and no type cases to a name led by `__`, so the object's type, named
after the struct's Rust name, is no other's. Two hidden functions of
the struct convert, and are all a wrapper calls:

```rust
#[wasm_bindgen]
extern "C" {
    #[doc(hidden)]
    #[wasm_bindgen(extends = Object, is_type_of = JsValue::is_object)]
    pub type __Point;
    #[wasm_bindgen(method, getter, js_name = "x")]
    fn get_x(this: &__Point) -> f64;
    #[wasm_bindgen(method, setter, js_name = "x")]
    fn set_x(this: &__Point, val: f64);
    // …
    #[wasm_bindgen(method, getter, js_name = "label")]
    fn get_label(this: &__Point) -> Option<String>;
    #[wasm_bindgen(method, setter, js_name = "label")]
    fn set_label(this: &__Point, val: &str);
}
impl Point {
    #[doc(hidden)]
    pub fn __to_js(&self) -> __Point {
        let js: __Point = JsCast::unchecked_into(Object::new());
        js.set_x(self.x);
        js.set_y(self.y);
        if let Some(v) = &self.label {
            js.set_label(v);
        }
        js
    }
    #[doc(hidden)]
    pub fn __from_js(js: &__Point) -> Point {
        Point { x: js.get_x(), y: js.get_y(), label: js.get_label() }
    }
}
```

* **Rust → JS** makes a new plain object and sets each field in the
  order declared. The empty of a field is written as its type states it:

  | Field  | Rust                           | Written                                    |
  | ------ | ------------------------------ | ------------------------------------------ |
  | `T`    | `T`                            | the value                                  |
  | `T?`   | `None`                         | no property                                |
  | `T!`   | `None`                         | `null`                                     |
  | `T?!`  | no value / `Null`              | no property / `null`                       |
  | `Any`  | `JsValue::UNDEFINED`           | no property                                |

  A `null` is written through a second setter of the property, which
  takes any value (`null_<field>(&JsValue::NULL)`).
* **JS → Rust** reads each field once, in the order declared, as a
  getter of its type does: a `T?` and a `T!` read `null` and `undefined`
  alike as `None`, and nothing is validated. A property the struct
  doesn't declare isn't read.
* **A field of a struct converts with it**: `js.set_from(&Point::__to_js(&self.from))`
  and `from: Point::__from_js(&js.get_from())`, a list element by
  element.
* A setter takes a field as a parameter of its type is given: a `&str`,
  a slice, a scalar and a string or numeric enum by value, which is a
  copy of the field's (`js.set_cap(self.cap)`), any other type by
  reference.
* The object's type and the conversions are `pub` and `#[doc(hidden)]`,
  so a binding of another module, or of a crate that `--external` maps
  the struct to, names them. Neither is API: there is no `From` between
  a struct and a `JsValue`.

**A binding that names a struct** imports over the object's type under
`__<name>`, and its `pub fn` takes and returns the Rust struct. A
parameter is taken by reference, as a handle is, and a result is owned:

```rust
extern "C" {
    #[wasm_bindgen(method, catch, js_name = "draw")]
    fn __draw(this: &Canvas, p: &__Point) -> Result<__Point, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "path")]
    fn __path(this: &Canvas) -> Result<Vec<__Point>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "segment")]
    fn __segment(this: &Canvas) -> Result<Option<__Segment>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "segment")]
    fn __segment_with_s(this: &Canvas, s: &__Segment) -> Result<Option<__Segment>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "measure")]
    async fn __measure(this: &Canvas) -> Result<__Segment, JsValue>;
}
impl Canvas {
    pub fn draw(&self, p: &Point) -> Result<Point, JsValue> {
        self.__draw(&Point::__to_js(p)).map(|v| Point::__from_js(&v))
    }
    pub fn path(&self) -> Result<Vec<Point>, JsValue> {
        self.__path().map(|v| v.iter().map(Point::__from_js).collect())
    }
    pub fn segment(&self) -> Result<Option<Segment>, JsValue> {
        self.__segment().map(|v| v.map(|v| Segment::__from_js(&v)))
    }
    pub fn segment_with_s(&self, s: &Segment) -> Result<Option<Segment>, JsValue> {
        self.__segment_with_s(&Segment::__to_js(s))
            .map(|v| v.map(|v| Segment::__from_js(&v)))
    }
    pub async fn measure(&self) -> Result<Segment, JsValue> {
        self.__measure().await.map(|v| Segment::__from_js(&v))
    }
}
```

A wrapper converts a struct in these positions, of a method, a
constructor, a static, a getter, a setter, a free function and a
variable alike, and through an alias (`type P = Point` is `pub type P =
Point`). The result is the value read: the `Ok` of a binding that
throws.

| IR                         | Parameter                        | Result                                      |
| -------------------------- | -------------------------------- | ------------------------------------------- |
| `S`                        | `&S`                             | `S`                                         |
| `S?`                       | `Option<&S>`                     | `Option<S>`                                 |
| `S!`                       | `&S`, and `_with_null()`         | `Option<S>`                                 |
| `S?!`                      | `Option<&S>`, and `_with_null()` | the carrier of `T?!`, of `S`                |
| `arr<S>`                   | `&[S]`                           | `Vec<S>`                                    |
| `arr<S>?`                  | `Option<&[S]>`                   | `Option<Vec<S>>`                            |
| `arr<S>!`                  | `&[S]`, and `_with_null()`       | `Option<Vec<S>>`                            |
| `...rest: arr<S>`          | `&[S]`                           |                                             |
| `future<S>`, of either     |                                  | `async fn` → `Result<S, _>`                 |
| a field of another struct  | the field's type                 | the field's type                            |

* **A binding that throws** is its one catching import
  ([A callable that throws returns a
  `Result`](#a-callable-that-throws-returns-a-result)), and its wrapper
  converts the `Ok` of what that returns, as `draw` does above: the
  `Err` is the import's, whatever the IR, `--error-type` or
  `--error-enum` makes it. One the IR states no `throws` for reads the
  value itself: `let v = self.__draw(&Point::__to_js(p));
  Point::__from_js(&v)`, returning a `Point`. A getter, a setter and a
  variable catch by the same rule.
* **A promise of a struct is only awaited.** The promise resolves to the
  object, so there is no `_promise` form beside the `async fn`
  ([`Promise<T>` returns](#promiset-returns-become-async-fn)), and
  under `--promise-returns promise` the binding is skipped.
* **A rest of structs** is an array of them: `&[JsValue]` on the
  released ABI, each object upcast, and `&[__S]` under mono.
* A dictionary's factory and builder take a struct through the wrapper
  of its setter (`Opts::new(p: &Point)`).
* A [keyed member](#keyed-members) that names a struct keeps the plain
  name alone: a `_typed` twin wraps an import, and this one is a
  wrapper already. A [type interface](#type-interfaces)'s property that
  is a struct has no marker, being no handle.

Anywhere else a struct has no binding: no wrapper stands where the value
would be converted, and the object's type is no API to hand out. The
binding is skipped with a warning (``no binding for the struct `Point`
where no wrapper converts it``):

* a parameter or the result of a **function type** (`each(cb:
  fn(Point))`);
* a **type argument** of a class or an interface: `Map<Str, Point>`,
  `Box<Point>`, and so the `future<S>` of a parameter or of a getter,
  which is a `Promise<S>` there;
* an element of a **tuple**, and of a list that isn't of the struct
  itself: `arr<S?>`, `arr<arr<S>>`.

A **struct with such a field has no binding** itself (``no binding for
the struct `Point` where no wrapper converts it, of its field `on` ``),
and nor has what names it. So a struct that reaches itself through a
type argument, the one way the IR allows, has none: `struct Linked {
rest: Map<Str, Linked>; }`.

An **enum with an arm of a struct** is any value where it is named
(`&JsValue`, `JsValue`), as with any arm no binding states
([Unions](#unions)), without a warning. A member the language exports
has no binding in Rust, whatever it names.

## `@tw-abi` JSDoc → Rust scalar

A scalar of the IR (`u16`, `u32`, `i64`, …,
[IR.md §10](IR.md#10-primitives-and-validation)), which the producer
writes for a `@tw-abi` tag ([LOWERING.md](LOWERING.md#tw-abi-jsdoc)), is
the Rust scalar; wasm-bindgen converts the JS number at the boundary:

```rust
pub fn status(this: &Response) -> u16;
pub fn with_status(this: &Response, status: u16) -> Result<u32, JsValue>;
pub async fn count(this: &Response) -> Result<u32, JsValue>;
```

* A property's scalar is its getter's, its setter's and its builder
  method's alike.
* The scalar is the leaf under an empty (`u16?` reads as `Option<u16>`),
  of a list (`arr<u8>` is `Vec<u8>` / `&[u8]`) and of a future
  (`Promise<u32>`, `Promise<Option<u32>>`).
* A generic handle's argument must be a JS type, so inside one the
  tagged leaf keeps the JS number it narrows: `Number`, or `BigInt` for
  `u64`/`i64`. A `Promise<number>` getter or argument is
  `Promise<Number>`, `number[][]` is `Vec<Array<Number>>` and
  `(number | null)[]` is `Vec<JsNullable<Number>>`; the tag still
  applies where the leaf reaches a Rust position.
* `u64`/`i64` cross as a JS `BigInt`. `u53`/`i53`, the integers a JS
  number holds exactly, read as `wasm_bindgen::SafeInteger<u64>` /
  `SafeInteger<i64>`, which crosses as a number; `f16` stays `f64`,
  since Rust has no stable `f16`.

## Unions

A union is an `enum` declaration in the IR, which the producer names and
declares once for the uses that share it
([IR.md §8](IR.md#8-enums), [LOWERING.md](LOWERING.md#unions)). Rust
declares one enum for each IR enum, under the IR's name and where the IR
declares it, a namespace's in its `pub mod`. It names, merges and drops
none of its own: two IR enums of the same arms are two Rust enums. One
with [a single variant](#one-variant) is declared as that variant's
type.
`null` and `undefined` are no arms but the empties of a use
([Optional and nullable types](#optional-and-nullable-types)).

An enum whose arms are all string literals, or all integers that fit 32
bits, a carrier enum's values or integer literals alone, is a [string or
numeric enum](#string-and-numeric-enums). Any
other holds a payload, or [a literal that is no
string](#a-literal-that-is-no-string), and is a wasm-bindgen
[dynamic union](https://rustwasm.github.io/wasm-bindgen/reference/types/enums.html#dynamic-unions),
which tries its variants in order as a value is read, but for one with
an arm [no binding states](#enums-rust-declares-no-type-for), which is
`JsValue`:

```ts
type TimeZoneLike = ZonedDateTime | string;
interface Options {
  timeZone?: TimeZoneLike;
  to: string | string[];
}
declare function compare(one: TimeZoneLike, two: TimeZoneLike): number;
declare function zones(all: TimeZoneLike[]): TimeZoneLike[];
```

```
enum TimeZoneLike { ZonedDateTime(ZonedDateTime); Str(str); }
enum OptionsTo { Str(str); StrArray(arr<str>); }
interface Options {
  get timeZone(): TimeZoneLike?;
  set timeZone(value: TimeZoneLike);
  get to(): OptionsTo;
  set to(value: OptionsTo);
}
compare(one: TimeZoneLike, two: TimeZoneLike): f64 throws;
zones(all: arr<TimeZoneLike>): arr<TimeZoneLike> throws;
```

```rust
#[wasm_bindgen(private)]
#[derive(Clone, Debug)]
pub enum TimeZoneLike {
    ZonedDateTime(ZonedDateTime),
    String(String),
}
impl From<ZonedDateTime> for TimeZoneLike { /* … */ }
impl From<&ZonedDateTime> for TimeZoneLike { /* a clone of the handle */ }
impl From<&str> for TimeZoneLike { /* … */ }
// … and `String`, `&String`, `JsString`, `&JsString`

#[wasm_bindgen(private)]
#[derive(Clone, Debug)]
pub enum OptionsTo {
    String(String),
    VecOfString(Vec<String>),
}

extern "C" {
    pub fn time_zone(this: &Options) -> Option<TimeZoneLike>;
    pub fn set_time_zone(this: &Options, val: &TimeZoneLike);
    pub fn set_time_zone_with_zoned_date_time(this: &Options, val: &ZonedDateTime);
    pub fn set_time_zone_with_str(this: &Options, val: &str);
    pub fn to(this: &Options) -> OptionsTo;
    pub fn set_to(this: &Options, val: &OptionsTo);
    pub fn set_to_with_str(this: &Options, val: &str);
    pub fn set_to_with_slice(this: &Options, val: &[String]);
    pub fn compare(one: &TimeZoneLike, two: &TimeZoneLike) -> Result<f64, JsValue>;
    pub fn compare_with_str_and_time_zone_like(one: &str, two: &TimeZoneLike) -> Result<f64, JsValue>;
    pub fn compare_with_zoned_date_time_and_str(one: &ZonedDateTime, two: &str) -> Result<f64, JsValue>;
    pub fn compare_with_str_and_str(one: &str, two: &str) -> Result<f64, JsValue>;
    // … and the rest of the nine, each `&TimeZoneLike` beside the arms
    pub fn zones(all: &[TimeZoneLike]) -> Result<Vec<TimeZoneLike>, JsValue>;
}
```

`compare_with_zoned_date_time_and_str(&zoned, "UTC")` passes each
argument as itself, `zones(&[(&zoned).into(), "UTC".into()])` converts
each element, and a read is written back as it is:
`options.set_time_zone(&zone)`.

### Variants

A variant is an arm a read can tell from the others, in the IR's order.

* A literal arm is a unit variant whose discriminant is the literal
  (`Auto = "auto"`, `_0 = 0`), which wasm-bindgen routes as that
  value. It is named for its value, a string's by the name the IR
  gives an arm of it, cased as [an arm is](#naming-conversion)
  (`"BGRA"` is `Bgra`), and a number's after `_`, with `Neg` for its
  sign and `_` for its point (`_200`, `_Neg1`, `_0_5`): two of one name
  are numbered (`"ab"` and `"AB"` are `Ab` and `Ab2`), a literal
  without a word is its symbols spelled out (`"*"` is `Star`), and the
  empty string is `Empty`. A string enum's variant of the same literal
  has the same name.
* Any other arm is a tuple variant of what a read of the arm's type
  gives, named for that Rust type:

  | IR arm                 | Payload                          | Variant                    |
  | ---------------------- | -------------------------------- | -------------------------- |
  | `str`                  | `String`                         | `String(String)`           |
  | `f64`                  | `f64`                            | `F64(f64)`                 |
  | `bigint`               | `BigInt`                         | `BigInt(BigInt)`           |
  | `bool`                 | `bool`                           | `Bool(bool)`               |
  | `Symbol`               | `Symbol`                         | `Symbol(Symbol)`           |
  | `Foo` (named)          | `Foo`                            | `Foo(Foo)`                 |
  | `Level`, a numeric enum | `Level`                         | `Level(Level)`             |
  | `ArrayBufferView`      | `Uint8Array`                     | `Uint8Array(Uint8Array)`   |
  | `buffer`               | its two classes                  | `ArrayBuffer(ArrayBuffer)`, `Uint8Array(Uint8Array)` |
  | `arr<Foo>`             | `Vec<Foo>`                       | `VecOfFoo(Vec<Foo>)`       |
  | `arr<Any>`             | `Vec<JsValue>`                   | `VecOfJsValue(Vec<JsValue>)` |
  | `i16[]`                | `Vec<i16>`                       | `Int16Array(Vec<i16>)`     |
  | `u53`                  | `SafeInteger<u64>`               | `SafeU64(SafeInteger<u64>)` |
  | `(str, f64)`           | `ArrayTuple<(JsString, Number)>` | `Tuple(ArrayTuple<…>)`     |
  | `Record<f64>`          | `Object<Number>`                 | `Record(Object<Number>)`   |
  | `Any`                  | `JsValue`                        | `JsValue(JsValue)`         |

  `ArrayBufferView` is the typed-array family and `DataView`, which no
  one Rust type is: a read is the `Uint8Array`, the most useful of them,
  which `JsCast::dyn_into` re-casts.
* Arms of one Rust payload are one variant, the first (`str` and
  `Str`).
* A [shape](#shapes-have-no-runtime-class) or `Object` arm (`object`,
  `Record<K, V>`, an inline object type) accepts any object, so it
  would take the values of every arm after it, and goes after the
  others. One such arm keeps its type and makes the enum
  `#[wasm_bindgen(fallback)]`, which wasm-bindgen recommends for an arm
  with no runtime witness: whatever the earlier arms don't take lands
  there. Two or more can't be told apart, so they share one
  `Object(Object)` variant, with a warning.
* An [interface with a test](#an-interface-with-a-test) is told from
  the other arms by it, so it is a variant in its place, and several are
  a variant each: `enum Outcome { Sent(Sent); Lost(Lost); }` over
  interfaces told by `status` is `Sent(Sent)` and `Lost(Lost)`, where
  two shapes would be the one `Object`. Each is checked, as a class's
  arm is, so the enum is no `fallback` for them, and a value no arm
  takes, such as an object of another `status`, fails the read as it
  does in the IR ([IR.md §8](IR.md#8-enums)). Beside a shape, the shape
  is the last arm and takes the rest: over `interface R2Object`,
  `enum R2BucketGetResult { R2ObjectBody(R2ObjectBody);
  R2Object(R2Object); }` reads an object with a `body` and a `bodyUsed`
  as `R2ObjectBody` and any other as `R2Object`.
* An arm with a test of its own ([IR.md §8](IR.md#8-enums)), which
  tells it from a later arm by the kind of a property, is a variant
  with that test as its `is_type_of`, in its place. The test is written
  as [a type's is](#an-interface-with-a-test), with each class and
  interface it names resolved, so `Listed[content: arr]` is each
  alternative of `Listed`'s test with the property, which differ in
  their `role` alone and are the one object type:

  ```
  @js(instance = [role = "user"] | [role = "system"])
  interface Listed { … }
  enum Message {
    @js(instance = Listed[content: arr]) Listed(Listed);
    Easy(Easy);
  }
  ```

  ```rust
  #[wasm_bindgen(private)]
  #[derive(Clone, Debug)]
  pub enum Message {
      #[wasm_bindgen(is_type_of = { role: "user" | "system", content: any[] })]
      Listed(Listed),
      Easy(Easy),
  }
  ```

  * A value that passes the test is the variant, read as its payload
    unchecked: the type's own test isn't run as well, and stays what a
    cast to the type checks (`has_type::<Listed>()` is by `role`
    alone). Any other variant is read by its type's test, as before.
  * The arm is no [shape](#shapes-have-no-runtime-class) whatever its
    type is: it is told by its test, in its place, and an untested
    shape beside it is still the last arm and the enum's `fallback`.
  * Only an arm that holds a class or an interface has one, as its
    payload is cast: `@js(instance = [length: f64]) Text(str)` is read
    as any string.
  * A class in a variant's test is named from the module of its enum,
    as one in a type's test is from the type's: a module's enum names
    its module's class `Shape`, and the globals' enum `shapes::Shape`.
  * A test that can't be written [isn't stated](#an-interface-with-a-test),
    as a type's isn't. The variant is then read by its type's test, as
    before, and may take the later arm's values.
  * A test no value passes is `is_type_of = |_| false`, as a type's
    is: the variant is never read, and the arms after it take what
    they take. It is warned of (`` `Outcome`: its arm `Lost` is never
    read, as its test `[kind = "a", kind = "c"]` passes no value ``).
  * Arms of one Rust payload are one variant, with the test they all
    have: where one of them has another test, or none, the variant has
    none, as it would lose that arm's values.
  * A test that isn't stated, for any of those reasons, is warned of,
    as the IR's test is what told the arm from a later one and the
    producer no longer warns of the two: the enum, the arm, the test
    and the reason (`` `Message`: its arm `Text` is read by its type's
    test, not by `[length: f64]`, as it holds no class or interface ``),
    or the enum and the payload its arms share.
  * An arm of an enum that is an arm keeps its test among the enum's
    variants.
  * What is written isn't tested: `From` and the `_with_<arm>`
    bindings of a parameter take each arm's type as they did.
* An arm that reads as `JsValue` takes anything, so it is one variant,
  last, and so does an arm of a type no crate declares, which is
  `JsValue` under its name. The shape arm before it keeps its
  `is_object` check and isn't the fallback.
* An arm that is an enum with a payload is that enum's variants, in its
  place, each once. JS tests such an arm as its own arms among the
  others ([IR.md §8](IR.md#flattened-payload-enums)), and a variant
  holding the inner enum would take everything its shape arm does:
  over `enum ZonedLike { Zoned(Zoned); ZonedFields(ZonedFields);
  Str(str); }` and `enum DayLike { Day(Day); Zoned(Zoned);
  DayFields(DayFields); Str(str); }`, `enum UntilKind {
  ZonedLike(ZonedLike); DayLike(DayLike); }` is `Zoned(Zoned)`,
  `String(String)`, `Day(Day)` and `Object(Object)`, so a `Day` reads as
  `Day`. A string or numeric enum that is an arm stays its own variant
  (`Mode(Mode)`).
* An arm that holds the enum itself holds `JsValue` there: `enum Tree {
  Leaf(str); Branch(arr<Tree>); }` has `VecOfTree(Vec<JsValue>)`.

```
enum PickResult { RoundingOptions(RoundingOptions); Ticket(Ticket); }
enum PickAnyResult { RoundingOptions(RoundingOptions); Init(Init); Ticket(Ticket); }
enum R2BucketHeadResult { R2ObjectBody(R2ObjectBody); R2Object(R2Object); Str(str); }
```

```rust
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum PickResult {
    Ticket(Ticket),
    RoundingOptions(RoundingOptions),
}
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum PickAnyResult {
    Ticket(Ticket),
    Object(Object),
}
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum R2BucketHeadResult {
    R2ObjectBody(R2ObjectBody),
    String(String),
    R2Object(R2Object),
}
```

```text
`RoundingOptions`, `Init` in one enum can't be told apart at runtime; they share one `Object` arm of `PickAnyResult`
```

An enum with a payload holds a `String` or a JS handle, so it derives
`Clone, Debug`, where a [string or numeric enum](#string-and-numeric-enums)
is a plain value deriving `Debug, Clone, Copy, PartialEq, Eq`.

#### One variant

An enum whose arms all make the one variant has nothing for a read to
tell apart, so it is that variant's type: Rust declares it as an alias,
and a use of it is a use of the type, in every position. It is so for
an enum of shapes alone, which is `Object`, for arms of one Rust
payload, and for one that holds only itself, which is `JsValue`. It has
no `From` impls: a shape is an `Object` by `.into()` or `upcast`.

```ts
interface At { at: number }
interface After { after: string }
interface Onset { info(): At | After; }
```

```
enum OnsetInfoResult { At(At); After(After); }
interface Onset { info(): OnsetInfoResult throws; }
```

```rust
pub type OnsetInfoResult = Object;

extern "C" {
    pub fn info(this: &Onset) -> Result<Object, JsValue>;
}
```

A [parameter](#reads-and-writes) of one still binds each arm
with its own type (`&At`, `&After`), and an enum holding such an enum as
an arm [has its arms](#variants), not the alias.

### Reads and writes

* **A read is the enum**, in the [read carrier](#reads) of its empties
  (`E`, `Option<E>`): a getter, a callable's result, an awaited value
  and a variable alike. No arm stands for the others, so arms that
  share a parent are still told apart: `head(): R2ObjectBody | R2Object`
  reads its enum of the two, the interface by the
  [properties it adds](#an-interface-with-a-test), and
  `find(): string | ArrayBuffer | null` an `Option` of its enum.
* **A parameter of a payload enum** binds one function per arm, named
  as [signature flattening](#signature-flattening) names them: a string
  literal arm is a constant of its binding, and an arm that is itself an
  enum is that enum, borrowed, and where it has a value arm each of its
  own arms too, one level down, the nested enum first: `fetch(input:
  FetchInput)`, of a `RequestInfo` and a `URL`, is `fetch(&RequestInfo)`,
  `fetch_with_request`, `fetch_with_str` and `fetch_with_url`, in
  default and per-monomorphization mode alike. It binds so however the
  `.d.ts` spelt the union, a named alias or its arms in place, since the
  IR states the enum alone ([IR.md §7](IR.md#a-parameter-of-an-enum),
  [LOWERING.md](LOWERING.md#a-parameters-union)). A setter's value, a
  factory's parameter and a builder's method are parameters too, and
  bind the same way, and a `null` is a `_with_null` arm
  ([Writes](#writes)).
* **The enum is also taken whole where the program can hold one**, as
  one more binding, so a value read is written back as it is. It takes
  the bare name, and the arms' bindings `_with_<arm>`
  (`set_time_zone(&TimeZoneLike)`, `set_time_zone_with_str(&str)`), in
  default and per-monomorphization mode alike. The program holds an
  enum that something reads (a result, a getter, an awaited value, a
  callback's argument, an export's parameter), one in a list or a type
  argument, an arm of an enum it holds, one a `with` lib declares, and one with a literal arm
  that binds no function of its own. An import's parameter that binds
  each arm holds only its arms. It is borrowed, `&E`, and `Option<&E>`
  where `undefined` can't be omitted, in default and
  per-monomorphization mode alike. An overload whose enums whole would
  take it past 64 bindings, where its arms alone don't, takes none
  whole, with a warning.
* **The enum alone is taken where its arms can't be bound apart**: in a
  list or a type argument
  ([Lists and inner positions](#lists-and-inner-positions)), and by each
  parameter of an overload whose arms multiply past 64 bindings, or of
  a dictionary whose factories do, with a warning. An enum of literals
  alone, or an open set of them, has no arm to bind apart and is always
  one parameter ([String and numeric enums](#string-and-numeric-enums)),
  but for one of a single literal, which is a constant of its binding
  ([Inline wrappers](#inline-wrappers)).
* **The arms Rust binds are the generator's own**, by the Rust type of
  each arm, and not the variants the IR derives for a bridge
  ([IR.md §7](IR.md#a-parameter-of-an-enum)). Arms of one Rust type are
  one binding, where the IR derives no variant of an enum two of whose
  arms share a key (`A(str) | B(str) | C(Foo)` is `f(&str)` and
  `f_with_foo(&Foo)`). An enum with an arm
  [no binding states](#enums-rust-declares-no-type-for) is `&JsValue`,
  where the IR derives a variant of each arm. An export's parameter
  binds each arm as an import's does. The limit is 64 bindings a callable, where the IR's is 4096
  variants a member.
* **A payload converts into the enum.** Each tuple variant has `impl
  From<source> for E` for the Rust types that give its payload: `&str`,
  `String`, `&String`, `JsString` and `&JsString` for a string arm, the
  scalar itself for a number or a boolean, and the payload and a
  reference to it (a clone of the handle) for any other. So a caller
  writes a list's element as `"x".into()` or `(&date).into()`, and a
  literal by its variant, `E::Auto`. Arms of one payload being one variant, no two
  conversions are from one source. Each shape that shares the `Object`
  variant converts into it the same way.

### Lists and inner positions

A list of the enum holds it, in both modes: `Vec<E>` read, `&[E]`
written ([Array and slice types](#array-and-slice-types) has an
element's empties).

wasm-bindgen asks `JsGeneric` of the type argument of a JS container,
which an enum isn't, so there it is `JsValue`: a `Promise<E>` parameter
or [`_promise` form](#name_promise--the-un-awaited-form) is a bare
`Promise`, the elements of `Array<Array<E>>` are `Array`, `Map<string,
E>` is `Map<JsString, JsValue>`, a callback over it is `Function`, and
the argument of a user generic (`Holder<E>`) is the `JsValue` any
instantiation passes. The awaited value of an `async fn` is a read, and
is the enum: `strs(): Promise<string | number>` is `Result<StrsResult,
JsValue>`.

### Intersections take their most specific member

The IR states an intersection as one of its members, the most specific
([LOWERING.md](LOWERING.md#intersections-take-their-most-specific-member)),
so a read and a write take that member's type alike:

```rust
pub fn covered(this: &Store, value: &Derived) -> Result<(), JsValue>; // `value: Base & Derived`
pub fn unrelated(this: &Store, value: &Derived) -> Result<(), JsValue>; // `value: Derived & Unrelated`
pub fn set_stamp(this: &Settings, val: &Moment); // `stamp?: Moment & Tagged`
```

## Module declarations and namespace nesting

A `module "<spec>" { … }` block and a `namespace` of the IR
([IR.md §5](IR.md#5-modules-and-import-modules), [§4](IR.md#namespaces))
hold what [LOWERING.md](LOWERING.md#module-declarations-and-namespaces)
binds into them. Whether a block's declarations are **emitted** is
governed by `--export` and `--external`.

An input describes an environment: its globals and the host modules
it can import. The output mirrors it, with the globals at the top
level and each emitted module in its own `pub mod`, one segment per
`:` or `/` component of the specifier:

| Specifier | Rust module |
|---|---|
| `node:fs` | `node::fs` |
| `node:fs/promises` | `node::fs::promises` |
| `cloudflare:email` | `cloudflare::email` |
| `assets:*` | `assets` |

Components without an identifier character, such as `*`, are dropped.
Modules sharing a prefix, and a namespace with the same path, share
one `pub mod`, so `cloudflare::email` sits next to the members of a
global `namespace Cloudflare`. The `--lib-name` module is the
exception: it is the library the output binds, so its declarations,
the file's top-level exports and any `declare module` of that name,
are emitted at the top level.

The items of the top level, and of each `pub mod`, follow the IR's
declaration order.

A module-context declaration has exactly three possible states:

1. **Exported** — `<spec>` is in `--export`. The declaration is
   emitted in the module's `pub mod` with its
   `#[wasm_bindgen(module = "<spec>")]` attribute attached to the
   extern block. References from other emitted code are qualified
   relative to where they are emitted (`cloudflare::email::EmailMessage`
   from the top level, `super::super::Socket` from `cloudflare::sockets`).

2. **Externalised (suppressed)** — every type in `<spec>` resolves
   through `--external`. The declaration is not emitted; references
   route through the external map (`use ::other::email::Bar;` plus a
   bare-ident use site).

3. **Resolution-only** — `<spec>` is in the type universe but listed
   in neither `--export` nor `--external`. Its exports are not emitted,
   but a type an emitted signature reaches through an import is, as a
   type only (see [Global scope](#global-scope)). A reference that
   doesn't import the module's declaration doesn't see it at all (see
   [The export map](LOWERING.md#the-export-map)).

`--external` always wins over `--export`: a module in both is
externalised, not emitted.

For `Global` declarations (top-level `declare class`, `declare
function`, `declare const`, etc. in a script file) the rule is simpler:
a file's globals are emitted when the file is in `--export`.

The output is built from the IR's export lists
([LOWERING.md](LOWERING.md#the-export-map)): each export of a selected
file or module is emitted under its public name, a function or variable
once per name and a type under its local name with an alias per public
name that cases to another (see [Type aliases and `export { X as Y
}`](#type-aliases-and-export--x-as-y-)). A default export takes its
local's Rust name, or `default` when a named export of the same
declaration has it: `export { f, f as default }` binds `f()` and
`default()`. An `export default` declaration's local name is not
exported, also in a block without `export { … }`, so `export default
function f()` binds only `default`, as `f()`.

### Global scope

The IR's top level is the one global scope, where the declarations of a
name in different files are already one
([LOWERING.md](LOWERING.md#global-scope)). A file without `--lib-name`
is read as a script, its globals are its exports, and selecting it emits
each of them whole, members from other files included. Without
`--export`, every input file is selected.

What a selected export's signatures reach and no selected export
provides is emitted as a type only: an interface, alias or enum as is,
a class without its constructor and statics, and a namespace only as
the `pub mod` path to what is emitted. A function, variable or
[constant](#constants) is emitted only as an export. With `--export b.d.ts`, a function in
`b.d.ts` taking `OnlyA` from `a.d.ts` emits `OnlyA` but not `a.d.ts`'s
functions. A type that no selected export provides and no emitted
signature reaches is not emitted, so an interface a module with `export
{ … }` doesn't export and none of its exports use is left out.

### Output surface: `--export` and `--input`

`--input` defines the *type universe* — every file gets parsed so
resolution sees the full set. `--export` defines the *output surface* —
what actually gets emitted as public Rust code. Three forms:

* **File path** (e.g. `--export types/email.d.ts`) — emit the globals
  that file declares. This form is `ts-gen`'s: the IR is one root with
  no record of its files, so the generator is given each of those
  globals as a declaration (`--export .Request .fetch`, see [Root
  selection](#root-selection)). A [`type interface`](#type-interfaces)
  is none of them: it is declared where a global that is one names it.
  A file with no global of its own adds nothing, and it is an error
  when that leaves no `--export` at all. So is a file when the input is
  itself an IR, and a file that is no input, where a declaration of its
  name is meant: that one is `--export .Name`.
* **Module specifier** (e.g. `--export cloudflare:email`) — emit that
  module's declarations in its `pub mod`, attribute-attached.
* **Declaration name** (e.g. `--export Request`, `--export
  TailStream.TailEvent`) — emit that export of any file or module, and
  the types its bindings reach. See [Root selection](#root-selection).

When `--export` is omitted entirely, every `--input` file becomes an
implicit file export. **No modules are emitted by the implicit
default** — module emission is always opt-in via an explicit `--export
<spec>`. As soon as one `--export` is passed, the implicit default is
disabled and only what's listed contributes to the output. So

```sh
ts-gen --input types/email.d.ts -- --export cloudflare:email
```

emits ONLY the `cloudflare:email` module (as `cloudflare::email`), not the
file's other globals. To get both you list both:

```sh
ts-gen --input types/email.d.ts -- \
       --export types/email.d.ts \
       --export cloudflare:email
```

No wildcards in v1 — list specific specifiers and file paths.

### Root selection

A large upstream declaration file (`@cloudflare/workers-types`,
`lib.dom.d.ts`) is a single file, so file-level `--export` is
all-or-nothing. Naming declarations keeps the whole file as the type
universe while emitting only what a chosen surface needs:

```sh
ts-gen --input node_modules/@cloudflare/workers-types/index.d.ts -- \
       --export Request --export Response --export KVNamespace
```

`--export Request` selects the export `Request` of every root, each
file's globals and each module not externalised, as if that root were
selected with only that export in it. A dotted name goes through a
namespace's exports: `--export TailStream.TailEvent` emits `TailEvent`,
with `tail_stream` only the `pub mod` path to it. Functions,
variables and constants are named by their export, the source spelling
(`--export setTimeout`).

What the selected exports reach is emitted as a type only, as for any
selection (see [Global scope](#global-scope)); a module-context
declaration is emitted in its module's `pub mod` with its
`#[wasm_bindgen(module = "...")]` attribute. Files and modules listed
alongside are selected whole.

A value that is the specifier of a module the IR declares names that
module, and any other is read as a declaration name. A name is a path
as the IR writes one (IR.md §4): `Request` is read in the globals and
in every module, `.Request` in the globals alone, and `"node:fs".Stats`
in that module. `tw:js/global` names the globals whole. A name no root
exports, like a module the input doesn't declare, selects nothing and
is reported as a warning.

### `--external <spec>=<path>` — redirect to a separate crate

`--external "cloudflare:email=::other::email"` tells ts-gen that
everything declared in `cloudflare:email` lives in the
`::other::email::*` Rust path (typically a separately-generated
bindings crate). When **every** type in the module is covered by the
external map, ts-gen drops the module's emission entirely;
cross-module references render with the mapped path (a `use
::other::email::Bar;` at the top of the file plus a bare `Bar` at use
sites, the type's JS name as a type is cased).

Partial coverage (some types mapped, some not) emits a warning,
falling back to the unresolved type's regular emission rules.

### Worked example: email bindings

```ts
// types/email.d.ts
declare module "cloudflare:email" {
  export class EmailMessage { /* ... */ }
}

declare module "cloudflare:workers" {
  import { EmailMessage } from "cloudflare:email";
  export class ForwardableEmailMessage extends EmailMessage { /* ... */ }
  export interface SendEmail {
    send(message: EmailMessage): Promise<void>;
  }
}
```

With `--export cloudflare:email --export cloudflare:workers`:

```rust
pub mod cloudflare {
    pub mod email {
        #[wasm_bindgen(module = "cloudflare:email")]
        extern "C" {
            pub type EmailMessage;
        }
    }
    pub mod workers {
        #[wasm_bindgen(module = "cloudflare:workers")]
        extern "C" {
            #[wasm_bindgen(extends = super::email::EmailMessage, extends = Object)]
            pub type ForwardableEmailMessage;
        }
        #[wasm_bindgen(module = "cloudflare:workers")]
        extern "C" {
            pub type SendEmail;
            #[wasm_bindgen(method, catch)]
            pub async fn send(this: &SendEmail, message: &super::email::EmailMessage)
                -> Result<(), JsValue>;
        }
    }
}
```

### `namespace` is unrelated to JS modules

```ts
namespace WebAssembly {
  class Module { ... }
}
```

emits a `pub mod web_assembly { ... }` (note: still `pub`) with
`#[wasm_bindgen(js_namespace = "WebAssembly")]` on each member that
names something in JS (an interface's type, which
[names nothing](#shapes-have-no-runtime-class), and a string enum don't
carry it).
Namespaces describe runtime *property access* (`WebAssembly.Module`),
not module specifiers — they're independent of the `--export`
filter. A nested namespace nests its `pub mod`, and its members carry the
full segment chain as an array:

```rust
#[wasm_bindgen(catch, js_namespace = ["Outer", "Inner"])]
pub fn run() -> Result<(), JsValue>;
```

A namespace none of whose members is emitted has no `pub mod`: one the
output surface holds nothing of, and one whose members all bind
elsewhere, as a constructor interface does through its class and an
alias that every use reads through.

The module starts with `use super::*;`, so members name `js_sys` types,
globals and the file's external aliases bare, like top-level items. A
name resolves from where it is written, so inside a namespace a sibling
wins over a same-named global, and an alias resolves to its target. A
reference to a namespace member from outside its `pub mod` is qualified
with the path to it, relative to where the reference is emitted:

```ts
interface Emitter {}
declare namespace Events {
  interface Emitter {}
  interface Options { emitter: Emitter }   // Events.Emitter
  namespace Inner {
    interface Handle { emitter: Emitter }  // Events.Emitter
  }
}
interface Stream extends Events.Emitter {}
```

```rust
pub mod events {
    use super::*;
    // Options::emitter → Emitter
    pub mod inner {
        use super::*;
        // Handle::emitter → super::Emitter
    }
}
#[wasm_bindgen(extends = events::Emitter, extends = Object, is_type_of = JsValue::is_object)]
pub type Stream;
```

A namespace inside a module takes the same shape, with the members
carrying `module = "…"` as well as `js_namespace`. This is what binds
value members correctly: in `@types/node`, `util.inspect.defaultOptions`
is a property of the exported function `inspect`, not an export of
`"util"`, so it needs both (the `util` module of
[LOWERING.md](LOWERING.md#module-declarations-and-namespaces)'s example):
```rust
pub mod util {
    #[wasm_bindgen(module = "util")]
    extern "C" {
        #[wasm_bindgen(catch)]
        pub fn inspect(object: &JsValue) -> Result<String, JsValue>;
    }
    pub mod inspect {
        #[wasm_bindgen(module = "util")]
        extern "C" {
            #[wasm_bindgen(js_namespace = "inspect", getter, js_name = "defaultOptions")]
            pub fn default_options() -> super::InspectOptions;
        }
    }
}
```

`pub fn inspect` and `pub mod inspect` coexist, as Rust keeps values and
modules in separate namespaces. Qualified references (`Codes.Region`,
`Outer.Inner.Deep`, or `Inner.Deep` from within `Outer`) resolve through
the namespace and are emitted relative to the use site
(`codes::Region`, `super::inspect::Style`), keeping any generic
arguments (`Inner.Settings<number>` → `inner::Settings<Number>`). A
member that shares its name with a top-level type is a different
declaration with its own arity. A qualified name that resolves to
nothing erases to `JsValue` with an error rather than matching a local
type by its last segment.

A namespace the module assigns with `export =` is the module itself in
the IR: its members are in the module's export list, and the assigned
binding is the `default` entry
([LOWERING.md](LOWERING.md#export--assigns-the-module)). So the members
are emitted directly in the module's `pub mod`, without `js_namespace`,
and the assigned function, class or variable keeps its local Rust name
and binds with `js_name = "default"`:

```rust
pub mod node {
    pub mod assert {
        #[wasm_bindgen(module = "node:assert")]
        extern "C" {
            #[wasm_bindgen(catch, js_name = "default")]
            pub fn assert(value: &JsValue) -> Result<(), JsValue>;
        }
    }
}
```

A namespace declared outside the module that assigns it
(`workers-types`' `declare namespace CloudflareWorkersModule` beside
`declare module "cloudflare:workers" { export = CloudflareWorkersModule; }`)
is the module's in the IR too, so its members are emitted in the
module's `pub mod` with `module = "cloudflare:workers"`, and global
references such as `CloudflareWorkersModule.WorkerEntrypoint` qualify
to that `pub mod`. Emitting them takes `--export cloudflare:workers`.

The functions and variables of a namespace merged with a class or an
enum are its statics in the IR ([IR.md §4](IR.md#namespaces)): with
`namespace Foo { function helper(): void }` beside `class Foo`,
`helper` is `Foo::helper()`, bound with `static_method_of = Foo`, and
`pub mod foo` holds the namespace's types alone.

In a module, the namespace's members bind through the name the module
exports it under, which also names its Rust module. That differs from the
local name for a value merged with the namespace and exported renamed or
as the default:

```ts
declare module "m" {
  function make(): void;
  namespace make { function helper(): void; }
  export { make as create };
}
```

```rust
pub mod m {
    // …
    pub fn create() -> Result<(), JsValue>;
    pub mod create {
        #[wasm_bindgen(module = "m")]
        extern "C" {
            #[wasm_bindgen(catch, js_namespace = "create")]
            pub fn helper() -> Result<(), JsValue>;
        }
    }
}
```

With `export default make`, the members take `js_namespace = "default"`
and the module keeps the local name, as `default` is no name of its own. A
namespace exported under its own name as well keeps it.

A namespace nested in another binds the same way through the name that
one exports it under: with `namespace ns { namespace Inner { function
run(): void } export { Inner as Outer } }`, `run` is `ns::outer::run()`
with `js_namespace = ["ns", "Outer"]`.

## Type aliases and `export { X as Y }`

The IR declares an alias as `type Name<T, U = D> = type;`
([IR.md §3](IR.md#type-aliases), [LOWERING.md](LOWERING.md#type-aliases)),
and a `module` block lists what it exports, and under which names
([IR.md §5](IR.md#5-modules-and-import-modules)).

* `type Foo = Bar;` → `pub type Foo = Bar;` if `Bar` is a recognised
  type, or chases the alias chain to its terminal during codegen. An
  alias inside a namespace is emitted in the namespace's `pub mod`.
  A reference to a function alias lowers to its target, a generic
  instantiation with its arguments substituted (`onEvent(name: str,
  listener: Events.Listener<str>)` over `type Listener<E> = fn(E);`):
  ```rust
  pub mod events {
      pub type Name = JsString;
      pub type Listener<E> = Function<fn(E) -> Undefined>;
  }
  pub fn on_event(name: &str, listener: &Function<fn(JsString) -> Undefined>);
  ```
* An alias of an [enum](#unions) is `pub type X = E;`, and a reference
  to it reads through to the enum: `type Chained = InnerOrName;` is `pub
  type Chained = InnerOrName;`, and a parameter of it `&InnerOrName`. A
  union alias with type parameters declares nothing in the IR, where
  each use is the enum of its arguments
  ([LOWERING.md](LOWERING.md#declared-and-named)).
* A Rust alias can't declare a type
  parameter its target doesn't use (E0091), so a parameter the lowered
  target doesn't mention is dropped from the alias. This covers a target
  that never names it as well as one lowering erases; the trailing kept
  parameters keep their lowered defaults, unless one names a dropped
  parameter:

  ```ts
  type Branded<T, B> = T & { __brand: B };
  type Erased<T> = T extends string ? Local : never;
  type Skip<A, B, C> = Pair<A, C>;
  type WithDefault<T, U = string> = Pair<T, U>;
  type Chained<T, U = T> = Pair<U, U>;
  declare function skip(value: Skip<string, number, boolean>): Erased<string>;
  declare function defaults(a: WithDefault<number>, b: Chained<number>): void;
  ```

  ```rust
  pub type Branded<T> = T;
  pub type Skip<A, C> = Pair<A, C>;
  pub type WithDefault<T, U = JsString> = Pair<T, U>;
  pub type Chained<U> = Pair<U, U>;
  pub fn skip(value: &Pair<JsString, Boolean>) -> Result<JsValue, JsValue>;
  pub fn defaults(a: &Pair<Number, JsString>, b: &Pair<Number, Number>) -> Result<(), JsValue>;
  ```

  `Erased` has no declaration: a conditional type has no IR form, so the
  IR doesn't declare the alias and each use reads `JsValue`
  ([IR lowering warnings](LOWERING.md#ir-lowering-warnings)).

  The target mentions a parameter by the name it is declared under
  ([Naming conversion](#naming-conversion)): `type Listed<array> =
  Element[]`, whose parameter would be `Array2`, is `pub type Listed =
  Array<Element>;`.

  A path in the IR resolves where it is written
  ([IR.md §4](IR.md#paths)), and Rust qualifies it from where it is
  used, an enum by the path of its declaration (`use(a: Pair<.Inner,
  .Inner>, b: InnerOrName)` in a `namespace Shadow` with an `Inner` of
  its own):
  ```rust
  pub mod shadow {
      pub type Inner;
      pub fn use_(a: &super::Pair<super::Inner, super::Inner>, b: &super::InnerOrName);
  }
  ```
* A function alias that reaches itself (a back-edge,
  [IR.md §3](IR.md#type-aliases)) is named, not expanded. Its references
  name the alias, generic arguments lowered as usual (`type Next<T> =
  fn(Next<T>);`, `type Pong = fn(Ping);`, `type Ping = fn(Pong);`):
  ```rust
  pub type Next<T> = Function<fn(Next<T>) -> Undefined>;
  pub type Ping = Function<fn(Pong) -> Undefined>;
  pub type Pong = Function<fn(Ping) -> Undefined>;
  pub fn step(next: &Next<JsString>, ping: &Ping);
  ```

  Rust rejects a cyclic `pub type` (E0391), so such an alias only
  generates; the bindings that name it don't compile.
* An export list's entry `Local as Public` (`export { Local as Public };`)
  exports what `Local` declares under the public name. The
  public names are what the module exports, so value bindings import by
  them. The first public name is the declaration's JS name, unless it is
  also exported under its own name; `default` comes last:
  * Functions and variables are emitted once per public name, with no
    alias: `function _connect(...); export { _connect as connect };`
    emits `pub fn connect(...)` bound to the JS export `connect`.
  * A constructor variable on its own is a value nothing refers to by its
    local name, so its class takes the JS name as its Rust name; any
    further names alias it.
  * A class is named by its local name as the Rust type, since the module
    refers to it by that name, but binds `js_name` to the JS name, and its
    constructors and static members carry `js_class` with the same name.
    Each other public name that cases to another Rust name gets an alias:
    `class _Conn {…}; export { _Conn as Server }` is `pub type Conn;` and
    `pub type Server = Conn;`, and `export { _Server as Server }` is
    `pub type Server;` alone.
    A constructor variable with an instance interface of the same name
    (`interface _Foo {…}; var _Foo: { new(): _Foo }`, or `var _Foo:
    _FooConstructor`) is a class in this sense: the interface's members
    refer to `_Foo`, so the merged class is `Foo`, its JS name.
  * Types without a runtime binding (interfaces, type aliases, enums) get
    an alias only.
  * A namespace's Rust module is named by its JS name, so a local name
    the module does not export does not appear: `namespace N {…}; export
    { N as M }` emits `pub mod m`, and `function make(); namespace make
    {…}; export { make as create }` emits `create()` and `pub mod create`.
    Its members bind with `js_namespace` set to the JS name. Each other
    public name is a module re-exporting it (`pub mod m2 { pub use
    super::m::*; }`), since `pub use m as m2;` would also import a
    function `m` as `m2`. The names come from the namespace's own
    container, so a module that is only reached, not exported, names it
    the same way. TypeScript keeps a module's exports and locals apart
    but Rust has one namespace, so a namespace the module doesn't export
    by name (a local, or the default export) takes a suffix where an
    exported one has its name: with a local `namespace M` beside
    `export { N as M }`, `N` is `pub mod m` and the local `M` is
    `pub mod m_2`. A type takes a suffix the same way, numbered as a
    type is: a block's local `interface H`, which only a signature
    reaches, beside another block's exported `H` is `H2` with
    `js_name = "H"`.

  A `Local` declared outside the exporting block (an import) is left alone
  and only aliased.

  A file read as a script and a namespace have no export list in the IR,
  so there the IR declares a type's other public name as the alias itself
  (IR.md §3): `export { Writable as WritableStream }` is `type
  WritableStream = Writable;`, which Rust emits as `pub type
  WritableStream = Writable;`. A namespace's value is bound by the name
  it is exported under: with `export { foo as bar, Local as Public }`,
  `ns::bar()` calls `ns.bar`, and `ns::Local` has `js_name = "Public"`
  beside `pub type Public = Local;`.
* An entry `X as default` (`export default class C`, `export default
  function f`, `export default x`) binds the declaration as
  the module's `default` export. A default export has no name of its own,
  so the Rust name stays the local one, as for the binding an `export =`
  assigns: the class gets `js_name = "default"` and its constructor and
  statics `js_class = "default"`, and the function or static gets
  `js_name = "default"`. A namespace that is the default binds its
  members through `js_namespace = "default"` in a `pub mod` of its local
  name. For the `processor` and `version` modules of
  [LOWERING.md](LOWERING.md#the-export-map)'s example:
  ```rust
  pub mod processor {
      #[wasm_bindgen(module = "processor")]
      extern "C" {
          #[wasm_bindgen(extends = Object, js_name = "default")]
          pub type Processor;
          #[wasm_bindgen(constructor, js_class = "default", catch)]
          pub fn new(name: &str) -> Result<Processor, JsValue>;
      }
  }
  pub mod version {
      #[wasm_bindgen(module = "version")]
      extern "C" {
          #[wasm_bindgen(getter, js_name = "default")]
          pub fn version() -> String;
      }
  }
  ```

## String and numeric enums

A TypeScript `enum` is an `enum` declaration in the IR (`enum Color {
@js("red") Red; @js("green") Green; }`), and so is a union of literals,
under its alias's name or the one the producer gives it (`type Kind =
"text" | "bytes";` is `enum Kind { @js("text") Text; @js("bytes") Bytes;
}`; [IR.md §8](IR.md#8-enums), [LOWERING.md](LOWERING.md#enums),
[Unions](#unions)). An enum of string literals alone is a
wasm-bindgen string enum, whose variant discriminants are the JS
string values and whose variants are the IR's arms,
[cased as arms are](#naming-conversion) (`@js("BGRA") BGRA` is `Bgra =
"BGRA"`), and so is one of
[literals of more than one kind](#a-literal-that-is-no-string). One literal is an
enum of one arm (`type WakeLockType = "screen"` is `enum WakeLockType {
Screen = "screen" }`), which a parameter passes as a constant of its
binding ([Inline wrappers](#inline-wrappers)), and a TypeScript `enum`
of one member is its enum too.

As the argument of a type parameter that takes literals alone
(`Rounding<Hour>`), Rust declares the enum per monomorphization, where
the argument is read; erased, the parameter reads at its bound and the
enum is not emitted.

```rust
#[wasm_bindgen(private)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Red = "red",
    Green = "green",
}
```

Numeric enums lower similarly with explicit discriminant values and a
`#[repr(u32)]` / `#[repr(i32)]` chosen from the value range: a carrier
enum, by its values, and an enum of integer literals alone, by its
literals (`enum KeepAlive { 0; 1; }`, which `type KeepAlive = 0 | 1;`
lowers to, and `enum Step { -1; 0; 1; }`), its variants the IR's arms
cased as arms are, two of one name numbered (`_0`, `_02`). wasm-bindgen reads
one as closed, a number with no variant a thrown error, as the IR reads
an index enum with no `@fallback`
([IR.md §8](IR.md#extensibility)):
```rust
#[wasm_bindgen(private)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum KeepAlive {
    _0 = 0u32,
    _1 = 1u32,
}
#[repr(i32)]
pub enum Step { _Neg1 = -1i32, _0 = 0i32, _1 = 1i32 }
```

### Member aliases and constant initialisers

The IR's enum holds the members the producer could evaluate, each with
its value, and a member whose value repeats an earlier member's as an
alias arm. An enum the IR doesn't declare, none of its members having a
value, reads as each use states it: `f64`, or `JsValue`.

An alias arm is not a second variant: wasm-bindgen rejects duplicate
discriminants, and two string variants with one value could not be told
apart when decoding. The arm it names is the variant, and the alias an
associated const of it, so `Version::Latest == Version::V2` holds and
both round-trip identically (the `Version`, `Flags` and `Kind` of
[LOWERING.md](LOWERING.md#member-aliases-and-constant-initialisers)'s
example):
```rust
#[repr(u32)]
pub enum Version { V1 = 1, V2 = 2 }
impl Version {
    #[allow(non_upper_case_globals)]
    pub const Latest: Version = Version::V2;
    #[allow(non_upper_case_globals)]
    pub const Current: Version = Version::V2;
}
#[repr(u32)]
pub enum Flags { Read = 1, Write = 2, ReadWrite = 3 }
pub enum Kind { Text = "text", Bytes = "bytes" }
impl Kind {
    #[allow(non_upper_case_globals)]
    pub const Default: Kind = Kind::Text;
}
```

wasm-bindgen converts both kinds by value only, so unlike other named
types they are not borrowed in argument position: `fn send(kind: Kind)`,
`fn set_kind(this: &Opts, val: Kind)`, and optional properties still
read back as `Option<Kind>`. This holds through aliases and qualified
names (`NS.Kind`).

Like primitives they cross the ABI natively rather than as a JS value, so
they have no `JsGeneric` form, and a string enum has a slice form but no
`Vec` one (numeric enums, which have both, match it so the two kinds
lower alike). An enum follows the primitive it carries wherever that
primitive would not
stay native: inside a `JsGeneric` position (`js_sys` containers,
callbacks, erased local generics) it takes the primitive's wrapper, and
in a slice the primitive itself:

| TypeScript             | Rust                              |
| ---------------------- | --------------------------------- |
| `kinds: Kind[]`        | `&[String]` / `Vec<String>`       |
| `levels: Level[]`      | `&[f64]` / `Vec<f64>`             |
| `Promise<Kind>`        | `Promise<JsString>`               |
| `Array<Level>`         | `Array<Number>`                   |
| `(kind: Kind) => void` | `Function<fn(JsString) -> Undefined>` |
| `Holder<Kind>`         | `Holder<JsString>`                |

In [per-monomorphization mode](#in-scope-generic-type-parameters) a local
generic argument and an awaited `Promise` are native positions, so there
an enum stays named exactly as `string` stays `String`: `Holder<Kind>`,
`Details<Option<Level>>`, `async fn next() -> Result<Kind, JsValue>`.
A slice holds the enum there too (`&[Kind]`, `Vec<Level>`), and
`js_sys` containers are unchanged by the mode.

`Kind::from_js_value(&value)` converts back. A numeric enum that is an
arm of a [union](#variants) is a payload of its enum, `Level | string` →
`Level(Level)`, `String(String)`, dispatched through the enum's
`TryFromJsValue`. A string enum that is one is its literals in the IR:
`Kind | number` → `Text = "text"`, `Bytes = "bytes"`, `F64(f64)`.

Generated enums describe values on the JS side, not anything the crate
exports, so every string enum, numeric enum and union's enum is
`#[wasm_bindgen(private)]`: wasm-bindgen keeps it off the JS module's
exports and lets same-named private copies coexist in one build. A
numeric enum inside a namespace carries the namespace's `js_namespace`,
like its imports, since wasm-bindgen defines a JS object for it. A string
enum is only its values: wasm-bindgen never names it in JS and carries a
`js_namespace` through without reading it, so it has none:

```rust
pub mod timing {
    #[wasm_bindgen(private, js_namespace = "Timing")]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u32)]
    pub enum Level { /* ... */ }

    #[wasm_bindgen(private)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DurationUnit { /* ... */ }
}
```

### A literal that is no string

A wasm-bindgen enum of literals has a variant of a string, a boolean or
a number, where a boolean or a number stands beside a literal of
another kind. So an enum of literals of more than one kind is declared
as a string enum is, each arm a variant of its own literal, and is read
and written whole and by value: both are exact, as JS gives and takes
no value but the enum's.

Literals of one primitive that are no strings are that primitive, so
numbers that are no integers alone are `f64`, in a list `&[f64]` under
`slice = "array"`. Integers alone that fit
32 bits are a [numeric enum](#string-and-numeric-enums). In an enum
with a payload each literal arm is a [variant of its
literal](#variants) too, so number literals beside the `@fallback
Other(F64)` that ends them are an open set of numbers, as string
literals beside `Other(Str)` are one of strings: borrowed, with a
`From<f64>`.

| IR                                                                      | Rust                                           |
|-------------------------------------------------------------------------|------------------------------------------------|
| `enum ModeKind { @js(true) True; @js("x") X; @js("y") Y; }`             | `enum ModeKind { True = true, X = "x", Y = "y" }` |
| `enum DigitsKind { @js("auto") Auto; 0; 1; }`                           | `enum DigitsKind { Auto = "auto", _0 = 0, _1 = 1 }` |
| `enum RatioKind { @js(false) False; 0.5; }`                             | `enum RatioKind { False = false, _0_5 = 0.5 }` |
| `enum Flag { @js(true) True; @js(false) False; }`, `flag(x: Flag): Flag` | `fn flag(x: bool) -> bool`                     |
| `enum Status { 200; 404; @fallback Other(F64); }`                       | `enum Status { _200 = 200, _404 = 404, F64(f64) }` |
| `enum Ratio { 0.5; 1; }`                                                | `pub type Ratio = f64;`                        |

No one primitive carries literals of more than one kind, so a list
holds the enum in both modes (`&[ModeKind]`, `Vec<ModeKind>`), and a
`JsGeneric` position that would take a string enum's `JsString` takes
`JsValue`, which `ModeKind::from_js_value` reads.

### Enums Rust declares no type for

Two kinds of enum are no Rust type, and each use of one reads as what
its arms are:

* Numbers that don't fit 32 bits, a carrier enum's or integer literals
  alone, are a number: `f64`, and in a list `&[f64]` under `slice =
  "array"`.
* An enum with an arm no binding states is any value, `JsValue`: an arm
  of several payloads, a unit arm of no literal, or a payload with no
  Rust type. A parameter of it has no arms to bind, and takes any
  value too.

| IR                                                           | Rust                                           |
|--------------------------------------------------------------|------------------------------------------------|
| `enum Wide: i64 { Big = 9223372036854775807; }`, `get wide(): Wide` | `fn wide() -> f64`                      |
| `enum Far { 0; 4294967296; }`, `far(): Far`                  | `fn far() -> f64`                              |
| `enum Any2 { Pair(str, f64); }`, `get pair(): Any2?`         | `fn pair() -> JsValue`                         |
| `take(p: Any2, q: arr<Any2>)`                                | `fn take(p: &JsValue, q: &[JsValue])`          |

An alias of one is an alias of what it reads as (`pub type T =
JsValue;`), and its `static` members stay its namespace's functions
either way.

## Type-level evaluation

`keyof`, indexed access, mapped types and the object and union utilities
are evaluated by the producer
([LOWERING.md](LOWERING.md#type-level-evaluation)), so the IR holds only
their results: a dictionary interface or an enum, each under the name
the producer gives it. Rust binds each as it binds any other.

```rust
pub fn round_to(unit: RoundToUnit) -> Result<(), JsValue>;
pub fn configure(partial: &PartialOptions, picked: &PickOptionsName) -> Result<(), JsValue>;

pub enum RoundToUnit { Minute = "minute", Second = "second" }
pub enum OptionKey { Name = "name", Size = "size", Fixed = "fixed" }

// All-optional dictionaries with builders:
pub type PartialOptions;   // name?, size?, fixed? (readonly)
pub type PickOptionsName;  // name
pub type Sized_;           // size? (`Sized` is in the prelude)
```

* **An alias to an evaluated type** is its declaration: `type Sized =
  Pick<…>` is the dictionary `Sized_`, and `type OptionKey = keyof
  Options` is the enum `OptionKey`. An alias the IR doesn't declare, one
  every use instantiates, has no item, and `--export` of its name
  selects nothing.
* **An associated type reads at its bound.** Inside `interface
  Rounding<U extends Unit> { smallestUnit?: Plural<U> }` the field is an
  associated type of `U` in the IR
  ([IR.md §13](IR.md#associated-types)), which Rust reads by its row for
  the bound, `Plural`, every unit: Rust can't vary an enum per
  instantiation, and the bound is the one type every instantiation is
  assignable to.

## External type mapping and web platform defaults

Names that resolve through scope but aren't declared in the input
source — `Blob`, `Headers`, `Event`, `ReadableStream`, `Response`,
`Intl.DateTimeFormatOptions`, … — fall through to the **external map**.
The resolution order at each use site is:

1. **`js_sys::*` glob** for the names listed in `JS_SYS_RESERVED`
   (`Error`, `Promise`, `Map`, `Array`, `Object`, …). Emitted as bare
   idents, no `use` alias needed.
2. **User-supplied `--external` mappings**, in priority order:
   explicit type maps (`Blob=::web_sys::Blob`, or by qualified path,
   `Intl.DateTimeFormatOptions=my_intl::Options`) > module maps
   (`node:buffer=node_buffer_sys`) > wildcard module maps
   (`node:*=node_sys::*`). A qualified path also takes a wildcard
   namespace map (`Intl.*=my_intl::*`, which maps `Intl.Locale` to
   `my_intl::Locale`), below its explicit maps. An explicit map's path
   is used as given. A module's or a namespace's is the path the
   bindings generated for it have: the rest of a wildcard's specifier
   as a Rust module (`node:fs/promises` is `node_sys::fs::promises`),
   each namespace as its module (`Intl.A.B` is `my_intl::a::B`, and
   `"node:url".NS.Inner` `node_sys::url::ns::Inner`, or
   `node_sys::url::geo::Inner` where the module exports `NS as Geo`),
   and the type under its Rust name, cased and numbered as its module
   numbers it. So `"node:url".URL` is `node_sys::url::Url`, and
   `node_sys::url::Url2` where the module also declares a `Url`: an
   exported type claims before a local one, by the module's export
   list, and a memberless class counts as one with members does. So
   does one an explicit map gives another path, which has its name
   there still: with `Url=::legacy::Url` beside `node:*`,
   `"node:url".URL` is `node_sys::url::Url2` as before. A
   type moved aside for a prelude's name is named as it is declared
   (`node_sys::url::Option_`), as it has no other name there.
3. **Built-in defaults**:
   * The web platform types: `Blob`, `Event`, `Headers`, `DOMException`,
     `ReadableStream`, `Response`, `URL`, `URLSearchParams`, `WebSocket`,
     … all map to their `::web_sys::*` equivalents automatically. The full
     list lives in `external_map::WEB_SYS_DEFAULTS`. Run with
     `--no-web-sys` to disable these defaults (e.g. for environments that
     don't link `web_sys`).
   * The one `js_sys` class whose Rust spelling differs from TS,
     `URIError`, maps to `::js_sys::UriError`
     (`external_map::JS_SYS_RENAMES`), which the glob import brings in,
     so it is written `UriError` with no `use`.
   * The lib's `IteratorResult`, the object an iterator's `next()`
     returns, is `js_sys::IteratorNext`. The lib declares it an enum of
     its yield and its return result, and js-sys has the one type for
     both, with `done()` and `value()`: nothing reads its arms, as a
     parameter's or as the arms of another enum. The enum has no
     type parameters ([LOWERING.md](LOWERING.md#declared-and-named)), so
     `next(): IteratorResult<number>` is `-> IteratorNext`, any value
     yielded, `type A = IteratorResult<number>` is
     `pub type A = IteratorNext;`, and `IteratorResult<number> | string`
     has the two arms `IteratorNext` and a string.
   * The lib's `Intl` namespace: `Intl.<Name>` maps to
     `::js_sys::Intl::<Name>` for each type js-sys has there
     (`external_map::JS_SYS_INTL`): the `Collator`, `DateTimeFormat`,
     `DisplayNames`, `DurationFormat`, `ListFormat`, `Locale`,
     `NumberFormat`, `PluralRules`, `RelativeTimeFormat` and `Segmenter`
     classes, their `…Options`, `Resolved…Options` and `…Part` types, and
     the few records around them (`SegmentData`, `Segments`, `WeekInfo`,
     `TextInfo`, `Duration`, `LocaleMatcherOptions`). js-sys's string
     enums (`Intl::LocaleMatcher`, …) aren't mapped: TypeScript spells
     those as literal unions, which are enums of the lib (below) or of
     the input.

   The `js_sys` defaults survive `--no-web-sys`, as they need nothing
   beyond js-sys.
4. **An enum of the lib** that none of these maps is the output's to
   declare, since no crate does: js-sys has none of std's. It is
   declared once, at the end of the output's top level, as an
   [enum](#string-and-numeric-enums) of the input's own is, and named
   bare from every module, whose glob import of its parent brings it
   in. `style: Intl.DurationFormatStyle` is

   ```rust
   pub fn style(this: &Walker) -> DurationFormatStyle;
   // …
   #[wasm_bindgen(private)]
   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum DurationFormatStyle {
       Long = "long",
       Short = "short",
       Narrow = "narrow",
       Digital = "digital",
   }
   ```

   Nothing is skipped and no `JsValue` stands in for it. Its name is its
   own, numbered where a type of the output has it
   (`DurationFormatStyle2`), and one that is only an arm of another is
   declared too. A union the input writes with the same arms is the
   input's own enum, beside it. With a mapping (step 2,
   `Intl.DurationFormatStyle=::my_intl::Style`) it is that crate's type,
   as a lib class is, and the output declares none.
5. **Fallback**: a lib name none of these maps (`ArrayIterator`) is a
   `#[allow(dead_code)] use JsValue as Foo;` alias plus an error
   diagnostic, so the output still compiles while surfacing the missing
   mapping. A qualified name erases to `JsValue` in place.

A name nothing declares, in the input or the lib, is in the IR a class
of no members at the root, as `declare class Empty {}` is, and nothing
there tells the two apart. So a memberless class or interface at the
root is told by its name alone: it is the lib type of that name where a
step above knows the name, whatever the input says of it, and any other
is a declaration, emitted as an opaque type wherever it stands among the
rest:

```ts
declare function make(): Empty;
declare class Empty {}
declare function useSecret(s: Secret): void;
declare class Response {}
declare function load(): Response;
```

```rust
use ::web_sys::Response;
pub type Empty;
pub type Secret;
pub fn make() -> Result<Empty, JsValue>;
pub fn use_secret(s: &Secret) -> Result<(), JsValue>;
pub fn load() -> Result<Response, JsValue>;
```

A name used with type arguments is declared with as many type
parameters (`open(s: ReadableStream<string>, r: WeakRef<object>)` gives
`class ReadableStream<T> {}` and `class WeakRef<T> {}`) and is the lib
type of that name all the same. Only the `js_sys` containers take type
arguments, so it is named bare, `open(s: &ReadableStream, r: &WeakRef)`,
and a warning says the arguments are not emitted.

User mappings always override the defaults. The `js_sys` short-circuit
is unaffected by `--no-web-sys` — those names are part of the
generated file's `use js_sys::*;` prelude.

A bare name's mapping lands as a `use` alias at the top of the generated
file. A qualified name's maps by its whole path and is spelled in place
(`::js_sys::Intl::Locale`), since its last segment alone may be a local
type's name; so a qualified mapping should be an absolute path
(`::my_intl::Options`, `crate::…`) or start at a crate name. It applies
only where the path's head is the global namespace of that name: a local
namespace named `Intl` shadows the lib's, and a member it lacks stays
unresolved. A global `declare namespace Intl` in an input merges with the
lib's, as in TypeScript: its members are emitted in its `pub mod` and
shadow the lib's of the same name, ahead of any mapping, and the rest
still map.

The lib's two `Intl` aliases that js-sys has no type for, which inputs
use without declaring (`toLocaleString(locales?: Intl.LocalesArgument,
options?: Intl.DateTimeFormatOptions)`), aren't defaults of the map but
built-in aliases, and lower like any other alias. `Intl.UnicodeBCP47LocaleIdentifier` is `string`, and
`Intl.LocalesArgument` is `Intl.UnicodeBCP47LocaleIdentifier | readonly
string[] | undefined`, so a locales parameter fans out into a single
locale and a list of strings, each lowering like any other string
parameter (`&str` and `&[String]`, or `impl JsStringLike` and
`&[impl JsStringLike]` under mono). The
lib's `Intl.Locale` arms are left out: one would add a `_with_locale`
overload to every locales parameter, doubling the overloads with the
trailing options, and in the list it would make the element an enum of
the two. An `Intl::Locale` is passed as its `to_string()`.

An `--external` mapping of either path (or an `Intl.*` wildcard) replaces
the alias, as a mapping of a bare builtin's name does: with
`--external Intl.LocalesArgument=::my_intl::Locales`, a locales parameter
is a single `&::my_intl::Locales`, without the fan-out.

```ts
declare class PlainDate {
  toLocaleString(locales?: Intl.LocalesArgument, options?: Intl.DateTimeFormatOptions): string;
}
```

```rust
pub fn to_locale_string(this: &PlainDate) -> Result<String, JsValue>;
pub fn to_locale_string_with_str(this: &PlainDate, locales: &str) -> Result<String, JsValue>;
pub fn to_locale_string_with_slice(this: &PlainDate, locales: &[String]) -> Result<String, JsValue>;
pub fn to_locale_string_with_str_and_options(
    this: &PlainDate,
    locales: Option<&str>, // `None` is the default locale
    options: &::js_sys::Intl::DateTimeFormatOptions,
) -> Result<String, JsValue>;
pub fn to_locale_string_with_slice_and_options(
    this: &PlainDate,
    locales: &[String],
    options: &::js_sys::Intl::DateTimeFormatOptions,
) -> Result<String, JsValue>;
```

## Deprecation

`@deprecated` ([IR.md §4](IR.md#features-and-deprecation)) is Rust's
`#[deprecated]`, with the IR's note, on what the declaration or member
binds as. It is bound with no flag, and on nothing but what the IR
states it on: a deprecated class's methods aren't deprecated, and each
overload is deprecated by its own.

```ts
@deprecated("Use `Channel` instead.")
class Socket {
  @deprecated("Sockets are opened by `connect`.")
  new(url: str);
  @deprecated
  close();
  @deprecated("Send bytes.")
  send(data: str);
  send(data: Uint8Array);
  @deprecated("It is negotiated.")
  get protocol(): str;
  @deprecated("It is negotiated.")
  set protocol(value: str);
}
```

```rust
#[doc = " **Deprecated:** Use `Channel` instead."]
#[wasm_bindgen(extends = Object)]
pub type Socket;
#[allow(deprecated)]
#[deprecated(note = "Sockets are opened by `connect`.")]
#[wasm_bindgen(constructor)]
pub fn new(url: &str) -> Socket;
#[allow(deprecated)]
#[deprecated]
#[wasm_bindgen(method)]
pub fn close(this: &Socket);
#[allow(deprecated)]
#[deprecated(note = "Send bytes.")]
#[wasm_bindgen(method)]
pub fn send(this: &Socket, data: &str);
#[wasm_bindgen(method, js_name = "send")]
pub fn send_with_uint8_array(this: &Socket, data: &Uint8Array);
#[allow(deprecated)]
#[deprecated(note = "It is negotiated.")]
#[wasm_bindgen(method, getter)]
pub fn protocol(this: &Socket) -> String;
#[allow(deprecated)]
#[deprecated(note = "It is negotiated.")]
#[wasm_bindgen(method, setter)]
pub fn set_protocol(this: &Socket, val: &str);
```

| IR                                          | Rust                                                        |
| ------------------------------------------- | ----------------------------------------------------------- |
| a method, static, getter, setter, constructor | `#[deprecated]` on each binding of it: its `_promise` form, each `_with_` variant of that overload, its `_typed` twin |
| a function, a variable                      | `#[deprecated]` on the `fn`s: a variable's getter and its setter, each by its own |
| a [constant](#constants)                    | `#[deprecated] pub const`, in its type's `impl` or in its module |
| a dictionary's getter and setter            | those, and the builder's method of the setter               |
| an object constructor                       | `#[deprecated]` on the factory (`new`) and on `builder`     |
| a type alias                                | `#[deprecated] pub type`                                    |
| a namespace, a `module` block               | `#[deprecated] pub mod`; nothing for the `--lib-name` module, which is the root |
| an arm that is another's alias              | `#[deprecated] pub const`                                   |
| a class, an interface                       | a doc line, `**Deprecated:** note`                          |
| a string or numeric enum, an enum of payload arms | a doc line; `#[deprecated] pub type` for an enum of one payload, which is an alias |
| a numeric enum's arm                        | a doc line                                                  |
| a string enum's arm, a payload arm          | nothing                                                     |

* **A doc line in place of the attribute.** `wasm_bindgen` expands an
  imported type, an enum it converts (of strings, of numbers or of
  payloads, as a union is read) and a numeric variant into `impl`s
  that name them, outside the reach of any `#[allow]` the output could
  state: `#[deprecated]` on one warns in every crate that compiles the
  bindings, whether it uses the type or not. So a deprecated class says
  so in its doc (`**Deprecated:** Use ...`, or `**Deprecated.**` with no
  note) until the macro allows what it expands. The macro drops an
  attribute on a string enum's variant, which has no doc either.
* **The output never warns.** The macro copies `#[deprecated]` onto the
  import it declares for a binding, so each deprecated import carries
  `#[allow(deprecated)]` for its own expansion. An item the generator
  writes that names a deprecated one does too: a wrapper that calls a
  deprecated import, a builder method over a deprecated setter, a
  factory that sets a deprecated field, a signature naming a deprecated
  alias or a path through a deprecated module. A caller outside the
  output is warned as for any deprecated item.
* **A module the macro names into isn't deprecated.** A class outside a
  deprecated namespace that extends a class inside it, a static declared
  on one, or a union outside it with a payload inside
  (`type Part = Wire.Header | string`) has the module's path in the
  macro's expansion. That namespace is a plain `pub mod`.
* **An alias read through** declares no Rust item
  ([Type aliases](#type-aliases-and-export--x-as-y-)), so its
  deprecation has nowhere to go; nor has an enum Rust
  [declares no type for](#enums-rust-declares-no-type-for).
* **A lib's declaration** (`js_sys`, an `--external` crate) is
  deprecated by its own crate, or isn't.

## Features

`@feature("name")` ([IR.md §4](IR.md#features-and-deprecation)) names a
group of API a declaration is part of. With `--cargo-features <FILE>`
(library: `GenerateOptions::features(true)`), each is a cargo feature of
the crate the output is compiled in, and the bindings compile under any
set of them:

> An emitted item is gated on the features of every declaration it
> names, and on its own.

```ts
@feature("streams") interface Stream { read(): str; }
@feature("r2") interface R2Object extends Stream { get key(): str; }
@feature("queues")
class Message {
  body(): R2Object;
  attach(to: R2Object | str);
  @feature("retries")
  retry(delay: f64);
}
interface Unfeatured extends R2Object {}
type Body = R2Object | str;
send(m: Message, to: R2Object);
```

```rust
#[cfg(feature = "r2")]
#[wasm_bindgen]
extern "C" {
    /// *This API requires the crate feature `r2`.*
    #[wasm_bindgen(extends = Stream, extends = Object)]
    pub type R2Object;
    /// *This API requires the crate feature `r2`.*
    #[wasm_bindgen(method, getter)]
    pub fn key(this: &R2Object) -> String;
}
#[cfg(feature = "queues")]
#[wasm_bindgen]
extern "C" {
    /// *This API requires the crate feature `queues`.*
    #[wasm_bindgen(extends = Object)]
    pub type Message;
    #[cfg(feature = "r2")]
    /// *This API requires the crate features `queues` and `r2`.*
    #[wasm_bindgen(method)]
    pub fn body(this: &Message) -> R2Object;
    #[cfg(feature = "r2")]
    /// *This API requires the crate features `queues` and `r2`.*
    #[wasm_bindgen(method)]
    pub fn attach(this: &Message, to: &R2Object);
    /// *This API requires the crate feature `queues`.*
    #[wasm_bindgen(method, js_name = "attach")]
    pub fn attach_with_str(this: &Message, to: &str);
    #[cfg(feature = "retries")]
    /// *This API requires the crate features `queues` and `retries`.*
    #[wasm_bindgen(method)]
    pub fn retry(this: &Message, delay: f64);
}
#[cfg(feature = "r2")]
#[wasm_bindgen]
extern "C" {
    /// *This API requires the crate feature `r2`.*
    #[wasm_bindgen(extends = R2Object, extends = Object)]
    pub type Unfeatured;
}
#[cfg(feature = "r2")]
/// *This API requires the crate feature `r2`.*
pub enum Body { R2Object(R2Object), String(String) }
#[cfg(all(feature = "queues", feature = "r2"))]
#[wasm_bindgen]
extern "C" {
    /// *This API requires the crate features `queues` and `r2`.*
    pub fn send(m: &Message, to: &R2Object);
}
```

```toml
[features]
queues = []
r2 = ["streams"]
retries = []
streams = []
```

* **The flag** asks for the gates and names the file the `[features]`
  table is written to, beside the Rust: a fragment for the crate's
  `Cargo.toml`, with every feature the IR states as a key, one stated
  on what has no binding too, and both keys and values sorted, so it is
  the same on every run. A key TOML takes no bare one of is quoted
  (`"v1.2" = []`). The two go
  together, as the gates are written against the table. Without the
  flag the IR's features are ignored and the output is what it is with
  none stated.
* **What an item names** is what the Rust of it names, so the rule
  holds for everything the generator writes and not per kind of
  binding: a type in a signature, in a generic argument
  (`Holder<R2Object>`) or in an `extends`; the type a method or a static
  is on; the import a wrapper calls; the setters a factory or a builder
  calls. An `impl` is gated with what it is of and for, and each of its
  items by what that one names. It is one pass over the generated file:
  an emitter states the features of the member or the object
  constructor an item binds, and no gate.
  * **A name is read from the item's syntax**: a path in a type, an
    expression or a pattern. A variant, a field or a local spelled as a
    featured type is none (`enum BodyKind { Blob, .. }` names no
    `Blob`), and a method is one of the type it is called on: `self`, a
    field, a parameter or a `let` of a stated type, what a call returns.
    Only where none of those says is it one of any type the item names.
  * **An object constructor**'s features are on the factory and the
    builder it makes.
  * **A [constant](#constants)** names no type, a number being none of
    the output's, so it needs its own features and its container's: the
    `impl` that holds a type's constants is gated with the type, and a
    constant of a namespace, a `module` block or an enum's statics
    with the `pub mod` it is in, which is under what everything in it
    needs. Its `pub const` states only what it adds.
  * **A union's expansion** gates each `_with_` variant on the arm it
    takes: `attach_with_str` above needs no `r2`.
  * **An enum the generator declares**, for a union that is read
    ([Unions](#unions)) or for `--error-enum`, is gated on the features
    of all of its arms, as is every binding that names it: the rule is
    of items, and a variant is none. For a union the macro leaves no
    choice, as it expands every variant with its payload whatever
    `#[cfg]` one has. The error enum is plain Rust, and one item with
    its conversions, which match every variant: with `--error-enum`, a
    binding of a typed `throws` needs the feature of every class the
    output throws, whichever it throws itself.
  * **What only bindings call** is there with any of them: a private
    import a wrapper calls, the setter of a `readonly` property, which
    the factory alone calls, the helper a buffer is read through. It is
    under `#[cfg(any(feature = "d1", feature = "r2"))]` of the gates of
    the public items that reach it, and under none where one of those
    has none, so no set of features leaves it unused.
  * **A keyed member**'s key ([Keyed members](#keyed-members)) is there
    with its value's type: `impl MapKey<EventMap> for event_map::Object`
    is gated on `r2`, and `on_typed::<K>` on nothing.
  * **A `_typed` twin**, a mono variant and an associated type's family
    are gated as any item is, by what each names.
* **A declaration that states no feature** and names one that does is
  gated on it, like any item: a class or an interface on the features of
  what it extends (`Unfeatured` above), an alias on its target's, the
  enum of a union on its arms'. It follows through any number of them.
* **A feature enables its parents'.** A type's own feature, the
  innermost it states or is declared inside, enables in the table the features of the types
  it extends: `r2 = ["streams"]`, so `--features r2` is enough for
  `R2Object`. Nothing else is in the table: a feature isn't made to
  enable those of the types its members name, which stay gated on both
  (`body` above).
* **A gate states the least it can.** A feature another of the gate
  enables is left out (`R2Object` is gated on `r2`, not on `streams`
  too), and so is what the item is already inside: a block of imports
  and a `pub mod` are gated on what everything in them needs, and an
  item in one states only what it adds. `body` above is compiled with
  `queues` and `r2`, and states `r2`.
* **The doc** of a gated public item ends with what it needs in full,
  as `web-sys` says it: `*This API requires the crate feature `r2`.*`.
  There is no `#[doc(cfg(..))]`: rustdoc's `doc_auto_cfg`, which a crate
  enables at its root, reads the `#[cfg]`s.
* **A name `cargo` rejects** fails the run with the names it found
  (`` `@feature("a b")`: not a name `cargo` takes for a feature ``). A
  feature starts with a letter, a digit or `_`, and goes on with those,
  `-`, `+` and `.`. `default` fails it too, being the feature `cargo`
  enables with none asked for. The IR takes any name, and so does the
  generator without the flag.
* **A lib's features are its own.** A feature on a declaration of a
  `with` lib isn't read, and a path into another crate (`js_sys`,
  `web_sys`, an `--external`) is gated on nothing: that crate's own
  features, if it has any, are its `Cargo.toml`'s to enable.
* **A type read through** names nothing in Rust: an alias with no item
  of its own and a literal enum bound as its values state a feature that
  gates nothing.

## Producer options and warnings

What the producer decides reaches Rust only as the IR, and
[LOWERING.md](LOWERING.md) specifies it: its options
(`--strict-nullable`, `--annotate`, `--attr`, `--provides`, `--root`), how
declarations merge and resolve, type-level evaluation, and the
[warnings](LOWERING.md#ir-lowering-warnings) of what it reads less
precisely than the TypeScript says. The generator takes none of those
options and repeats none of those warnings.

* A member, property, index signature or construct signature the
  producer dropped has no Rust binding, and its warning is printed
  whether or not `--export` selects its declaration. A binding the Rust
  generator skips that wasn't dropped there has the generator's own
  warning (`no binding for` the type it couldn't state). An overload set of which only some
  were dropped binds the rest.
* A value the producer renamed beside a type of its name
  (`@js(name = "Cloudflare") get cloudflare()`) binds as any other: a
  static is named for its JS name in snake case, with `js_name` where
  they differ.
