# Conventions: TypeScript → Rust

This document is the canonical reference for how `ts-gen` translates
TypeScript declarations into `wasm-bindgen` Rust bindings. It covers the
patterns we handle, what they emit, and the rules behind each translation.

Conventions are listed roughly from simplest to most complex. New
conventions belong here first; tests and codegen come second. Keep the file
in sync with the snapshot fixtures (`tests/fixtures/*.d.ts` paired with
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
* [Naming conversion](#naming-conversion)
* [JS-name collisions with `js_sys` glob imports](#js-name-collisions-with-js_sys-glob-imports)
* [Classes](#classes)
* [Interfaces (class-like vs dictionary)](#interfaces-class-like-vs-dictionary)
* [Dictionary builders](#dictionary-builders)
* [Anonymous interface synthesis](#anonymous-interface-synthesis)
* [Discriminated unions](#discriminated-unions)
* [`var X: { new(...): T }` patterns](#var-x--new-t-patterns)
* [Module-scoped constructor variables](#module-scoped-constructor-variables)
* [Signature flattening](#signature-flattening)
* [Methods + the `try_<name>` companion](#methods--the-try_name-companion)
  * [`--fallible` — single `Result` form](#--fallible--single-result-form)
  * [`never` returns keep only the catching form](#never-returns-keep-only-the-catching-form)
  * [`toString()` is `Display`](#tostring-is-display)
* [`Promise<T>` returns become `async fn`](#promiset-returns-become-async-fn)
* [`@throws` JSDoc → typed error](#throws-jsdoc--typed-error)
* [`@tw-abi` JSDoc → Rust scalar](#rust-jsdoc--rust-scalar)
* [`--annotate` side files](#--annotate-side-files)
* [`--attr` annotations](#--attr-annotations)
* [Subtyping LUB across unions](#subtyping-lub-across-unions)
* [Module declarations and namespace nesting](#module-declarations-and-namespace-nesting)
* [Type aliases and `export { X as Y }`](#type-aliases-and-export--x-as-y-)
* [String and numeric enums](#string-and-numeric-enums)
* [Type-level evaluation](#type-level-evaluation)
* [Multiple-context name resolution](#multiple-context-name-resolution)
* [Duplicate identifiers](#duplicate-identifiers)
* [External type mapping and web platform defaults](#external-type-mapping-and-web-platform-defaults)
* [`--provides` results](#--provides-results)
* [IR lowering warnings](#ir-lowering-warnings)

---

## Primitive types

| TypeScript                      | Rust                       |
| ------------------------------- | -------------------------- |
| `string`                        | `String` / `&str`          |
| `number`                        | `f64`                      |
| `boolean`                       | `bool`                     |
| `bigint`                        | `BigInt`                   |
| `symbol` / `unique symbol`      | `Symbol`                   |
| `void`                          | `()` (or omitted from sig) |
| `undefined`                     | `Undefined`                |
| `null`                          | `()`                       |
| `any` / `unknown`               | `JsValue`                  |
| `never`                         | `JsValue`                  |
| `object`                        | `Object`                   |

`String` vs `&str` (or `Object` vs `&Object` etc.) is chosen by argument
position vs return position. Argument-position container types are
borrowed by reference; return-position container types are owned.

`never` is dropped from a union, so a merged `value: T` /
`value?: never` property reads as `Option<T>` and is set with `&T` (see
[Optional and nullable types](#optional-and-nullable-types)). A callable
returning `never` binds only its catching form, typed `()` (see
[`never` returns](#never-returns-keep-only-the-catching-form)).

TypeScript's built-in `PropertyKey` is recognised without a declaration
and lowers exactly like `string | number | symbol`.

## Optional and nullable types

`null` and `undefined` are ordinary union members in the IR, as in
TypeScript. Every union is built through one constructor that keeps it
in a canonical form: nested unions are flattened (a read also resolves
the union aliases it names, [to their members](#union-aliases-flatten-into-the-read)),
repeats are dropped, `void`
inside a union is `undefined`, value members keep their source order
and the empties come last, `null` before `undefined`. A union of one
value and an empty is still a union, so `T | null`, JSDoc `?T` and
`T?` are all `T | null`, and `null | undefined` is a union of the two
empties. Optionality is a property of the declaration, not the type:
`x?: T` and `f(x?: T)` record `optional` beside a plain `T`, and a
parameter with a default initializer (`f(x = 1)`) is optional too.

The IR states which empties a position admits, in three forms, and
Rust follows them with no setting of its own. The producer's
`--strict-nullable` (the CLI flag of the same name) decides only how
`T | null | undefined` lowers:

| TS                                   | IR (default)    | IR (`--strict-nullable`) |
| ------------------------------------ | --------------- | ------------------------ |
| `T \| undefined`, `x?: T`            | `T?`            | `T?`                     |
| `T \| null`                          | `T!`            | `T!`                     |
| `T \| null \| undefined`, `x?: T \| null` | `T?`     | `T?!`                    |

By default either empty is valid TypeScript there, so a write passes
`undefined`; strict keeps the two apart. Lowering then picks a carrier
for each top-level position by direction. A read of `T!` takes the
flexible `Option<T>`, as one of `T?` does, which reads
`null` and `undefined` alike as `None` (wasm-bindgen#5428), where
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
`catch` `Result` included), the awaited value of an async function and
a [named union alias](#named-union-aliases) read whole are reads:
`T | null`, `T | undefined` and, by default, `T | null | undefined` are
all `Option<T>`; the strict IR's `T?!` reads as `Option<Nullable<T>>`,
so a caller that must tell a received `null` from a received `undefined`
(a Node-style `lookup(): string | null | undefined` returning `null` for
an unknown key) gets each state as itself. A read admits `undefined`
when its type does or when its declaration is optional, so `x?: T` reads
as `Option<T>` and `x?: T | null` as `x?: T | null | undefined` does,
for instance and static properties alike. `null |
undefined` with nothing else holds no value but an empty, which the IR
reads as `any`, so it is a bare `JsValue` like the top type. A read whose type
erases to `JsValue` (a union with no useful bound, an unresolved name)
takes the same carrier when it admits an
empty (`Option<JsValue>`, `Option<Nullable<JsValue>>` for `T?!`), so an
absent field or a stored `null` reads as `None` there too. The top type is the one exception: `any` and `unknown`
are the IR's `Any`, which holds `undefined` and `null` in-band
(`is_undefined`, `is_null`). TypeScript itself erases a `| null` or
`| undefined` on them, as the IR does, and an `Option` would only fold
what the `JsValue` already tells apart, so `x?: any` (the IR's `Any?`,
the `?` being the member's), `any | null` and
`unknown | null | undefined` stay a bare `JsValue`.

| TS                                  | Rust read                                       |
| ----------------------------------- | ----------------------------------------------- |
| `get(key): Promise<R2ObjectBody \| null>` | `async fn get(..) -> Result<Option<R2ObjectBody>, JsValue>` |
| `get(key): Promise<string \| null>` | `async fn get(..) -> Result<Option<String>, JsValue>` |
| `f(): Promise<number \| undefined>` | `async fn f() -> Result<Option<f64>, JsValue>`  |
| `f<T>(): Promise<T \| null>`        | `async fn f<T>() -> Result<Option<T>, JsValue>` |
| `lookup(): string \| null \| undefined` | `fn lookup() -> Option<String>`, strict `Option<Nullable<String>>` |
| `readonly x?: string \| null`       | `fn x(&self) -> Option<String>`, strict `Option<Nullable<String>>` |
| `x?: A & B` (erased)                | `fn x(&self) -> Option<JsValue>`                |
| `x: (A & B) \| null` (erased)       | `fn x(&self) -> Option<JsValue>`                |
| `x?: any`, `x?: unknown \| null`    | `fn x(&self) -> JsValue`                        |
| `deserializeAttachment(): any \| null` | `fn deserialize_attachment(&self) -> JsValue` |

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

### Writes

Function, method and constructor arguments, setters, builder methods and
factories expand the union instead: each empty is an arm, so a call never
spells `f(null, undefined, x)`. The arms are the IR's: `T!` gives
a `null` arm, and a `T?` omission. By default `T | null | undefined` is
`T?`, so it has no `null` arm: `f(x?: T | null)` gives `f()` and
`f_with_x(x: &T)`, and passing `undefined` stands for either empty. A
setter keeps its `null` arm in either mode, as below.

* `null` gets a variant of its own with no argument for that position:
  `f(x: T | null)` gives `f(x: &T)` and `f_with_null()`. A variant
  passing only `null` never takes the bare name, which would read as
  omitting the argument: `f(x: null)` gives `f_with_null()` alone, and
  `f(a: null, b: null)` `f_with_a_null_and_b_null()`.
* `undefined` is absence. A parameter is omittable when it is optional,
  or when it is trailing and its type admits `undefined` (so a required
  trailing `x: T | undefined` expands like `x?: T`). Trailing-ness
  follows the omission chain: a parameter is trailing when every
  parameter after it can be omitted too. An omittable parameter drops
  `undefined` from its value arms, which take the plain type; one that
  cannot be omitted keeps `Option<T>`.
* An omitted parameter is only expressible at the end of a call. Where
  an omittable parameter is followed by another argument in the same
  variant (a value, or the `null` of a later parameter's `null` arm; a
  trailing variadic, which can be empty, does not count), its
  first arm takes `Option<T>` instead, `None` passing `undefined`, so one
  binding serves both the value and the default:
  `toLocaleString(locales?: string | string[], options?: Opts)` gives
  `to_locale_string_with_str_and_options(locales: Option<&str>, options)`,
  and `to_locale_string(undefined, options)` is
  `to_locale_string_with_str_and_options(None, options)`. Only the first
  arm of the parameter's fan-out takes the `Option` (the slice arm stays
  `&[String]`), so no two bindings make the same call. The variant keeps
  its name, and replaces nothing: before, the default could not be passed
  at all. A trailing omittable parameter is still omitted. A
  parameter's `null` arm stays as it is (`f(a?: T | null, b?: U)` gives
  `f_with_a_and_b(a: Option<&T>, b)` beside `f_with_null_and_b(b)`), and
  a parameter admitting only `null` keeps its `null` arm, with no
  `Option`. The `Option` is left out where `None` would leave something
  to infer or nothing to add: an arm naming a type parameter, a literal
  arm, and `any` or `unknown`, whose `&JsValue` takes `undefined` itself.
  A variant that then coincides with another overload's (`f(a?: T, b?: U)`
  beside `f(a: T | undefined, b: U)`) is one binding.
* A setter or builder method expresses `undefined` by not being called,
  so `x?: T`, `x?: T | undefined` and `x: T | undefined` all give
  `set_x(&T)`. Its `null` is a write, not an omission: a setter not
  called writes nothing, where an omitted argument still passes the
  `undefined` that stands for `null`. So a setter takes its property's
  type less `undefined`, the same by default and under
  `--strict-nullable`: `x?: T | null`, `x?: T | null | undefined` and
  `x: T | null | undefined` all give `set_x(&T)` and
  `set_x_with_null()`, and the builder `.x(&T)` and `.x_with_null()`. A
  setter whose only arm is `null` is `set_x_with_null()`, by the rule
  above.

| TS                                  | Write variants                                                       |
| ----------------------------------- | -------------------------------------------------------------------- |
| `f(x: T \| null)`                   | `f(x: &T)`, `f_with_null()`                                          |
| `f(x: T \| undefined)`              | `f()`, `f_with_x(x: &T)`                                             |
| `f(x?: T \| null)`                  | `f()`, `f_with_x(x: &T)`; strict adds `f_with_null()`                |
| `f(x: string \| number \| null \| undefined)` | `f()`, `f_with_str(x: &str)`, `f_with_f64(x: f64)`; strict adds `f_with_null()` |
| `f(a: T \| undefined, b: number)`   | `f(a: Option<&T>, b: f64)`                                           |
| `f(a: T \| undefined, b?: number)`  | `f()`, `f_with_a(a: &T)`, `f_with_a_and_b(a: Option<&T>, b: f64)`    |
| `f(a?: T, b?: U \| null, c?: V)`    | `f()`, `f_with_a(a: &T)`, `f_with_a_and_b(a: Option<&T>, b: &U)`, `f_with_a_and_null(a: Option<&T>)`, `f_with_a_and_b_and_c(a: Option<&T>, b: Option<&U>, c: &V)`, `f_with_a_and_null_and_c(a: Option<&T>, c: &V)` |
| `f(a?: string \| string[], b?: U)`  | `f()`, `f_with_str(a: &str)`, `f_with_slice(a: &[String])`, `f_with_str_and_b(a: Option<&str>, b: &U)`, `f_with_slice_and_b(a: &[String], b: &U)` |
| `x?: T` (setter)                    | `set_x(&T)`                                                          |
| `x?: T \| null` (setter)            | `set_x(&T)`, `set_x_with_null()`                                     |
| `x: T \| null \| undefined` (setter) | `set_x(&T)`, `set_x_with_null()`                                   |
| `x?: T \| null` (builder)           | `.x(&T)`, `.x_with_null()`                                           |
| `f(x: null)`                        | `f_with_null()`                                                      |
| `x?: null` (setter)                 | `set_x_with_null()`                                                  |

* **Argument position**: after the `null` arm is split off, an
  `undefined` that cannot be omitted is `Option<&T>` around the borrowed
  form (`Option<f64>`, `Option<ModeKind>` for an enum, `Option<&[f64]>`
  keeping its slice mode). When `T` is a type parameter it is taken by
  value (`Option<T>`): the macro cannot borrow a generic. A `JsValue`
  inner (`any | null`) collapses to `&JsValue` and has no `null` arm, as
  `JsValue::NULL` is the empty. Union inners fan out as usual and the
  `null` arm sits beside them (`new_with_str(body: &str)`,
  `new_with_blob(body: &Blob)`, `new_with_null()`), so
  `Response(body?: BodyInit | null)` gives `new()`, `new_with_str`, ...
  and `new_with_null()`.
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
* **A required `x: T | undefined` is written as `x?: T` is**: through
  the builder or setter. Leaving the property unset is one of its
  values, so it is not a factory argument. A required
  `x: null | undefined` has `null` as the one value to write, which the
  IR's constructor fills (`x = null`): each factory writes it, and the
  builder has no method for it.
* A discriminated-union branch whose property is required in one
  branch and optional in another has a merged setter of the optional
  shape; the branch factory keeps the branch's own type (a `null` branch
  calls `set_x_with_null()`; see
  [Per-branch required fields](#per-branch-required-fields-in-discriminated-unions)).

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

`--strict-nullable` (library: `ts_gen::lower::Options::strict_nullable`)
is the producer's: it lowers `T | null | undefined` and `x?: T | null` to `T?!`
rather than `T?` (see [the table above](#optional-and-nullable-types)).
Rust reads the IR it is given, so the flag changes exactly the positions
admitting both empties, and every name besides their `null` arms:

| TS                                        | Default                    | `--strict-nullable`              |
| ----------------------------------------- | -------------------------- | -------------------------------- |
| `get(): string \| null`                   | `Option<String>`           | the same                         |
| `lookup(): string \| null \| undefined`   | `Option<String>`           | `Option<Nullable<String>>`       |
| `readonly x?: string \| null`             | `Option<String>`           | `Option<Nullable<String>>`       |
| `x?: (A & B) \| null` (erased)            | `Option<JsValue>`          | `Option<Nullable<JsValue>>`      |
| `f(x: string \| null)` (write)            | `f(&str)`, `f_with_null()` | the same                         |
| `f(x?: string \| null)` (write)           | `f()`, `f_with_x(&str)`    | adds `f_with_null()`             |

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

`T[]`, `Array<T>` and `ReadonlyArray<T>` are the same TypeScript type
and lower identically, to a Rust-idiomatic sequence at the top level;
`ArrayLike<T>` is the distinct TS type that stays the `Array<U>`
handle, for callers who want to pass a JS array reference with no
element-wise materialisation (a bare `Array` does too):

* **Argument position** → `&[T]`, which JS receives as a plain `Array`
  (see [slice modes](#slice-modes)).
* **Return position** → `Vec<T>`.

wasm-bindgen has both a slice and a `Vec` ABI for Rust-native `String`,
`f64` and `bool` elements and for JS handles. So an element that
resolves, through aliases, unions and [enums](#string-and-numeric-enums),
to a string, number or boolean keeps its return-position form; every
other element takes its inner-position handle form:

| TypeScript element           | Slice / Vec element    |
| ---------------------------- | ---------------------- |
| `number`, `1 \| 2`           | `f64`                  |
| `string`, `"a" \| "b"`       | `String`               |
| `Foo` (named JS / Rust type) | `Foo`                  |
| `any` / `unknown`            | `JsValue`              |
| `boolean`                    | `bool`                 |
| `T \| null`                  | `JsNullable<U>`        |
| `T[]`                        | `Array<U>`             |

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

A union element with no common supertype erases to `JsValue`. Under
[per-monomorphization](#per-monomorphization) it takes its
[dynamic-union enum](#erased-return-position-unions-become-dynamic-union-enums)
instead, read or written, so a list mixes its arms. A
[named union alias](#named-union-aliases) that would erase is its own
enum there (`type Part = Mark | string` gives `&[PartKind]`), read where
its arms can be told apart. An element admitting
`null` reads in `Option` and is written in `Nullable`, which crosses as
`null`. A union of literals alone takes its enum too, declared or
anonymous, so a getter reads what its setter writes. Without the flag it
crosses as its primitive.

```ts
declare function marks(): (Mark | string)[];
declare function describe(values: (Mark | string | null)[]): string;
```

```rust
pub fn marks() -> Vec<MarkOrStr>;
pub fn describe(values: &[Nullable<MarkOrStr>]) -> String;

pub enum MarkOrStr {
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

ts-gen never emits the view: a generated binding cannot assert that a
callee neither retains the buffer nor re-enters wasm. The TS type picks
the copy shape instead:

* A `T[]` parameter is a plain JS `Array` the callee may keep, so a
  slice of numbers (`&[f64]` or `Option<&[f64]>`)
  gets `slice = "array"`, after resolving aliases, literal unions and
  numeric enums. Under per-monomorphization a literal union or enum is
  [the element itself](#array-and-slice-types), a slice of the enum,
  which takes no mode.
* Under [per-monomorphization](#in-scope-generic-type-parameters), a
  `T[]` whose element is a type parameter gets `slice = "array"` too:
  wasm-bindgen resolves the mode per instantiation, so `T = f64` reaches
  JS as an `Array` rather than a view, and `array` fits every
  non-numeric `T`, which reaches JS as a fresh `Array` anyway.
* A typed slice from a typed array, alone or in a
  [typed-array union](#typed-array-unions), gets `slice = "copy"`.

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

A `{@slice view|array|copy}` inline tag in a `@param` description (or
in a property's JSDoc, for its setter value) selects the mode for that
parameter, overriding the inferred one where the lowering is
slice-shaped:

```ts
/**
 * @param data {@slice view} the queue copies the data before returning
 */
writeBuffer(offset: number, data: Uint8Array | number[]): void;
```

```rs
pub fn write_buffer(this: &GPUQueue, offset: f64, data: &Uint8Array);
pub fn write_buffer_with_slice(this: &GPUQueue, offset: f64, #[wasm_bindgen(slice = "copy")] data: &[u8]);
pub fn write_buffer_with_data_slice(this: &GPUQueue, offset: f64, #[wasm_bindgen(slice = "view")] data: &[u8]);
```

The view is an overload of its own in the IR (`data: *u8[]` beside
`data: u8[]`, IR.md §11), so it is a binding of its own, which its
parameter names apart from the copy.

`view` is the author asserting, as a fact about the host API, that the
callee neither retains the buffer past the call nor re-enters wasm —
ts-gen never infers it, and emits it explicitly rather than as the
bare default so the assertion is greppable in generated code.

`{@slice mut view}` asserts the same, and that the callee writes into the
view, so the slice is `&mut [T]` and the writes land in it:

```ts
/** @param buf {@slice mut view} filled by the host */
fillView(buf: Uint8Array): void;
```

```rs
pub fn fill_view(buf: &Uint8Array);
pub fn fill_view_with_slice(#[wasm_bindgen(slice = "copy")] buf: &[u8]);
pub fn fill_view_with_buf_slice(#[wasm_bindgen(slice = "view")] buf: &mut [u8]);
```

A `view` without `mut` is a shared `&[T]`, which the callee must only
read. An unshared `mut view` has no atomics form: a copy's writes would
never reach the slice, so it's emitted only without
`target_feature = "atomics"`.

A property retains its value, so a view could outlive the call that set
it: on a property's setter, `view` reads as `copy`, with a warning, as
the IR offers only the setter's copy.

A bare typed array has the element slice (`&[u8]`), the "Rust callers
hold native bytes here" form, as a `_with_slice` copy beside the typed
array's handle with no hint at all — the same shape a `TypedArray |
number[]` union produces. `copy` there changes nothing, and `view` adds
the view beside that copy, named by its parameter
(`_with_<param>_slice`).

A typed array with an `ArrayBuffer` argument (`Uint8Array<ArrayBuffer>`)
is TS 5.7+'s spelling of a WebIDL buffer without `[AllowShared]`: the
callee rejects a view of a `SharedArrayBuffer`. An atomics build's wasm
memory is shared, so a `view` there is emitted twice, a view for builds
without `target_feature = "atomics"` and a fresh copy for atomics builds.
The bare form defaults to `ArrayBufferLike`, which accepts shared memory,
so its view stays as is.

```ts
/** @param data {@slice view} */
digest(data: Uint8Array<ArrayBuffer>): void;
```

```rs
pub fn digest(data: &Uint8Array);
pub fn digest_with_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]);
#[cfg(not(target_feature = "atomics"))]
pub fn digest_with_data_slice(#[wasm_bindgen(slice = "view")] data: &[u8]);
#[cfg(target_feature = "atomics")]
pub fn digest_with_data_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]);
```

The split is on the whole function because wasm-bindgen doesn't evaluate
a `cfg_attr` on a parameter.

The tag is stripped from the rendered doc comment. A hint whose
parameter's lowering isn't slice-shaped is dropped by shape, the same
rule wasm-bindgen applies to an inherited mode (which is what lets one
hint cover a union whose typed-array handle overload isn't a slice).
An unknown mode or parameter name warns and is ignored.

### Typed-array unions

`TypedArray | number[]` (or `bigint[]` with `BigInt64Array` /
`BigUint64Array`) is how wasm-bindgen declares a numeric slice
argument, and how libraries accept either form. The IR states an
overload for each (`take(values: Uint8Array)`, `take(values: u8[])`),
and Rust binds them in that order: the typed array's handle first, then
the array alternative as a slice of the typed array's element, tagged
`#[wasm_bindgen(slice = "copy")]` so JS receives a fresh typed array it
owns rather than a view of linear memory (which would dangle if the
callee retained it or memory grew during the call). A `bigint[]` is one
more, a slice of `BigInt`, which its parameter names apart.

```ts
function take(values: Uint8Array | number[]): void;
function take64(values: BigInt64Array | bigint[]): void;
```

```rs
pub fn take(values: &Uint8Array);
pub fn take_with_slice(#[wasm_bindgen(slice = "copy")] values: &[u8]); // a fresh `Uint8Array`
pub fn take64(values: &BigInt64Array);
pub fn take64_with_slice(#[wasm_bindgen(slice = "copy")] values: &[i64]); // a fresh `BigInt64Array`
pub fn take64_with_values_slice(values: &[BigInt]);
```

`Uint8ClampedArray | number[]` doesn't pair in the IR, which has it as
a union of the two, so its array is the plain `Array` of numbers:

```ts
function fill(data: Uint8ClampedArray | number[]): void;
```

```rs
pub fn fill(data: &Uint8ClampedArray);
pub fn fill_with_slice(#[wasm_bindgen(slice = "array")] data: &[f64]);
```

The pairing is the IR's (IR.md §11): it applies after aliases and
optional parameters are flattened, and to a generic member such as
`Uint8Array<ArrayBuffer>`. A trailing `undefined` is omission and `null`
is an arm of its own. Where `undefined` cannot be omitted the slice
keeps it (`Option<&[u8]>`). `Uint8Array | Uint8ClampedArray | number[]`
pairs as the `Uint8Array` slice, with the `Uint8ClampedArray` a handle
overload of its own. `Float16Array` has no Rust slice and doesn't pair.
Modes are per-argument, so a `string[]` or `number[]` parameter in the
same overload doesn't affect the typed slice.

The IR states the pair as two overloads, the typed array and its copy
(`take(values: Uint8Array)` and `take(values: u8[])`), for every typed
array with an element type (IR.md §11), so not `Uint8ClampedArray`. A
parameter reads through an alias that holds an array beside the typed
array to do so: `take(values: Uint8List)` with `type Uint8List =
Uint8Array | number[]` lowers to the same two, with a `{@slice view}`
hint's view, also beside `null` or other arms, and a setter's value
does the same. A read of the alias is still its enum. An alias without
an array arm is
taken as [any other](#named-union-aliases): `type Bytes = Uint8Array |
string` is passed whole. One that holds a `Float16Array` keeps its enum
too, `union`, since Rust has no `f16` slice to bind its copy by.

A bare typed array has the copy too, as the IR states one for it
(`f(data: Uint8Array)` is `f(&Uint8Array)` and `f_with_slice(&[u8])`),
and so does a property's setter and its builder method (`bytes?:
BigUint64Array` is `set_bytes(&BigUint64Array)` and
`set_bytes_with_slice(&[u64])`).
A bare `bigint[]` stays `&[BigInt]` / `Vec<BigInt>`, like a scalar
`bigint`. A `Vec<i64>` return would silently wrap values beyond 64
bits, and the argument matches it so a getter's value can be passed
back to the setter.

### Typed-array buffer arguments

Since TS 5.7 the typed arrays, `DataView` and `ArrayBufferView` are
generic over their buffer (`Uint8Array<ArrayBuffer>`,
`Float64Array<ArrayBufferLike>`). The js-sys types aren't, so the
argument is dropped in every position without a warning, and
`Uint8Array<ArrayBuffer>` lowers exactly like `Uint8Array`.

### Buffers

`ArrayBuffer | ArrayBufferView`, however it's spelled (`BufferSource`
included) and whatever else the union holds, is how a JS API says
"bytes": the IR's `buffer` (IR.md §11). Per-monomorphization it is one
argument, `impl js_sys::BufferSourceLike`, suffixed `_with_buffer` beside
other alternatives. Bytes (`&[u8]`, `Vec<u8>`) and every buffer class
(`ArrayBuffer`, each typed array, `DataView`, owned or borrowed) cross
through the one import, a class as itself:

```ts
function digest(data: BufferSource): Promise<ArrayBuffer>;
function put(key: string, value: string | ArrayBuffer | ArrayBufferView): void;
function join(parts: BufferSource[]): Blob;
```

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
and the bytes, not `impl Into<BufferSource>`:

```rs
pub async fn digest(data: &ArrayBuffer) -> Result<ArrayBuffer, JsValue>;
pub async fn digest_with_typed_array(data: &Object) -> Result<ArrayBuffer, JsValue>;
pub async fn digest_with_slice(#[wasm_bindgen(slice = "copy")] data: &[u8]) -> Result<ArrayBuffer, JsValue>;
```

The alias's own enum has the `buffer`'s arms in the IR's order, the
`ArrayBuffer` first, however the alias writes them: `type BufferSource =
ArrayBufferView | ArrayBuffer` is `pub enum BufferSource {
ArrayBuffer(ArrayBuffer), Object(Object) }`.

A named union that holds the buffer beside other arms (`type Body =
string | ArrayBuffer | ArrayBufferView`) is a union in the IR and keeps
it without the flag ([`impl Into<Body>`](#named-union-aliases)).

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
classes:

```ts
function read(key: string): ArrayBuffer | ArrayBufferView | undefined;
```

```rs
pub fn read(key: &str) -> Option<Vec<u8>>;
pub fn read_js_buffer(key: &str) -> Option<Buffer>;
```

This is a function's, method's or getter's own result, under `Option`,
`Result` and `async`. A `buffer` inside a list, another union's enum or
a `Promise<T>` handle stays the two classes.

## Function types

A function type lowers to wasm-bindgen's typed `Function<fn(P…) -> R>`,
with parameters and return in their inside-generic forms (`Number`,
`JsString`, `Boolean`, `Undefined` for `void`), borrowed in argument
position:

```ts
onTick(callback: (tick: number, label: string) => boolean): void;
```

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

Parameters beyond the eighth are dropped from the typed form.

## Outer-type ABI fan-out

Some Rust-idiomatic outer-type lowerings imply a copy across the
Wasm boundary for large data:

* `&str` arguments incur a UTF-8 conversion vs the JS-side
  `String`/`JsString` representation.
* `&[String]` / `&[f64]` arguments are copied into a JS `Array`
  (`&[f64]` via `slice = "array"`).

Rather than emit dual variants for every callable, ts-gen
**defers to the TS author** to pick the form. Each ABI choice
is exposed as a distinct TS spelling:

| TS arg form        | Rust arg-pos       | Rust return-pos | Notes                                  |
| ------------------ | ------------------ | --------------- | -------------------------------------- |
| `string`           | `&str`             | `String`        | Idiomatic Rust; UTF-8 copy on boundary |
| `String`           | `&JsString`        | `JsString`      | Zero-copy JS handle                    |
| `T[]` / `Array<T>` / `ReadonlyArray<T>` | `&[T]` | `Vec<T>` | Idiomatic Rust slice / owned vec |
| `ArrayLike<T>`     | `&Array<U>`        | `Array<U>`      | Zero-copy JS array handle              |

Where `U` is the element's inner-position lowering (`JsString`
for `string`, `Number` for `number`, `Foo` for a named ref).

Writing `String` (the JS wrapper class) gets `&JsString`; writing
`string` (the primitive) gets `&str`. Likewise `ArrayLike<T>` (a
genuinely wider type) gets the JS-array reference form, while the
array types themselves get the Rust slice form — `Array<T>` and
`T[]` are one TS type, so their spelling carries no intent. The TS
spelling controls the choice 1:1 — no fan-out, no duplicate
variants.

Other arg lowerings are independent of this rule:

* `&Foo` / `&Uint8Array` / `&Headers` — already JS references.
* `bool` / `f64` / `i64` — pass-by-value primitives.

### Why TS-spelling control rather than fan-out

An earlier design emitted both `&str` and `&JsString` variants
of every `string`-taking callable (`new_with_body` plus
`new_with_js_string`), letting the *caller* pick at the call
site. That doubled the API surface for every fan-out-eligible
arg and cartesian-multiplied when combined with union
expansion — a 13-required-field dict (Cloudflare worker-types'
`AIGatewayHeaders`) ballooned to 279,936 variants. Deferring to
the TS author keeps each callable's surface compact and makes
the binding's perf characteristics part of the TS contract.

## Property accessors

```ts
interface Foo {
  readonly bar: string;
  baz: number;
}
```

emits:

```rust
#[wasm_bindgen(method, getter)]
pub fn bar(this: &Foo) -> String;

#[wasm_bindgen(method, getter)]
pub fn baz(this: &Foo) -> f64;
#[wasm_bindgen(method, setter)]
pub fn set_baz(this: &Foo, val: f64);
```

`readonly` properties get a getter only. Non-readonly properties get both;
the setter is named `set_<snake_case>`.

## Naming conversion

* JS `camelCase` / `PascalCase` identifiers → Rust `snake_case` for fns,
  `PascalCase` for types.
* The statics that `declare const` / `let` / `var` lower to keep the
  same `snake_case` conversion (`caches` → `pub static caches`), with
  `#[allow(non_upper_case_globals)]` on the item; wasm-bindgen applies
  the attribute to the expanded static.
* A redeclared static (`declare var console` in several input files) is
  emitted once, from its first declaration, including that declaration's
  doc comment. The same name under different `module = "..."` specifiers
  or `js_namespace`s (`Ns.x` and `ns.x`, which share `mod ns`) is a
  distinct binding.
* Distinct JS names that collide after conversion and sanitisation are
  numbered. The name goes to the JS name spelled the same in Rust, then
  to one that only changes case, then to one that loses or spells out
  characters, and within each of those to the first declared. So `ajax`
  keeps `ajax` and `$ajax` becomes `ajax_2` in either order, and
  reordering a `.d.ts` only renames bindings within one of those groups.
  A declared name also outranks a derived one: a method `try_count()`
  keeps its name, and `count()`'s fallible variant becomes `try_count_2`.
  * Free functions and statics share their module's value namespace: a
    function `foo_bar` and statics `fooBar` and `FOO_BAR` become
    `foo_bar`, `foo_bar_2` and `foo_bar_3`.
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
    builder method. A method's derived names (`try_new`, `new_with_x`)
    can clash more than once, so a method `new()` is numbered `new_2`.
  * Instance and static members share one extern block, and an instance
    member keeps its name whatever the declaration order: a static named
    like one takes `_static`, MDN's spelling for the same clash.
    `Response.json(data)` → `json_static(data)` /
    `json_static_with_init(data, init)` beside `response.json()` →
    `json(this)`, and a `static readonly ok` beside an instance `ok` →
    `ok_static()`.
  * A parameter can't shadow a static (E0530), so one named like a static
    in scope, including one a namespace's module imports from its parent,
    takes a trailing underscore (`url_`). So does a dictionary helper's
    parameter named like its `inner` local. wasm-bindgen's expansion and
    the dictionary helpers bind some names themselves (`val`, `inner`,
    `value`, …), so a static with one of those takes the underscore instead
    (`val_`, with `js_name = "val"`).
  * A parameter list numbers without the underscore (`a` and `$a` give
    `a` and `a2`), since wasm-bindgen's generated code names the ABI
    parts of a parameter `a` `a_1` to `a_4`.
* Reserved Rust keywords in fn, method, and accessor names get a trailing
  underscore (`type()` → `type_`). Elsewhere (parameters, variables) they
  are emitted as raw identifiers (`r#type`, `r#loop`), except `self`,
  `Self`, `super`, and `crate`, which cannot be raw and become `self_` etc.
* Names that are not valid Rust identifiers are sanitised (`0` → `_0`,
  `$public` → `public`, `@cf/openai/whisper` → `cfopenaiwhisper`).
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
  ident differs from its JS name (`$Store` → `Store`, or a collision rename
  like `Global_`) they carry `js_class = "<js name>"`, and inside a
  namespace they repeat `js_namespace`.

## JS-name collisions with `js_sys` glob imports

The generated preamble does `use js_sys::*;`, which brings every `js_sys`
type into scope. A locally declared type with a colliding name (e.g.
`WebAssembly.Global` vs `js_sys::Global`) would be ambiguous at every
reference. We resolve this by:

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
`RUST_PRELUDE_RESERVED` in `wasm-bindgen/src/typemap.rs`) is suffixed the same
way. It is not re-exported, since `pub use Result_ as Result;` would
shadow the prelude `Result` again, so consumers write `Result_`.

## Classes

```ts
class Greeter {
  constructor(name: string);
  greet(): string;
}
```

emits a `pub type Greeter;` plus method bindings inside an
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

`abstract` classes skip the constructor (you can't `new` an abstract
class).

## Interfaces (class-like vs dictionary)

Interfaces are classified by shape (see `parse/classify.rs`):

* **Class-like** — has methods, used as a type: emit `pub type Foo;` plus
  member bindings, just like a class. No constructor.
* **Dictionary** — properties only, no methods, used as an options bag:
  emit `pub type Foo;` plus a Rust-side `new()` factory and (usually) a
  fluent builder. Setters/getters are still emitted as wasm-bindgen
  bindings, the builder just calls them. See [Dictionary builders](#dictionary-builders).

Multiple interface declarations with the same name + module context merge:
their members union, their `extends` lists merge. An interface also merges
into a same-named class; two classes, or an interface and a type alias or
enum, don't (see [Duplicate identifiers](#duplicate-identifiers)). As in
TypeScript, a method's overloads accumulate across the merged declarations
(see [signature flattening](#signature-flattening)), while a property,
getter or setter declared again stays one binding.

### Optional methods

TypeScript takes `element?(e: Element): void` and
`element?: (e: Element) => void` one for the other, and an interface whose
methods are all optional reads the second way: each is an optional
property of function type, so the interface is a dictionary a caller
builds with the functions it has.

```ts
interface Handlers {
  chunk?(chunk: Chunk): void | Promise<void>;
  end?(): void;
  label?: string;
}
```

```rust
#[wasm_bindgen(method, getter)]
pub fn chunk(this: &Handlers) -> Option<Function<fn(Chunk) -> JsOption<Promise<Undefined>>>>;
#[wasm_bindgen(method, setter)]
pub fn set_chunk(this: &Handlers, val: &Function<fn(Chunk) -> JsOption<Promise<Undefined>>>);

impl HandlersBuilder {
    pub fn chunk(self, val: &Function<fn(Chunk) -> JsOption<Promise<Undefined>>>) -> Self;
    pub fn end(self, val: &Function<fn() -> Undefined>) -> Self;
    pub fn label(self, val: &str) -> Self;
}
```

An inline object type reads the same way (`{ write?(chunk: string): void }`
is a dictionary). The methods stay methods to call:

* beside a required method, a construct signature, or under a parent
  with either: the interface is an object to call through, whose method
  needs its receiver (`interface DurableObject { fetch(…): …; alarm?(): … }`
  keeps `alarm()`);
* on a class;
* where one is generic or overloaded, which a function type can't spell;
  the interface then stays class-like as a whole.

### Shapes have no runtime class

A class (including an interface merged with its `declare var`) is a JS
constructor, and `dyn_into` / `is_instance_of` test `instanceof` it. An
interface, dictionary or [discriminated union](#discriminated-unions)
only describes a shape: nothing named `Temporal.RoundingOptions` exists at
runtime, so an `instanceof` check would fail for every value, and in a
module the check would import a class the module doesn't export. Any
object can carry the shape, so the type checks for one instead, and drops
the `js_name` and `js_namespace` that would only have named the missing
class (its members are structural, so they never read them):

```ts
declare namespace Temporal {
  interface RoundingOptions { smallestUnit?: TimeUnit; roundingIncrement?: number; }
}
```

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

In a [dynamic-union enum](#erased-return-position-unions-become-dynamic-union-enums)
a shape arm would take every object listed after it, so shape arms
dispatch last; see [Shape arms go last](#shape-arms-go-last).

### Inherited members

Every `extends` parent becomes a wasm-bindgen `extends =`, but
wasm-bindgen derefs to the *first* one only; the others are reachable
through `AsRef` alone. So the members of every parent beyond the first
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
`Child::new(a, c)`, `Child::builder(a, c).country(..)`. Classification
also looks through the parents: an interface with no members of its own
that extends dictionaries is a dictionary, one that extends a class-like
parent is class-like.

As in TypeScript, `extends` inherits instance members only: properties,
methods and index signatures. A class parent's constructor and statics
stay on its own JS global, so `interface Handle extends Base, Resource {}`
(or `type Handle = Base & Resource`) declares `Resource`'s `id` and
`close` on `Handle`, but not `Handle::new` or `Handle::open`, which would
call a `Handle` global that doesn't exist.

## Dictionary builders

Required properties go in via the constructor; optional properties chain
fluently through a wrapper that ends in `build()`. Required-ness is
enforced by the type system, so neither `new` nor `build` needs to
return a `Result`.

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

```ts
interface SendEmailMessage {
  from: string;
  to: string;
  subject: string;
  text?: string;
  html?: string;
}
```

emits:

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

### All-optional properties → `new()` and `builder()`

```ts
interface ResponseInit { status?: number; headers?: Headers; }
```

emits the same shape as above, but with zero-arg `new()` and `builder()`:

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
one such argument, of [the enum its getter reads](#literal-union-setters):

```rust
impl TransitionOptions {
    pub fn new(direction: NextOrPrevious) -> TransitionOptions {
        let inner: TransitionOptions = JsCast::unchecked_into(js_sys::Object::new());
        inner.set_direction(direction);
        inner
    }
}
```

### An index signature beside the properties

An index signature says what else the object may hold, not what it is
built with, so the properties beside it are required or optional as in
any dictionary:

```ts
interface MixedWithIndex { name: string; [key: string]: any }
type Req = { messages: string[]; model?: string; [key: string]: unknown };
```

```rust
MixedWithIndex::new(name: &str)
Req::new(messages: &[String])
Req::builder(messages: &[String]).model("m").build()
```

A parent with an index signature is a dictionary like any other: its
required properties come first, and a literal of the child is filled
([below](#literal-type-discriminator-collapse)):

```ts
type StreamingRequest = MixedWithIndex & { stream: true; model?: string };
```

```rust
StreamingRequest::new(name: &str)                       // sets `stream` to `true`
StreamingRequest::builder(name: &str).model("m").build()
```

A parent that is an index signature alone adds no property either, so
the dictionary requires its own. That parent is `Record<string, V>` or
`Record<number, V>`, written so:

```ts
interface WithRecordParent extends Record<string, unknown> { colo: string; asn?: number }
```

```rust
WithRecordParent::new(colo: &str)
WithRecordParent::builder(colo: &str).asn(1.0).build()
```

A `Record` over any other key (`Record<"a" | "b", V>`, `Record<K, V>`,
an alias of a `Record`) may require a property per key, which the IR
doesn't list: such a dictionary keeps `new()` alone
([IR lowering warnings](#ir-lowering-warnings)).

### A required property that is no identifier

A required property named by a string that is no identifier is a
factory argument like any other, named as its getter and setter are
([Naming conversion](#naming-conversion)):

```ts
interface HeaderInit { "content-type": string; "@cf/a-b": string; plain: number; "x-id"?: string }
```

```rust
HeaderInit::new(content_type: &str, cfa_b: &str, plain: f64)
HeaderInit::builder(content_type: &str, cfa_b: &str, plain: f64).x_id("1").build()
```

In the IR the constructor's parameter is the property's words in lower
camel case, numbered where a property of the dictionary has that name,
and the fill's field is the JS property: `@js(object = { "content-type"
= contentType, "@cf/a-b" = cfAB, plain = plain }) new(contentType: str,
cfAB: str, plain: f64)`. A property named `null`, `true`, `false` or
`undefined` is the parameter `null_`, since the word alone reads as the
literal.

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

When a constructor takes a required property as a `union` parameter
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
// matching builder*, builder_with_*, etc.
```

### Generated doc comments

Every `new*` and `builder*` variant ships with a doc block listing
exactly what it does. Headings use `##` (h2) and bullets use ` - ` to
separate the field name from its description, matching the format
used elsewhere when JSDoc is rendered to Rust:

* A summary sentence naming each literal the factory fills in itself
  (these don't appear as parameters): ``Construct with `disposition:
  "inline"`.``, and ``Start a builder with …`` on a `builder*` variant.
* `## Inlined fields` — bullets `` `field_name: literal_value` `` with
  the field's JSDoc, when one of those literals' fields has any.
* The caller-supplied fields with JSDoc, as bullets `` `field_name` ``
  in signature order, under `## Arguments` when a section precedes them.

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
pub fn new_inline(content: &str, filename: &str, type_: &str) -> EmailAttachment
```

### Literal-type discriminator collapse

A required property whose type is one string, number or boolean
*literal* (`kind: "user"`) offers no choice: each factory fills it with
that constant, and it is not a parameter.

```ts
interface User { kind: "user"; name: string; age?: number }
```

emits:

```rust
impl User {
    pub fn new(name: &str) -> User { Self::builder(name).build() }
    pub fn builder(name: &str) -> UserBuilder {
        let inner: User = JsCast::unchecked_into(js_sys::Object::new());
        inner.set_kind("user");
        inner.set_name(name);
        UserBuilder { inner }
    }
}
```

A dictionary whose required fields are all single literals
(`certPresented: "0"`) therefore gets a plain `new()`, and
`impl Default` with it.

The branches of a discriminated union each pin one literal, and across
branches the field is the choice, so the literal names each branch's
factory. The user picks the variant by calling the right constructor,
no string typo'ing required:

```ts
type EmailAttachment =
  | { disposition: "inline"; content: string | ArrayBuffer; filename: string; type: string }
  | { disposition: "attachment"; content: string | ArrayBuffer; filename: string; type: string };
```

emits:

```rust
EmailAttachment::new_inline(content: &str, filename: &str, type_: &str)
EmailAttachment::new_inline_with_array_buffer(content: &ArrayBuffer, filename: &str, type_: &str)
EmailAttachment::new_attachment(content: &str, filename: &str, type_: &str)
EmailAttachment::new_attachment_with_array_buffer(content: &ArrayBuffer, filename: &str, type_: &str)
```

A constant is written through the property's public setter where that
takes the constant's primitive: `inner.set_kind("user")`,
`inner.set_done(false)`, and a number as a float literal matching the
`f64` setter, `inner.set_code(200.0)`. Where the property has no such
setter, because its setter takes an enum (`disposition` above reads and
writes `InlineOrAttachment`) or it is `readonly`, the constant goes
through a private `__set_<field>_<str|f64|bool|null>` setter, declared
in a private `extern "C"` block after the `impl`:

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
[the enum its getter reads](#literal-union-setters)
(`TransitionOptions::new(direction: NextOrPrevious)`), and no factory is
named for a literal of it. It is one parameter however the other fields
expand: when a dictionary's factory cartesian goes over 64 combinations
and each union-typed field is cut to its first option, the literal
union still takes every literal.

A union with a `string` member beside its literals (`disposition:
"inline" | string`) takes what its setter does, the `&str` that already
covers the literals, or `impl JsStringLike` under per-monomorphization:

```rust
EmailAttachment::new(disposition: &str, content, filename, type_)
```

A dictionary's factories are the object constructors the IR states, one
factory each, and nothing is derived from the setters: a factory takes
what its constructor takes, and fills what that fills. Only a parameter
the IR flags `union` expands, per arm, as any callable's does.

Number literals beside a string literal are one `f64` parameter in the
IR, beside a constructor filling the string, so `digits: "auto" | 0 | 1
| 2` has `new(digits: f64)` and `new_auto()`: a factory that fills a
literal where `new` is taken is named for the literals it fills. A
`readonly count: 1 | 2 | "auto"` beside `width: number | "auto"`, whose
`width` is a `union` parameter, has `new(count: f64, width: F64OrAuto)`
and `new_with_f64(count: f64, width: f64)`, and `new_auto(width:
F64OrAuto)` and `new_auto_with_f64(width: f64)`, which write `"auto"`
through the private `__set_count_str`.

A boolean literal beside string literals is told the same way: `mode:
true | "x" | "y"` has `new(mode: XOrY)` and `new_true()`. The first
takes the enum of the literals its constructor does, not the
`BoolOrXOrY` the getter reads, whose `Bool(false)` the property doesn't
hold, and writes it through a private `__set_mode(XOrY)`. So is a
literal beside an enum that already holds it: `code: Code | "a"` has
`new(code: Code)` and `new_a()`. Constructors that fill the same
literals and differ by what they take are named apart as overloads are:
`mode: "x" | "y" | number | false` has `new(mode: f64)`,
`new_with_x_or_y(mode: XOrY)` and `new_false()`.

A dictionary whose constructors the IR leaves open
([IR lowering warnings](#ir-lowering-warnings)) has `new()` alone, and
each required field is a method of its builder.

### Per-branch required fields in discriminated unions

When a union qualifies as a [discriminated union](#discriminated-unions),
each `new_<discriminator>` / `builder_<discriminator>` factory derives
its required-field set from **its own branch**, not from the merged
shape. For

```ts
type EmailAttachment =
  | { disposition: "inline";     contentId: string;     filename: string; type: string; content: string | ArrayBuffer; }
  | { disposition: "attachment"; contentId?: undefined; filename: string; type: string; content: string | ArrayBuffer; };
```

`contentId` is required in the `inline` branch and absent (`?:
undefined`) in the `attachment` branch. The factory pair reflects
that:

```rust
EmailAttachment::new_inline(content_id: &str, filename: &str, type_: &str, content: &str)
EmailAttachment::new_attachment(filename: &str, type_: &str, content: &str)
```

The merged `set_content_id` takes `&str` (a setter expresses
`undefined` by not being called), so `new_inline` calls it directly.

The builder wrapper (`EmailAttachmentBuilder`) still exposes a fluent
`content_id(self, val)` setter — it reflects the merged-shape view
that the field is optional on the type as a whole, so callers going
through `builder_attachment(...).content_id(x).build()` aren't
prevented from setting it. The branch invariant is enforced at the
`new_<discriminator>` boundary, not inside the builder.

A branch's factory passes `null` only where that branch's own field
admits it. With `{ kind: "file"; path: string } | { kind: "none";
path?: null }` the merged `path` has a `set_path_with_null` overload,
and the factories are `new_file(path: &str)` and `new_none()`: there is
no `new_file_with_null`.

### A `readonly` property is a factory argument

A `readonly` property has no public setter, but the object a factory
makes is a new one, which the factory fills. A required `readonly`
field is therefore a `new` / `builder` argument like any other required
field, written through a private setter declared in a private
`extern "C"` block after the `impl`:

```ts
interface FooWithReadonly { readonly id: string; name: string; note?: string }
```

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
-1 | 1 | null` has `new(value: Neg1OrV1)` and `new_with_null()` and no
public `set_value_with_null`, and the `impl Into<DayLike>` wrapper of a
`readonly start: DayLike` is private the same way. The
builder wrapper has the writable optional fields (`note` above): an
optional `readonly` field has no builder method, and a dictionary with
no other optional field has no builder.

### Optional-property union setters

When an *optional* property's setter has union types, each variant
becomes a distinct builder method with the standard `_with_<type>`
suffix. Calling more than one of them on the same builder overwrites
earlier values.

```ts
interface ResponseInit {
  headers?: Headers | string[][] | Record<string, string>;
}
```

emits builder methods `headers`, `headers_with_slice`,
`headers_with_record`.

### Literal union setters

A property's getter returns the
[synthesised enum](#erased-return-position-unions-become-dynamic-union-enums)
for a union of literals, so its unsuffixed setter and its builder method
take that same enum, and the getter's value can be passed straight back.
A factory's parameter for it is that enum where its constructor takes
every literal (`inline`, `level` below), and the enum of the literals
the constructor takes where another fills the rest (`mode`). The
enum stands for the literal members it keeps as their own variants:
string literals, and every member of a C-style integer enum. The other
members keep their `_with_<type>` overloads after it.

```ts
interface Options {
  mode: true | "x" | "y";
  inline: "x" | "y";
  level: 0 | 1 | 2;
}
```

```rust
pub fn mode(this: &Options) -> BoolOrXOrY;
pub fn set_mode(this: &Options, val: BoolOrXOrY);
pub fn set_mode_with_bool(this: &Options, val: bool);
pub fn set_inline(this: &Options, val: XOrY);
pub fn set_level(this: &Options, val: V0OrV1OrV2);
```

* A widened `&str` or `f64` setter would accept values outside the union,
  the enum does not.
* String literals covered by a `string` member stay on the `&str` setter,
  which is already exact: `mode: "x" | string` keeps `set_mode(&str)`.
* Number and boolean literals in a mixed union widen inside the enum too
  (`F64(f64)`, `Bool(bool)`). However many there are, they share one
  `f64` / `bool` overload: `digits?: "auto" | 0 | 1 | … | 9` gives
  `set_digits(AutoOrF64)` and `set_digits_with_f64(f64)`, where the
  ten literals as separate alternatives would overflow the fan-out limit
  and leave only a `&JsValue` setter.
* A named literal enum beside more literals reads as one enum of them
  all, named by its members, and in the IR the property is written as
  that union: `country?: Code | "T1"` has
  `set country(value: Code | "T1")`,
  which Rust takes as `set_country(CodeOrT1)` beside
  `set_country_with_code(Code)`. A parameter has no read to match: it
  takes `Code` and keeps `"T1"` as a constant. A literal that `Code`
  already holds (`Code | "US"`) merges nothing, and stays a constant
  beside `Code` in a property too, whichever enum of `Code`'s literals
  the property reads as.
* Two named literal enums are one in the IR the same way:
  `unit: DateUnit | TimeUnit` has `set unit(value: DateUnit | TimeUnit)`,
  where Rust keeps `set_unit(DateUnit)` and
  `set_unit_with_time_unit(TimeUnit)`. Where one of them holds the
  other's literals, that one is the IR's type and Rust has its setter
  alone: `size: Small | Big` gives only `set_size(Big)`, and
  `size: Code | Small`, two of the same literals, only `set_size(Code)`.
* Literals of more than one kind don't merge in the IR, where the setter
  differs from the getter: `mode` above reads `"x" | "y" | bool` there
  and is written as `set mode(value: "x" | "y")`, beside a constant
  `true`.
* Unions without literal members keep their per-type overloads.
* Builder methods for optional fields follow their setter.

## Anonymous interface synthesis

An inline `{ … }` type — or a union or intersection built from `{ … }`
types and named references — that appears in a position where a named
interface would do is promoted to a real `InterfaceDecl` so consumers
get a typed builder rather than an opaque `Object`. Three positions
trigger synthesis:

### Parameter position

```ts
interface SendEmail {
  send(builder: {
    from: string | EmailAddress;
    to: string | string[];
    subject: string;
    headers?: Record<string, string>;
    // …
  }): Promise<EmailSendResult>;
}
```

is treated as if the user had written

```ts
interface SendEmailBuilder {
  from: string | EmailAddress;
  to: string | string[];
  subject: string;
  headers?: Record<string, string>;
  // …
}
interface SendEmail {
  send(builder: SendEmailBuilder): Promise<EmailSendResult>;
}
```

### Method return position

```ts
declare class Cursor<T> {
  next(): { done?: false; value: T } | { done: true; value?: never };
}
```

is treated as if the user had written `interface CursorNextReturn<T>
{ done?: boolean; value?: T }` and `next(): CursorNextReturn<T>`. The
name takes a `Return` segment after the method's.
Enclosing type parameters that the literal mentions become the hoisted
interface's own parameters, instantiated at the reference, so its
getters and builder bind them. Free functions have no parent name and
keep the `Object` erasure, as their parameters do.

### Type-alias position

```ts
type R2Range = {
  offset?: number;
  length?: number;
  suffix?: number;
};
```

is treated as if the user had written `interface R2Range { … }`, and
the alias's type parameters become the interface's. Type aliases whose
target is a single inline literal, a union of inline literals, or an
intersection (see below) promote directly to interfaces; aliases to
anything else (named types, primitives, function types, generics,
`Record<…>`, etc.) keep their existing alias semantics. The promoted
interface is still an alias to TypeScript, so a same-named `interface`
doesn't merge into it (see [Duplicate identifiers](#duplicate-identifiers)).

### Union of inline literals

When every branch of a union is itself an inline literal, the branches
are **structurally merged** into a single member set. The merge
covers all three positions above:

```ts
type EmailAttachment =
  | { disposition: "inline";     contentId: string;    filename: string; … }
  | { disposition: "attachment"; contentId?: undefined; filename: string; … };
```

The merge rules apply to the unified shape:

* **Property optionality**: a property is required iff it is present
  and non-optional in **every** branch. If any branch declares it
  optional, or omits it entirely, the merged property is optional.
* **Property type**: the union of the branch types where the property
  appears. The resulting union goes through the regular union
  resolution — [subtyping LUB](#subtyping-lub-across-unions) when the
  members share a common ancestor, `JsValue` otherwise.
* **Read-only**: writable iff writable in every branch where it
  appears. A `readonly` declaration in any branch downgrades the
  merged property to read-only.
* **Methods of the same name**: every branch's signature survives as
  an overload, then flows through [signature flattening](#signature-flattening)
  to produce the disambiguated bindings.
* **Index signatures**: dedup by structural equality; the first one
  wins on conflict.

The synthesized type lands in one of two kinds depending on whether a
discriminator is detected (see [Discriminated unions](#discriminated-unions)):

* **`InterfaceDecl`** when no shared literal-typed required field
  exists — falls through the regular dictionary-vs-class-like
  pipeline, the dictionary-builder treatment for property-only
  shapes, and the union-typed setter expansion that turns
  `from: string | EmailAddress` into separate setter and builder
  methods.
* **`DiscriminatedUnionDecl`** when at least one shared literal-typed
  required field exists — gets the per-branch factory rules described
  in the next section.

### Intersections

`A & B & { … }` is exactly what the user would have written as
`interface X extends A, B { … }`, so that is what it becomes: every
named reference in the intersection is an `extends` parent and every
inline literal contributes own members. The result then flows through
the regular interface pipeline, including `extends = A, extends = B`
on the wasm-bindgen side and the dictionary builder for the own
members. Through [inherited members](#inherited-members) every part's
members are reachable on the result: `cf.country()` resolves on
`IncomingRequestCfProperties`, and `EmailMessageBuilder =
EmailReplyMessageBuilder & EmailDestinations` gets a factory over both
parts' fields. This is what makes the common required-field refinement
produce a usable type:

```ts
interface R2Bucket {
  get(key: string, options: R2GetOptions & { onlyIf: R2Conditional | Headers }): …;
  get(key: string, options?: R2GetOptions): …;
}
type D1Result<T = unknown> = D1Response & { results: T[] };
```

```rust
#[wasm_bindgen(extends = R2GetOptions, extends = Object, is_type_of = JsValue::is_object)]
pub type R2BucketOptions;
pub fn new(only_if: &R2Conditional) -> R2BucketOptions;
pub fn new_with_headers(only_if: &Headers) -> R2BucketOptions;

#[wasm_bindgen(extends = D1Response, extends = Object, is_type_of = JsValue::is_object)]
pub type D1Result<T>;
pub fn results<T>(this: &D1Result<T>) -> Vec<T>;
```

Several literals in one intersection are merged with the **meet** of
the union rules above (a value is every branch at once): a property is
required if any branch requires it, writable if any branch allows
writing, and a property typed differently across branches carries the
intersection of those types, which is bounded at codegen (see
[Intersections take their most specific member](#intersections-take-their-most-specific-member)).

A parenthesised union of literals as a part — `R2Objects`' `& ({
truncated: true; cursor: string } | { truncated: false })` — merges
like a [union of inline literals](#union-of-inline-literals): `cursor`
becomes optional. Members declared alongside win over the union's
narrowing, so `truncated` keeps the explicit `boolean`.

Every parent must be something an interface could `extends`. A type
parameter (`T & { id: string }`) or an alias to a non-object type
(`type Id = string`) leaves the intersection unhoisted, to be bounded
at codegen. Aliases to other names are followed (`type Id2 = Id`), and
so are the parents of an intersection alias, so `Id & { … }` as a parent
refuses too. A generic alias whose target mentions its own type
parameters (`type Branded<T> = T & { … }`, `type Same<T> = T`,
`type Of<T> = Provider<T>`) is refused, since its arguments are not
substituted into the target. Imported and `--external` names have no local binding and
are allowed through. A part that only narrows in TS (a conditional
or indexed-access type, or a union other than of literals, see
below; parenthesised or not) has no structural reading and is dropped
with a warning, and `object` / `unknown` add
nothing, so `(T extends X ? … : unknown) & { fetch(): … }` is still an
interface with `fetch`. A parent that erases at codegen (a name that
never resolves and is reported) is dropped from `extends` rather than
replaced, so the first real parent stays the `Deref` target; the
literal's own members survive either way. A generic first parent is
spelled bare in `extends`, which wasm-bindgen reads as
`Parent<JsValue>`; the type still derives `Eq` (see
[Type-level generics](#type-level-generics-propagate-to-every-binding-site)).

In parameter position an intersection of named types alone
(`refine(value: Derived & Base)`) is not hoisted: a fresh subtype would
force callers to cast a value they already hold, and the bound names
the member the value is (`&Derived`). An alias supplies a name of its
own, so `type Person = HasName & HasAge` does hoist, with no own
members.

### Naming

For **parameter** position the synthesized name is
`<Parent><ParamSegment>` PascalCased:

* `<Parent>` is the surrounding interface or class name.
* `<ParamSegment>` is the parameter's own identifier (`builder` →
  `Builder`).
* Falls back to the member's JS name when the parameter is destructured
  or otherwise unnamed (e.g. `WorkflowInstance.sendEvent({ event })`
  synthesizes `WorkflowInstanceSendEvent`).

For **type-alias** position the synthesized name is the alias's own
name — `type R2Range = { … }` synthesizes `interface R2Range { … }`.

Collisions with names already in scope (user-declared types or other
synthesized types) get a numeric suffix: two methods on the same
parent both taking `(options: { … })` produce `FooOptions` and
`FooOptions2`.

### Hoisting scope

Only **directly-inline** type literals (or unions of such) are
synthesized. Anonymous types nested inside a generic, an array,
`Record<…>`, or a property of another object literal are not hoisted
— they follow the regular type-mapping rules and erase to `Object`.
Union members that erase to the same type are one member, so a
property typed `{ … } | { … }` is `Option<Object>`, and `{ … } | { … }
| string` is a two-variant `Object` / `String` dynamic union rather
than carrying an unreachable duplicate variant.
Inline literals inside the *body* of a hoisted interface are themselves
hoisted recursively, using the synthesized parent's name.

## Discriminated unions

A type alias `type Foo = A | B | …` whose branches share at least one
**required, literal-typed** property is promoted to a
`DiscriminatedUnionDecl` rather than a plain `InterfaceDecl`.

A property qualifies as a discriminator when, in **every** branch, it
is present, required (no `?:` marker), and typed as a string, number,
or boolean literal. TypeScript's narrowing accepts all three; the
codegen rule matches.

```ts
// String discriminator
type EmailAttachment =
  | { disposition: "inline";     contentId: string;     … }
  | { disposition: "attachment"; contentId?: undefined; … };

// Boolean discriminator
type ReadableStreamReadResult<R = any> =
  | { done: false; value: R }
  | { done: true;  value?: undefined };

// Number discriminator
type Status =
  | { code: 200; body: string }
  | { code: 404; reason: string };
```

### Codegen shape

The extern block is the same as for any other dictionary — a single
`pub type Foo;` plus getter/setter bindings for the merged shape.

The `impl Foo` block emits **per-branch** `new_*` and (when useful)
`builder_*` factories. Each variant's required positional parameters
are derived from **its own branch**, not from the merged shape — so
the `EmailAttachment` `inline` branch's `contentId: string` shows up
as a required argument in `new_inline(...)` even though the merged
shape marks `contentId` optional.

```rust
EmailAttachment::new_inline(content_id: &str, filename: &str, type_: &str, content: &str)
EmailAttachment::new_inline_with_array_buffer(content_id: &str, filename: &str, type_: &str, content: &ArrayBuffer)

EmailAttachment::new_attachment(filename: &str, type_: &str, content: &str)
EmailAttachment::new_attachment_with_array_buffer(filename: &str, type_: &str, content: &ArrayBuffer)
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
pub fn set_disposition(this: &EmailAttachment, val: InlineOrAttachment);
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
EmailAttachment::new_inline(content_id, filename, type_, content) {
    Self::builder_inline(content_id, filename, type_, content).build()
}

// attachment branch leaves `contentId` to the wrapper:
EmailAttachment::new_attachment(filename, type_, content) {
    Self::builder_attachment(filename, type_, content).build()
}
```

This collapses to the existing all-required dictionary rule (see
[Dictionary builders](#dictionary-builders)) when the type has no
optional fields at all — there's nothing to chain, so `new(reqs)` is
emitted with an inlined body and no builder type is generated.

## `var X: { new(...): T }` patterns

The TypeScript trick of declaring a class via a variable + interface pair:

```ts
interface MyClass {
  foo(): void;
}
declare var MyClass: {
  new (n: number): MyClass;
};
```

is bound as TypeScript binds it: the interface and the variable are two
declarations of one symbol in their container, which may be a file's
top level, a namespace, a `declare module` body or the global scope
across files. The interface contributes the instance members and the
variable's type the constructor and statics, and the symbol emits as a
single class in that container, whichever is declared first. An
interface written in several blocks merges the same way wherever the
variable falls among them, as `lib.dom.d.ts` writes `MessageEvent<T>`
around its `declare var`: the class keeps the parent its blocks extend,
and the construct signature's return type `MessageEvent<T>` gives none.

```ts
declare namespace R {
  interface Q { q(): void; }
  var Q: { prototype: Q; new (): Q };
}
```

```rust
pub mod r {
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(extends = Object, js_namespace = "R")]
        pub type Q;
        #[wasm_bindgen(constructor, js_namespace = "R", catch)]
        pub fn new() -> Result<Q, JsValue>;
        #[wasm_bindgen(method)]
        pub fn q(this: &Q);
    }
}
```

The TS lib spelling, where the static side is a named interface rather
than an inline literal, merges the same way:

```ts
interface URIError extends Error { … }
interface URIErrorConstructor {
  new (message?: string): URIError;
  readonly prototype: URIError;
}
declare var URIError: URIErrorConstructor;
```

`URIErrorConstructor` qualifies by having a construct signature and/or
a `prototype` member; it supplies the constructor and the statics, and
is not emitted as a type of its own. Declaration order does not matter.
If something else refers to `URIErrorConstructor` by name it falls back
to `JsValue` with an unresolved-type diagnostic, like any unmapped type.

As TypeScript's checker types a declaration, the variable's type is
resolved once every file is bound, from the variable's own location:
`URIErrorConstructor`, or a qualified `N.URIErrorConstructor`, resolves
from the variable's scope with every file's declarations of it merged,
wherever it is declared. Its constructors and statics resolve from
the constructor interface, so a `Loc` in `FooCtor` below is the global
one even if `N` declares a `Loc` of its own. Only
declarations in the same container merge into the class, so an
`interface URIError` inside a `declare module` is a different
declaration and leaves the global class alone, and a constructor
interface declared outside a namespace still gives the namespace's
class its constructor and statics:

```ts
interface FooCtor { new (): N.Foo; readonly prototype: N.Foo; create(): N.Foo; }
declare namespace N {
  interface Foo { go(): void; }
  var Foo: FooCtor;
}
```

emits `n::Foo` with `new`, `create` and `go`, binding through
`js_namespace = "N"`. A module's constructor variable with no interface
of its own is a class of its own (see below), taking its constructor
and statics the same way. A global or namespace variable with no
interface of its name is a value of the constructor interface's type,
which stays an interface.

A variable typed by an inline object literal is a class even without a
same-named interface when the literal has constructor shape (a `new`
signature or a `prototype` member). The construct signature's return
type then describes the instance: an inline literal supplies the
instance members, a named type becomes the parent:

```ts
declare const WebSocketPair: { new (): { 0: WebSocket; 1: WebSocket } };
declare const TcpSocket: { new (address: string): Socket };
```

```rust
pub type WebSocketPair;
pub fn new() -> Result<WebSocketPair, JsValue>;
#[wasm_bindgen(method, getter, js_name = "0")]
pub fn _0(this: &WebSocketPair) -> WebSocket;

#[wasm_bindgen(extends = Socket, extends = Object)]
pub type TcpSocket;
```

A same-named interface in another file replaces that instance, as it
does within one file.

A construct signature on any other object type (`interface Factory {
new (): Widget }`, or an inline `{ new (): T }` parameter type) is the
type of a constructor *value*, not a constructor of that type. It is
dropped with a warning rather than emitted as
`#[wasm_bindgen(constructor)]` on the wrong class.

A construct signature may declare its own parameters —
`new <T>(initial: T): MyClass<T>` — which bind the class parameter of
the same name, so the constructor lowers as
`new<T: JsGeneric>(initial: &T) -> Result<MyClass<T>, JsValue>` (see
[Type-level generics](#type-level-generics-propagate-to-every-binding-site)
for the mentioned-only rule). A parameter of another name binds the
class parameter the return type passes it as: with `interface
Renamed<T>`, `new <U>(data: U): Renamed<U>` is `new<T: JsGeneric>(data:
&T) -> Result<Renamed<T>, JsValue>`. The interface's type parameters and
body scope carry over to the merged class.

## Module-scoped constructor variables

```ts
declare module "cloudflare:email" {
  let _EmailMessage: {
    prototype: EmailMessage;
    new (from: string, to: string, raw: ReadableStream | string): EmailMessage;
  };
  export { _EmailMessage as EmailMessage };
}
```

Recognised as a module-scoped class declaration. When
`cloudflare:email` is listed in `--export`, it is emitted in the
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

The `export { _EmailMessage as EmailMessage }` rename gives the class its
public name; see [Type aliases and `export { X as Y }`](#type-aliases-and-export--x-as-y-).

Upstream pairs this with a **global** `interface EmailMessage { … }`
holding the instance shape (the constructor's return type names it).
The two collapse into the one module-scoped class: the interface's
members (and `extends`) move onto the class, the interface is dropped,
and every reference to `EmailMessage` — `ForwardableEmailMessage
extends EmailMessage`, `reply(message: EmailMessage)` — resolves to the
class. A global reference is therefore a reference into
`cloudflare:email` (`cloudflare::email::EmailMessage`), like any other
[module-context declaration](#module-declarations-and-namespace-nesting).
The interface is the one the construct signature's return type resolves
to from the module, so another module's own `EmailMessage` is untouched.
The collapse runs once every file's declarations have merged, so neither
file nor declaration order matters. The interface of a class exported
under its own name (`export let Email: { new (): Email }`) is not
collapsed.

### Constructor variables named by a type alias

```ts
declare module "cloudflare:workers" {
  export type RpcStub<T extends Rpc.Stubable> = Rpc.Stub<T>;
  export const RpcStub: {
    new <T extends Rpc.Stubable>(value: T): Rpc.Stub<T>;
  };
}
```

When a type alias in the same scope shares the variable's name, the alias
stays the type, so `RpcStub<T>` remains `Rpc.Stub<T>` everywhere. The
construct signatures become constructors of the types they return, with
`js_class` naming the variable, and keep their own type parameters:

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
own names. Each returned type must be an emitted extern type without a
`new` of its own. A class constructor, a dictionary's builder, a member
named `new`, or another variable already constructing that type would
collide. A literal with members besides its construct signatures and
`prototype` would leave them unreachable. In those cases the variable
binds as a value instead (`pub static rpc_stub: Object`). Declaration
order does not matter.

## Signature flattening

TypeScript can describe a single callable in several ways that all mean
"there are multiple shapes of arguments this accepts": explicit
overloads, optional parameters, union-typed parameters, variadics. The
IR states all four as the callable's overloads (IR.md §7), and one
shared pipeline binds them (`ir_callables::build` in
`ts-gen-wasm-bindgen`), so the binding names and dedup behaviour stay
consistent across the four cases.

### The four input forms

```ts
// Explicit overloads — one or more sibling declarations sharing a name.
function fetch(url: string): Promise<Response>;
function fetch(url: string, init: RequestInit): Promise<Response>;

// Optional parameters — `?` produces a truncation variant per prefix.
function f(a: string, b?: number, c?: boolean): void;

// Union-typed parameters — expand via cartesian product.
function send(body: string | ArrayBuffer): void;

// Variadic — `...args` becomes a wasm-bindgen `variadic` slice.
function log(...args: any[]): void;
```

Conceptually all four describe the same thing: a JS callable whose
caller has more than one valid argument shape.

A function's declarations are its overloads wherever they merge:
within a file, within a namespace, and across input files. Each
overload of a function or method is a separate declaration, as in
TypeScript, so each expansion keeps its own overload's return type,
type parameters, JSDoc and `@throws`.

```ts
// a.d.ts
declare function parse(input: string): object;
declare function parse(input: ArrayBuffer): object;
// b.d.ts
declare function parse(input: string, reviver: Function): object;
```

```rust
pub fn parse(input: &str) -> Object;
#[wasm_bindgen(js_name = "parse")]
pub fn parse_with_array_buffer(input: &ArrayBuffer) -> Object;
#[wasm_bindgen(js_name = "parse")]
pub fn parse_with_reviver(input: &str, reviver: &Function) -> Object;
```

Methods, static methods and constructors are the same: every merged
declaration of a class or interface contributes its overloads, whether
the declarations are interfaces, an interface and a class, or
constructor interfaces supplying a class's static side. As in
TypeScript's overload resolution, the later declaration's overloads come
first, each declaration's in its own order, so the later one gets the
bare name. An overload declared identically twice is one binding, and
when two declare the same parameters, the later one's return type wins.

```ts
interface Stream { write(data: string): void; now(): number; }
interface Stream { write(data: number): void; write(data: string): void; now(): Date; }
```

```rust
#[wasm_bindgen(method)]
pub fn write(this: &Stream, data: f64);
#[wasm_bindgen(method, js_name = "write")]
pub fn write_with_str(this: &Stream, data: &str);
#[wasm_bindgen(method)]
pub fn now(this: &Stream) -> Date;
```

### The pipeline

A callable is bound from the overloads the IR states for it, and from
nothing else. The lowering has already settled what TypeScript alone
decides: merged declarations are in overload order and one stated twice
is stated once; an optional parameter is an overload per prefix
(`f(a: str)`, `f(a: str, b: f64)`, `f(a: str, b: f64?, c: bool)`); a
union to expand is a parameter flagged `union` over an enum of its arms
(`send(body: union BodyKind)`); a variadic is spread
(`@js(args = (...args))`); and an argument that can hold only one string
literal or `null` is a constant of the call, not a parameter
(`@js(args = (_, "json")) get(key: str)`).

For every JS callable, `ts-gen`:

1. **Per-overload expansion**: Each overload gives one binding per
   combination of its parameters' arms. A `union` parameter has an arm
   per arm of its enum (`(string | ArrayBuffer)` → `[(string),
   (ArrayBuffer)]`), a literal arm being a constant of its binding; a
   `buffer` has its classes and its bytes (see [Buffers](#buffers));
   every other parameter is the one arm. A trailing variadic stays
   trailing. Unions inside generic type arguments do not distribute:
   `Array<A | B>` and `Record<K, A | B>` are each one parameter shape,
   not `Array<A> | Array<B>` or `Record<K, A> | Record<K, B>`.
   A parameter followed by another argument that the call can leave
   `undefined` (`b: f64?` above) takes `Option`, on its first arm alone
   where a shorter overload omits it (see [writes](#writes)). A
   parameter the IR takes whole, one typed by a named union alias of
   plain arms and so not flagged `union`, does not expand: it takes the
   alias's enum, or its trait under `--experimental-generic-mono` (see
   [named union aliases](#named-union-aliases)). The expansion is the
   same under `--experimental-generic-mono` (see
   [primitive union arguments](#primitive-union-arguments)). An
   overload whose arms multiply past the binding limit takes each
   parameter whole, with a warning.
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
per-callable layer (`signatures::build_signatures_postfixed`) then
handles the orthogonal decisions (base name, async-ness, `try_`
companions, doc, error type), reading each from the binding's own
overload. A setter is not a callable in this sense: it is bound with its
property (see [Property accessors](#property-accessors)).

### Examples

Optional truncation:

```rust
pub fn f(a: &str);
pub fn f_with_b(a: &str, b: f64);
pub fn f_with_b_and_c(a: &str, b: Option<f64>, c: bool); // `None` passes `undefined`
```

Union-typed parameters:

```rust
pub fn send(body: &str);
pub fn send_with_array_buffer(body: &ArrayBuffer);
```

Variadic — when it's the only differentiator from a sibling overload,
the parameter name becomes the suffix:

```rust
#[wasm_bindgen(variadic)]
pub fn log(args: &[JsValue]);
```

Mixed inputs — overload + optional + union:

```ts
function show(): void;
function show(value: string | number, opts?: ShowOpts): void;
```

The IR states three overloads: `show()`, `show(value: union str | f64)`
and `show(value: union str | f64, opts: ShowOpts)`. Step 1 expands the
last two over the union's arms to four bindings: `(string)`, `(number)`,
`(string, opts)`, `(number, opts)`. Step 2 finds none the same as the
empty `()`. Step 3 assigns suffixes:

```rust
pub fn show();
pub fn show_with_str(value: &str);
pub fn show_with_f64(value: f64);
pub fn show_with_str_and_opts(value: &str, opts: &ShowOpts);
pub fn show_with_f64_and_opts(value: f64, opts: &ShowOpts);
```

`compute_suffixes_in` in `signatures.rs` handles the suffix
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
pub fn until(this: &PlainDate, other: &PlainDate) -> Duration;
pub fn until_with_str(this: &PlainDate, other: &str) -> Duration;
pub fn until_with_options(this: &PlainDate, other: &PlainDate, options: &DifferenceOptions) -> Duration;
pub fn until_with_str_and_options(this: &PlainDate, other: &str, options: &DifferenceOptions) -> Duration;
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
pub fn add_event_listener(this: &Target, type_: &str);
pub fn add_event_listener_with_options(this: &Target, type_: &str, options: &ListenerOptions);
pub fn add_event_listener_with_bool(this: &Target, type_: &str, options: bool);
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

### Named union aliases

A named alias of a union is one Rust type, not one binding per arm. The
alias becomes a wasm-bindgen enum with a tuple variant per arm, which
crosses the ABI as the arm's own value, with `From` conversions from
each arm's natural Rust argument, and a parameter of the alias's type
takes `impl Into<Alias>`. Where a read can tell the arms apart, the same
enum is what a read of the alias returns, so a value read can be passed
straight back:

```ts
declare namespace Temporal {
  type PlainDateLike = PlainDate | ZonedDateTime | PlainDateTime | DateLikeObject | string;
  type TimeZoneLike = ZonedDateTime | string;
  interface PlainDateConstructor {
    from(item: PlainDateLike, options?: OverflowOptions): PlainDate;
    compare(one: PlainDateLike, two: PlainDateLike): number;
  }
  interface InstantToStringOptions {
    timeZone?: TimeZoneLike | undefined;
  }
}
```

```rust
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum PlainDateLike {
    PlainDate(PlainDate),
    ZonedDateTime(ZonedDateTime),
    PlainDateTime(PlainDateTime),
    String(String),
    DateLikeObject(DateLikeObject),
}
impl From<PlainDate> for PlainDateLike { /* … */ }
impl From<&PlainDate> for PlainDateLike { /* a clone of the handle */ }
// … each class and dictionary arm likewise
impl From<&str> for PlainDateLike { /* … */ }
impl From<String> for PlainDateLike { /* … */ }
impl From<&String> for PlainDateLike { /* … */ }
impl From<JsString> for PlainDateLike { /* … */ }
impl From<&JsString> for PlainDateLike { /* … */ }

extern "C" {
    #[wasm_bindgen(static_method_of = PlainDate, js_name = "compare")]
    fn __compare(one: PlainDateLike, two: PlainDateLike) -> f64;
    // …
    #[wasm_bindgen(method, getter, js_name = "timeZone")]
    pub fn time_zone(this: &InstantToStringOptions) -> Option<TimeZoneLike>;
    #[wasm_bindgen(method, setter, js_name = "timeZone")]
    fn __set_time_zone(this: &InstantToStringOptions, val: TimeZoneLike);
}
impl PlainDate {
    pub fn from(item: impl Into<PlainDateLike>) -> PlainDate { Self::__from(item.into()) }
    pub fn from_with_options(item: impl Into<PlainDateLike>, options: &OverflowOptions) -> PlainDate;
    pub fn compare(one: impl Into<PlainDateLike>, two: impl Into<PlainDateLike>) -> f64 {
        Self::__compare(one.into(), two.into())
    }
}
impl InstantToStringOptions {
    pub fn set_time_zone(&self, val: impl Into<TimeZoneLike>) {
        self.__set_time_zone(val.into())
    }
}
```

`PlainDate::compare(&date, "2024-01-01")` and
`PlainDate::compare(DateLikeObject::new(1.0), &zoned)` both call the one
binding, where the expansion used to emit 25 (and as many `try_`
companions), each named for its two arm types, and
`options.set_time_zone(other.time_zone().unwrap())` passes a read back.

* **Which aliases.** A local, non-generic alias whose target, through
  nested aliases, is a union of two or more value arms once `null` and
  `undefined` are set aside, each arm a string, number, boolean,
  `bigint`, `symbol`, `object`, `ArrayBufferView`, or a class or
  interface without type parameters that the output binds. Anything
  else lowers as before: an anonymous union (`f(x: Foo | string)`), a
  single-arm alias, a generic alias (`type Info<M> = Request<M> |
  string`, see [type aliases](#type-aliases-and-export--x-as-y-)), a
  union of string literals (an enum), or an alias with a literal, array
  or function arm.
* **Whole or expanded is the IR's to say.** The producer (`src/lower`)
  decides it once, for every generator, as the parameter's `union` flag
  (IR.md §7). An import's parameter or setter typed by a union with a
  value arm is `union`, one binding per arm, unless it is typed by a named alias
  each of whose arms is a string, number, boolean, `symbol`, `object`,
  the `buffer` of `ArrayBuffer | ArrayBufferView`, or a class or
  interface without type parameters. That one takes the union whole:

  ```ts
  type Whole = Blob | Fields | string;
  type Generic = Stream<string> | string;
  type Lists = string[] | number[];
  type Nested = Whole | number;
  declare function whole(x: Whole): void;
  declare function generic(x: Generic): void;
  declare function lists(x: Lists): void;
  declare function nested(x: Nested): void;
  declare function inline(x: Blob | Fields | string): void;
  declare function beside(x: Generic | Blob): void;
  ```

  ```
  whole(x: Whole) throws;
  generic(x: union Generic) throws;
  lists(x: union Lists) throws;
  nested(x: union Nested) throws;
  inline(x: union Whole) throws;
  beside(x: union Generic) throws;
  beside(x: Blob) throws;
  ```

  An alias with any other arm (a generic class, an array, a function, a
  string literal, a `bigint`, another union alias) expands, and so does
  a union written inline, though an alias of the same members lends it
  its enum. An alias of an array beside a typed array that pairs with a
  copy is no parameter's enum: it is written as its union written out,
  [an overload per arm and copy](#typed-array-unions), also inside
  another alias, and so is a setter's value. A parameter of an alias
  that holds a `Float16Array` keeps the enum, `union`. A number or
  boolean literal arm reads as its primitive, and an instance of a
  generic alias is tested by its own arms. An alias
  beside other arms is taken as it is alone, whole or `union`, with an
  overload per other arm it doesn't already hold. The flag doesn't ask
  that the bridge can tell the arms apart, since a write names its arm.
  An enum whose only payload is its `@fallback`'s (an open set of
  literals) is whole, as its literals are. An enum a `with` lib declares
  is a named alias's, tested by its arms as the lib declares them: a
  parameter of one of an array beside a typed array that pairs is
  written out too, as the lib's own build writes the alias. An alias
  that is only written out still declares its enum, for a read of the
  same union and an input against a lib of it to name.

  Rust binds a callable's parameter by the flag: `impl Into<Alias>`
  without it, and with it a binding per arm, wherever the alias stands
  in the parameter's type (`f(x: Big | null)` with `type Big = bigint |
  string` is `f`, `f_with_str` and `f_with_null`). A recursive alias
  expands beside other arms as it does alone (`count(query?:
  IDBValidKey | IDBKeyRange)` binds `count_with_f64`, `count_with_str`,
  and so on down to `count_with_idb_key_range`). A setter's value and a
  dictionary factory's parameter bind by the flag too (`set_big(&BigInt)`
  beside `set_big_with_str(&str)`, and `D::new(big: &BigInt)` beside
  `D::new_with_str(big: &str)`). An alias the IR takes whole that Rust
  declares no enum for binds per arm of the IR's union: a generic alias
  used by its defaults (`wrapped(x: Wrapped)` with `type Wrapped<T =
  Fields> = T | More` is `wrapped(&Fields)` and `wrapped_with_more(&More)`),
  or one with an arm Rust doesn't bind or reads otherwise (an
  intersection). An alias of `ArrayBuffer | ArrayBufferView` alone is
  no union in the IR but its `buffer`, so its parameter binds as
  [a buffer](#buffers) does under any name: `impl BufferSourceLike` per
  monomorphization, and without it an overload per class and the bytes.
* **Generic alias instances.** Where the IR takes an instance of a
  generic alias whole (`loose(x: Events.Loose<string>)` with `type
  Loose<T> = T | number`), the instance is an argument enum of its own,
  named for the alias and its arguments and emitted at the top level:
  `loose(x: impl Into<LooseStr>)`. The alias itself still lowers as
  before. A result of the instance reads that enum too, where it can
  tell the arms apart as below, whichever is declared first; one that
  can't takes an enum named by its arms. An instance with an arm its
  callable's scope can't name (another module's unexported type) binds
  `&JsValue`.
* **Shared or argument-only.** The enum is the alias's read type too
  when a read would [tell its arms apart](#arms-a-read-can-tell-apart)
  as it would the union written out: classes by `instanceof`, primitives
  by `typeof`, and at most one shape arm (a dictionary, `object`), which
  goes last and makes the enum `#[wasm_bindgen(fallback)]`. An alias
  with several shape arms (`type Fields = ZonedFields | DayFields`), or
  whose arms share a named upper bound a read keeps instead
  (`TypeError | RangeError` reads as `Error`), is an argument enum only,
  and its reads resolve it to its members as before. An alias that is
  only ever read still uses its enum; there is no separate read enum.
* **Any other alias names the enum its union reads as.** A top-level
  alias without type parameters whose union is no argument enum (an
  array or literal arm) still gives its name to the
  [enum a read of that union takes](#erased-return-position-unions-become-dynamic-union-enums),
  whichever use reads it first: with `type IDBValidKey = number | string
  | Date | any[]`, `get key(): IDBValidKey` reads `pub enum IDBValidKey {
  F64(f64), String(String), Date(Date), VecOfJsValue(Vec<JsValue>) }`,
  and `type L = "p" | 1` is `enum L { P = "p", F64(f64) }`. The first
  such alias in declaration order names the enum, a later alias of the
  same union is a Rust alias of it (`pub type B = A;`), and the union
  written in place reads as it too. An alias the output leaves out names
  no enum: where a module declares the alias and `--export` selects
  neither the module nor a declaration that names the alias, the union
  written in place is the enum of its arms. The enum keeps the alias's
  name per monomorphization, with no trait, and a parameter typed by the
  alias still expands per arm.
* **Variants and conversions.** Variants and payloads are a
  [dynamic union](#variant-kinds-and-naming)'s: a string arm is
  `String(String)`, `number` and `boolean` are `F64(f64)` and
  `Bool(bool)`, and two arms with the same payload are one variant. A
  class, interface, `bigint`, `symbol` or `object` arm converts from the
  handle and from a reference to it; a string arm from `&str`, `String`,
  `&String`, `JsString` and `&JsString`; `number` and `boolean` from
  `f64` and `bool`. An `ArrayBufferView` arm is an `Object(Object)`
  variant, as an argument takes it, converting from `Object`, each typed
  array and `DataView`; its reads are `Uint8Array`, so its enum is an
  argument enum only (`send(body: impl Into<Body>)` with `type Body =
  string | ArrayBuffer | ArrayBufferView`). An alias of `ArrayBuffer |
  ArrayBufferView` alone is not such an enum's parameter: it is the IR's
  `buffer`, and binds as [the union written out](#buffers) does
  (`WebAssembly.validate(bytes: BufferSource)` is `validate(impl
  BufferSourceLike)` per monomorphization, and `validate(&ArrayBuffer)`,
  `validate_with_typed_array(&Object)` and `validate_with_slice(&[u8])`
  without it). The enum replaces the `pub type Alias = JsValue` the alias
  used to emit.
* **Nullability.** The alias's empties follow the
  [nullability model](#writes): `null` is a `_with_null` arm of its own,
  and `undefined` omits a trailing parameter. A parameter that admits
  `undefined` but cannot be omitted takes `Option<Alias>`, since `None`
  would give an `impl Into` nothing to infer from. A read takes the
  carrier for the empties of the use site and of the alias
  (`Option<TimeZoneLike>`).
* **Positions.** Every write position: function, method, static and
  constructor parameters, setters, and the dictionary factories and
  builders over them (`Span::new(start: impl Into<DayLike>)`). The
  extern binding is private (`__<name>`) and takes the enum by value; a
  [wrapper](#inline-wrappers) of the public name converts. Getters and
  returns of the alias itself read its enum; the alias inside a generic
  container (`Array<PlainDateLike>`) keeps its lowering.
* **Anonymous unions of aliases.** `relativeTo?: ZonedDateTimeLike |
  PlainDateLike` has no name of its own: its read is the
  [flattened](#union-aliases-flatten-into-the-read)
  `ZonedDateTimeOrStrOrPlainDateOrPlainDateTimeOrObject`, named by the
  arms it reads as, and its setter
  expands per alias, each alias one
  arm, `set_relative_to(impl Into<ZonedDateTimeLike>)` and
  `set_relative_to_with_plain_date_like(impl Into<PlainDateLike>)`. The
  read enum can't stand in for them: its two dictionaries share one
  untyped `Object` arm, which would take any object.

Under `--experimental-generic-mono` the alias's name is a trait instead,
which each arm's own argument types implement, so an argument takes
`impl Alias` and wasm-bindgen monomorphises each call to the arm's own
ABI, with no conversion and no wrapper. The enum is `<Alias>Kind`,
emitted for every such alias, readable or not, with the same variants
and `From` conversions, and it implements the trait too, so a read, or
an enum built explicitly, is accepted wherever the alias is. rustc lists
only a few implementors in an unsatisfied-bound error, and a string arm
alone has seven, so the trait's `on_unimplemented` names the alias's arms
instead:

```rust
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a `PlainDateLike`",
    label = "expected PlainDate, ZonedDateTime, PlainDateTime, string or DateLikeObject"
)]
pub trait PlainDateLike: ::wasm_bindgen::convert::IntoWasmAbi {}
impl PlainDateLike for PlainDate {}
impl PlainDateLike for &PlainDate {}
// … each class and dictionary arm likewise
impl PlainDateLike for &str {}
impl PlainDateLike for String {}
impl PlainDateLike for &String {}
impl PlainDateLike for &Box<str> {}
impl PlainDateLike for &Cow<'_, str> {}
impl PlainDateLike for JsString {}
impl PlainDateLike for &JsString {}
impl PlainDateLike for PlainDateLikeKind {}

#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum PlainDateLikeKind { /* as above */ }

extern "C" {
    #[wasm_bindgen(static_method_of = PlainDate)]
    pub fn compare(one: impl PlainDateLike, two: impl PlainDateLike) -> f64;
    #[wasm_bindgen(method, getter, js_name = "timeZone")]
    pub fn time_zone(this: &InstantToStringOptions) -> Option<TimeZoneLikeKind>;
    #[wasm_bindgen(method, setter, js_name = "timeZone")]
    pub fn set_time_zone(this: &InstantToStringOptions, val: impl TimeZoneLike);
}
```

* A string arm takes what `JsStringLike` does; `number` and `boolean`
  take `f64` and `bool`; every other arm takes the handle and a
  reference to it. Nested aliases flatten into one implementation per
  arm.
* A parameter that admits `undefined` but cannot be omitted takes
  `Option<AliasKind>`: the trait asks only `IntoWasmAbi` of its
  implementations, since `f64` has no `OptionIntoWasmAbi`.
* `<Alias>Kind` claims its name before any enum is named by its arms, so
  an arm-spelled name that would collide is the one numbered. Two
  aliases of one name are numbered from the root inwards, whichever is
  declared first: a root `type Value` is `ValueKind`, and a namespace's
  `Shadow.Value` is `ValueKind2`.

### `_with_<type>` suffix vocabulary

When a union expansion drives the suffix (same parameter name,
different types), the suffix mirrors the **Rust** lowering rather
than the TypeScript spelling, so the resulting binding name lines
up with what callers see in the function signature:

| TypeScript      | Rust (arg)       | Suffix          |
| --------------- | ---------------- | --------------- |
| `string`        | `&str`           | `_with_str`     |
| `"x"`           | (a constant of the call — see [literal-keyed overloads](#inline-wrappers)) | `_x` |
| `number` / `1`  | `f64`            | `_with_f64`     |
| `boolean` / `true` | `bool`        | `_with_bool`    |
| `bigint`        | `BigInt`         | `_with_big_int` |
| `symbol`        | `&Symbol`        | `_with_symbol`  |
| `Array<T>` / `T[]` | `&[T]`        | `_with_slice`   |
| `Uint8Array`    | `&Uint8Array`    | `_with_uint8_array` |
| `Uint8Array` (its copy) | `&[u8]`  | `_with_slice`   |
| `Uint8Array` (its `{@slice view}`) | `&[u8]` / `&mut [u8]` | `_with_<param>_slice` |
| `ArrayBuffer \| ArrayBufferView` (per-monomorphization) | `impl BufferSourceLike` | `_with_buffer` |
| `Foo` (named)   | `&Foo`           | `_with_foo`     |
| `A.X` (qualified) | `&a::X`        | `_with_a_x`     |
| `null`          | (dropped — see [Optional and nullable types](#optional-and-nullable-types)) | – |
| `undefined`     | (dropped, same)  | – |
| `any` / `unknown` | `&JsValue`     | `_with_js_value`|

For named JS types the snake-cased name doubles as the Rust
identifier (`Uint8Array` → `uint8_array`, also `&Uint8Array` in
the rendered type), so there's no separate translation table —
the same convention works in both directions. A qualified name
snake-cases its full path, like its Rust path (`A.X` → `a::X` →
`a_x`), so `A.X` and `B.X` don't collide.

### Why a single pipeline

Treating optional, union, overload, and variadic as one parameter-axis
problem keeps suffix naming consistent (the `_with_X` rules apply to
every binding regardless of which input form produced it),
keeps cross-overload dedup honest (truncation collisions get dropped
once across all input forms), and keeps the per-callable layer
oblivious to the combinatorics.

An earlier design interleaved the four expansions across the codebase
and produced near-duplicate bindings whenever two of them combined.

## Methods + the `try_<name>` companion

For sync methods and free functions, every primary binding gets a fallible
companion that catches synchronous JS exceptions:

```rust
#[wasm_bindgen(method)]
pub fn frobnicate(this: &Foo) -> String;

#[wasm_bindgen(method, catch, js_name = "frobnicate")]
pub fn try_frobnicate(this: &Foo) -> Result<String, JsValue>;
```

The non-`try_` form panics on JS throw; the `try_` form returns `Result`.
Setters and constructors don't get a `try_` companion (setters never
catch; constructors catch unless annotated `@throws {never}`).

### `--fallible` — single `Result` form

TypeScript carries no throw information, so the pair above is emitted for
every sync method and function. A surface that wants the `Result` form
everywhere pays double the API, and the trapping primary is a footgun.
`--fallible` (`GenerateOptions::fallible(true)`) folds the pair into one
binding under the primary name:

```rust
// default
#[wasm_bindgen(method)]
pub fn frobnicate(this: &Foo) -> String;
#[wasm_bindgen(method, catch, js_name = "frobnicate")]
pub fn try_frobnicate(this: &Foo) -> Result<String, JsValue>;

// --fallible
#[wasm_bindgen(method, catch)]
pub fn frobnicate(this: &Foo) -> Result<String, JsValue>;
```

Every expansion that would have had a `try_` companion (flattened
overloads, `_with_` forms, the `_js_string` return variant) becomes a
single catching form; no `try_` name is declared. The error type is
unchanged: `@throws {T}` → `T`, otherwise `JsValue`, or `js_sys::Error`
under `--errors-as-error`, so the two flags compose. `@throws {never}`
keeps a sync binding infallible (no `catch`, plain `T`) and is the only
way to get one under the flag, constructors included. Async callables,
other constructors (always catch), setters (never catch) and property getters are not affected
(a getter annotated `@throws {X}` catches under either policy; see
[`@throws {X}` on getters](#throws-x-on-getters)). An async callable's
sync `<name>_promise` form (below) catches under the flag like any
other sync primary, and stays a `Promise<T>`, which a synchronous throw
rejects.
A parameterless `toString()` keeps its `try_to_string` name, since
`to_string` is [`ToString`'s](#tostring-is-display).
Without the flag, output is identical to the default.

### `never` returns keep only the catching form

A callable whose return type is `never` cannot complete normally: it
throws (`valueOf(): never` on the Temporal classes), or never returns at
all (`process.exit(): never`, an assertion helper). A plain binding
could only trap, so a function, method or static method returning
`never`, a variable typed as such a function included, emits only its
catching form, and its success type is `()`. That form takes the bare
name under every policy: `try_` marks the catching twin of a plain
form, and here there is no plain form for it to tell apart.

```ts
declare class PlainDate {
  valueOf(): never;
}
declare function rejectLater(message: string): Promise<never>;
```

```rust
// default and --fallible alike: no plain form, no `try_value_of`
#[wasm_bindgen(method, catch, js_name = "valueOf")]
pub fn value_of(this: &PlainDate) -> Result<(), JsValue>;

// `Promise<never>`: the usual async pair, awaiting `()`
#[wasm_bindgen(catch, js_name = "rejectLater")]
pub async fn reject_later(message: &str) -> Result<(), JsValue>;
#[wasm_bindgen(js_name = "rejectLater")]
pub fn reject_later_promise(message: &str) -> Promise<Undefined>;
```

* The callable is still bound: one that never returns without throwing
  is still worth calling, and `Ok(())` is simply never observed.
* The error type follows the usual rules: `@throws {T}` → `T`,
  otherwise the `--error-type` default.
* `@throws {never}` contradicts a `never` return. The return type wins
  and the annotation is ignored, as it is on a constructor: the binding
  catches with the default error type.
* `Promise<never>` keeps its `async fn` and `_promise` forms (whose
  `catch` follows the [usual policy](#name_promise--the-un-awaited-form)).
  Both are typed as for `Promise<void>`: `Result<(), E>` and
  `Promise<Undefined>`. Under `--promise-returns promise` it is a
  catching `Promise<()>`, even under `@throws {never}`, in either
  generics mode: it never resolves, so its argument needn't be a JS type.
* The rule applies per overload and per expansion: with
  `check(value: string): string` and `check(value: number): never`,
  the string form keeps `check` + `try_check`, and the number form is
  a catching `check_with_f64` alone. The arms of a
  [literal-keyed cohort](#inline-wrappers) follow suit: beside
  `read(kind: "text"): string`'s `read_text` + `try_read_text`,
  `read(kind: "fail"): never` gets only a catching `read_fail()` wrapper
  over a catching `__read_fail` binding.
* No `try_` name is reserved for the missing twin.
* Only a literal `never` return counts, not an alias of it. Getters
  and properties typed `never` are unchanged (`JsValue` reads, see
  [Primitive types](#primitive-types)), and so are constructors, which
  always catch.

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
#[wasm_bindgen(method, js_name = "toString")]
pub fn to_string_with_options(this: &PlainDate, options: &PlainDateToStringOptions) -> String;
#[wasm_bindgen(method, catch, js_name = "toString")]
pub fn try_to_string_with_options(/* … */) -> Result<String, JsValue>;

impl core::fmt::Display for PlainDate {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.try_to_string().map_err(|_| core::fmt::Error)?)
    }
}
```

* Only the bare `to_string` binding is replaced. The catching
  `try_to_string` stays, typed by the error model (`@throws`,
  `--error-type`), and is the form that keeps the JS error. Under
  `--fallible` the single catching form is `try_to_string` too, since
  `to_string` belongs to `ToString`. A throwing `toString` makes `fmt`
  return `fmt::Error`, which `format!` and `.to_string()` turn into a
  panic.
* `@throws {never}` leaves no catching form, so `fmt` calls a private
  `__to_string` extern instead.
* The overloads with parameters (`to_string_with_options`) and the
  per-monomorphization `to_string_js_string` variant keep their
  bindings.
* A `toString` that takes a required parameter or doesn't return
  `string` is an ordinary method.
* `Display` is not inherited by a subclass, but `.to_string()` is still
  found on the parent through `Deref`.

## `Promise<T>` returns become `async fn`

```ts
function fetch(url: string): Promise<Response>;
```

emits an async signature with `catch` (beside the sync
[`_promise` form](#name_promise--the-un-awaited-form)):

```rust
#[wasm_bindgen(catch)]
pub async fn fetch(url: &str) -> Result<Response, JsValue>;
```

* The async + catch form is already fallible — no `try_fetch` companion.
  Its `Err` is the promise's rejection. A function that throws before it
  returns a promise is not one an `async fn` import can call: wasm-bindgen
  awaits the returned value without looking at the caught exception. Its
  `_promise` form under `--fallible`, or `--promise-returns promise`,
  reports that throw, as the promise's rejection.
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
#[wasm_bindgen(js_name = "fetch")]
pub fn fetch_promise(url: &str) -> Promise<Response>;

// --fallible
#[wasm_bindgen(catch, js_name = "fetch")]
pub fn fetch_promise(url: &str) -> Promise<Response>;
```

* The suffix is appended after any `_with_X` disambiguator
  (`fetch_with_init_promise`), as `_js_string` is.
* A function whose result is a promise is an async function, and its
  failures are the rejection
  ([IR.md §16](IR.md#16-async)), which travels inside the promise
  (`Promise<T, E>: IntoFuture<Output = Result<T, E>>`). So the form
  returns `Promise<T>` under every policy, wherever the callable is
  bound (a module, the global object) and whether or not it is declared
  `async`. Under the default policy it is plain, like every other sync
  primary, and a synchronous throw traps. Under `--fallible` it catches,
  and wasm-bindgen returns a synchronous throw as a promise rejected
  with it. `@throws {never}` makes it plain again.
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
#[wasm_bindgen(js_name = "parse")]
pub fn parse_promise(input: &str) -> Promise<Number, TypeError>;
#[wasm_bindgen(catch)]
pub async fn text() -> Result<String, JsValue>;
#[wasm_bindgen(js_name = "text")]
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
    promise's rejection, so `--fallible` changes nothing, and awaiting
    it yields `Result<T, E>`.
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
| `Promise<A \| B>` (erased)      | `Result<AOrB, E>`             | `Promise<AOrB>`               | `Promise<JsValue>`           |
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
| `AsyncIterator<T>`       | `js_sys::AsyncIterator<T>`      |
| `AsyncIterableIterator<T>` | `js_sys::AsyncIterator<T>`    |

The inner `T` lowers like any other generic argument: type
parameters lower to a bare ident (with the surrounding method or
type carrying a `<T: ::wasm_bindgen::JsGeneric>` bound), tuples
become `ArrayTuple<…>`, primitives become their JS wrapper forms.

## `Iterable<T>` returns synthesize a wrapper with `[Symbol.iterator]()`

`Iterable<T>` is the **protocol** — an object exposing
`[Symbol.iterator](): Iterator<T>`, distinct from the iterator
itself. wasm-bindgen has no inline way to express this, so top-level
occurrences in return position are hoisted into a synthesized extern
type:

```ts
interface SyncKvStorage {
  list<T>(): Iterable<[string, T]>;
}
```

becomes:

```rust
pub type SyncKvStorageList<T: ::wasm_bindgen::JsGeneric = JsValue>;

#[wasm_bindgen(method, js_name = "[Symbol.iterator]")]
pub fn iterator<T: ::wasm_bindgen::JsGeneric>(
    this: &SyncKvStorageList<T>,
) -> Iterator<ArrayTuple<(JsString, T)>>;

#[wasm_bindgen(method)]
pub fn list(this: &SyncKvStorage) -> SyncKvStorageList;
```

The wrapper's name follows the existing `<Parent><Member>`
convention (with dedup on collision), mirroring anonymous-interface
parameter synthesis. `AsyncIterable<T>` synthesizes the analogous
wrapper keyed on `[Symbol.asyncIterator]`. The bracketed `js_name`
form matches wasm-bindgen's computed-property syntax for symbol-keyed
methods. Nested occurrences (inside unions, arrays, etc.) are not
synthesized — they erase to `JsValue`, matching the existing
parameter-synthesis limitation.

Type parameters mentioned by the iteration item bubble up onto the
synthesized wrapper, so `Iterable<[string, T]>` produces
`<Parent>List<T>` rather than erasing `T`. The method returning it
still has no argument to infer `T` from, so it hands back the wrapper
at its default (see [uninferrable type
parameters](#uninferrable-method-type-parameters)).

## `[Symbol.iterator]()` makes a reference iterable

A declared `[Symbol.iterator]()` binds as `iterator()` with its
`try_iterator` companion, like the one a synthesized `Iterable<T>`
wrapper has, and either makes a reference to the type iterable:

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
`try_iterator()` and `Iterator::next()` catch it.

On a generic type the impl bounds each item type that names a parameter
by `JsGeneric + FromWasmAbi`, which is what js-sys needs to read it out
of the iterator with and without `js_sys_unstable_apis`. Async iteration
has no such impl: a declared `[Symbol.asyncIterator]()` binds as
`async_iterator()` with its `try_async_iterator` companion, under
`js_name = "[Symbol.asyncIterator]"`, returning the type it declares.

## In-scope generic type parameters

Bare type-parameter references (`T` in `put<T>(value: T)`) survive
codegen as `<T: ::wasm_bindgen::JsGeneric>` declarations rather than
being erased:

```ts
interface KeyValueStore {
  put<T>(key: string, value: T): void;
  get<T = unknown>(key: string): T | undefined;
}
```

becomes:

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
first, so `Details<Id>` with `type Id = string` is also `Details<String>`, and
a union with a single common type lowers as that type (`Details<"a" | "b">` is
`Details<String>`). [Enums](#string-and-numeric-enums) are native leaves too,
so they stay named (`Details<Mode>`, `Details<Level>`), and an awaited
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
except for a top-level string list (below), or when a top-level union becomes
a [dynamic-union enum](#erased-return-position-unions-become-dynamic-union-enums):
`"a" | "b"` returns its enum only.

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
   Row<T>`) where the default has `of(items: &[JsValue]) -> Row` and
   `of_typed::<T>`.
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
`list_typed_promise`, `try_scan_typed`. Each overload of a method or free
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
pub fn schedule(this: &Store, callback: &Function, args: &[JsValue]) -> f64;
```

### Keyed members

A type parameter bounded by `keyof` a map, where another argument is
typed by an index of that map, ties a string to a type: the key passed
picks the property that types the rest of the call. The plain name reads
it erased, as it always has: the key is a `&str`, and the index is the
type every key gives. A `_typed` twin states the relation. It takes the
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
    pub fn add_event_listener_typed<K: MapKey<EventMap>>(&self, handler: &Function<fn(K::Value) -> Undefined>);
}
impl Socket {
    pub fn add_event_listener_typed<K: MapKey<SocketEventMap>>(&self, handler: &Function<fn(K::Value) -> Undefined>);
}

socket.add_event_listener_typed::<socket_event_map::Message>(&on_message); // fn(MessageEvent)
socket.add_event_listener("message", &on_event); // fn(Event), as before
```

* `MapKey` is emitted once, with a module per declared map a twin can
  be called with: the map's name in snake case, holding a marker per
  property in Pascal case. A property whose type isn't a non-generic
  class or interface has no marker.
* The twin wraps the plain binding, passing `K::KEY` for the key, so it
  is the same under `--experimental-generic-mono`. `_typed` closes the
  name as it does for an
  [uninferrable parameter](#uninferrable-method-type-parameters):
  `try_add_event_listener_typed`,
  `add_event_listener_with_event_listener_object_typed`.
* A subclass derefs to its parent at the parent's default map, so where
  the map is the parent's type parameter, each non-generic class that
  extends the parent at a declared map has the twin over that map
  (`Socket` above).
* An open map (`Record<string, Event>`) has no markers, since any
  string is a key: the plain name is its only reading.
* A member keeps the plain name alone where the twin couldn't state it:
  a keyed return, a chained or literal index
  (`AiModelList[Name]["inputs"]`), a literal-keyed overload, a member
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
  an alias of an erased union) the whole default is `JsValue`, type
  arguments included. Under `--experimental-generic-mono` a `string`,
  `number` or `boolean` default is the native type a written argument
  is there: `declare class Foo<T = string>` is
  `pub type Foo<T = String>;`, a `number` default is `f64` and a
  `boolean` one `bool`, so the bare `Foo` reads its value as a
  `String`. Any other default is the same in both modes (`T = Date`,
  `T = unknown`). Rust accepts defaults only on the type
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
* Constructors and static methods have no `this`, so they declare
  only the type-level parameters their own signature mentions. A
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
* `extends Foo<X>` lowers to `extends = Foo` — the attribute cannot
  carry generic arguments, and the defaults make the bare head valid.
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

A type parameter whose constraint is a primitive — `string`, `number`,
`boolean`, `bigint`, a union of literals of one of those, or `keyof X`
(a union of property names, read as `string`) — can only be
instantiated with subtypes that share the primitive's ABI, so a Rust
generic would only ever be `JsString` under another name. The
parameter is dropped from the declaration and reads as the primitive;
references that pass an argument for it drop that argument so the
remaining ones line up:

```ts
interface KVNamespace<Key extends string = string> {
  get(key: Key): Promise<string | null>;
  list<Metadata = unknown>(): Promise<KVNamespaceListResult<Metadata, Key>>;
}
interface Env { TYPED: KVNamespace<"a" | "b">; }
```

```rust
pub type KVNamespace;
pub async fn get(this: &KVNamespace, key: &str) -> Result<Option<String>, JsValue>;
pub async fn list(this: &KVNamespace) -> Result<KVNamespaceListResult, JsValue>;
pub fn typed(this: &Env) -> KVNamespace;
```

(`list`'s own `Metadata` reads at its default, as no argument infers it,
beside `list_typed`; see [uninferrable type
parameters](#uninferrable-method-type-parameters).)

Method-level parameters follow the same rule
(`tag<Level extends "info" | "warn">(level: Level)` → `level: &str`).

The arguments are dropped once every input is parsed, before codegen and
before [type-level evaluation](#type-level-evaluation), wherever the
reference sits: inside `keyof`, an indexed access, a mapped type or an
inline object literal too, so `Slot<"a", number>["value"]` against
`interface Slot<K extends string, V>` reads `V` as `number`, not `"a"`.
Everything downstream sees `KVNamespaceListResult<Metadata>`. In
per-monomorphization mode, the erased `Key` therefore adds no
`list_js_string` variant.

A type alias's parameters don't erase, even primitive-constrained ones:
evaluation instantiates the alias at its arguments, which reading `K` as
`string` would lose. `Flags<"x" | "y">` against `type Flags<K extends
string> = { [P in K]: boolean }` is a dictionary with `x` and `y`
(`FlagsXOrY`). An alias that evaluation leaves alone lowers to its own
name: `params: Params<P>` against `type Params<P extends string = any> =
Record<P, string | string[]>` is `Params`, with `pub type Params =
Object;`. An object-type alias promoted to an interface (`type Shape<K
extends string> = { key: K }`) is an interface, and erases like one.

### Generic hoisting for parameters

TypeScript accepts any `Request<M, C>` where `Request<unknown,
CfProperties>` is expected, through covariance. The erased Rust form
`&Request<JsValue, JsValue>` would take only that one instantiation,
so a caller holding a `Request<MyMeta, MyCf>` would have to upcast it
and lose its type. So when a parameter's own type is a generic class or
class-like interface and one of its argument positions lowers to the
top type `JsValue` (a default, `unknown`/`any`, an erased union), that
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
pub fn set_value(value: impl ::wasm_bindgen::JsStringLike);
#[wasm_bindgen(js_name = "setValue")]
pub fn set_value_with_f64(value: f64);
pub fn has_key(key: impl ::wasm_bindgen::JsStringLike) -> bool;
#[wasm_bindgen(js_name = "hasKey")]
pub fn has_key_with_f64(key: f64) -> bool;
#[wasm_bindgen(js_name = "hasKey")]
pub fn has_key_with_symbol(key: &Symbol) -> bool;
pub fn send(to: &Target);
#[wasm_bindgen(js_name = "send")]
pub fn send_with_str(to: impl ::wasm_bindgen::JsStringLike);
#[wasm_bindgen(js_name = "send")]
pub fn send_with_f64(to: f64);
```

A named alias of the union (`type Id = string | number`) is one
binding instead, taking the alias's own trait (`lookup(id: impl Id)`,
see [named union aliases](#named-union-aliases)). The `js_sys`
primitive-union marker traits (`JsNumberOrStringLike` and the rest) are
not emitted. Return positions are unchanged: an erased
union still becomes a
[dynamic-union enum](#erased-return-position-unions-become-dynamic-union-enums).

## `@throws` JSDoc → typed error

```ts
/**
 * @throws {ImagesError} if upload fails
 */
upload(file: File): Promise<ImageMetadata>;
```

emits `Result<ImageMetadata, ImagesError>` instead of `Result<_,
JsValue>`. Recognised forms:

* `@throws {TypeError} when foo` — single type
* `@throws {TypeError | RangeError} when bar` — inline union
* `@throws {@link ImagesError} if foo` — `{@link X}` collapses to `X`
* `@throws {never}` — declares the callable never throws (see below)
* Multiple `@throws` lines aggregate into one effective union
* `@throws Sentence describing condition.` — pure prose, no structured
  type extracted

The original prose surfaces in the rendered doc as an `## Errors` section.

On a callable returning a `Promise`, `@throws` names what the promise
rejects with, a synchronous throw included: a function whose result is a
promise fails by rejecting it ([IR.md §16](IR.md#16-async)). The IR is
`future<T>` without the tag, `future<T, E>` for `@throws {E}` and
`future<T, never>` for `@throws {never}`. `@tw-rejects`, which named the
rejection apart from the throw, is gone: a line of it is dropped from
the doc with a warning.

### `--error-type <path>` — configurable default error

Without `@throws`, fallible bindings default to `Result<T, JsValue>`.
`--error-type <path>` (library: `GenerateOptions::error_type`) replaces
that default with any Rust type path. wasm-bindgen's `catch` lowers to
`take_last_exception()?`, so the type only has to implement
`From<JsValue>`; a project can route every untyped failure into its own
error enum. Bindings whose `@throws` JSDoc names a specific type still
use that type — the flag is purely about the *default*.

```ts
upload(file: File): Promise<void>;
```

emits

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

Getters and setters are infallible: property access in JS does not
normally throw, and a `Result` on every field read would be noise. A
getter annotated `@throws {X}` is the exception. It emits `getter,
catch` returning `Result<T, X>`, for instance and static getters alike.
This applies with or without `--fallible`: there is no `try_` form for a
getter, so an explicit annotation has only one possible lowering.
Setters never catch.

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

### `--error-enum [NAME]` — `@throws` types become one enum

Without the flag, `@throws {TypeError | RangeError}` lowers through the
[subtyping LUB](#subtyping-lub-across-unions) to `Result<T, Error>`, and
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
    DOMException(DOMException),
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

### `@throws {never}` — opting out of fallible variants

`@throws {never}` is the explicit "this never throws" annotation. It
combines TypeScript's bottom type with JSDoc to tell ts-gen to skip
the fallible variants for the callable:

```ts
class NeverThrows {
  /**
   * @throws {never}
   */
  safeOp(x: number): string;

  /**
   * @throws {never}
   */
  loaded(): Promise<Loaded>;
}

/**
 * @throws {never}
 */
declare function pureCompute(x: number): number;
```

emits:

```rust
// Sync methods/functions: no `try_<name>` companion.
#[wasm_bindgen(method, js_name = "safeOp")]
pub fn safe_op(this: &NeverThrows, x: f64) -> String;

// Async methods/functions: no `Result` wrapper, no `catch`.
#[wasm_bindgen(method)]
pub async fn loaded(this: &NeverThrows) -> Loaded;

#[wasm_bindgen(js_name = "pureCompute")]
pub fn pure_compute(x: f64) -> f64;
```

Compare to a plain sync method, which emits both forms:

```rust
pub fn frobnicate(this: &Foo) -> String;             // panic on throw
pub fn try_frobnicate(this: &Foo) -> Result<String, JsValue>;
```

#### Rules

* **Sync callables** with `@throws {never}` get *only* the primary
  binding — no `try_<name>` companion is emitted. Under `--fallible`
  the primary drops its `catch` and returns `T` directly.
* **Async callables** (returning `Promise<T>`) drop the `Result<T, _>`
  wrapper and the `catch` attribute. The binding becomes
  `pub async fn foo() -> T`; its `foo_promise` form is plain under
  every policy.
  In the IR its future never rejects: `foo(): future<T, never>`.
* **Constructors** catch by default (JS `new` can throw); annotated
  `@throws {never}` the binding drops `catch` and returns the type
  bare (`pub fn new(name: &str) -> Foo`). wasm-bindgen accepts a
  non-`catch` constructor; a throw then aborts like any other
  unguarded import.
* **`never` returns** contradict the annotation and win: it is ignored
  and the callable keeps only its catching form (see
  [`never` returns](#never-returns-keep-only-the-catching-form)).
* **Setters** never throw and never get `try_` variants regardless,
  so the annotation is a no-op there too.
* **Mixed annotations** like `@throws {never | TypeError}` collapse to
  `@throws {TypeError}` (since `T | never` is just `T` in TS) — the
  `never` arm is absorbed and the residual type drives codegen as
  usual.
* **Rendered doc**: `@throws {never}` lines do *not* contribute to
  the `## Errors` section. By definition there are no errors to
  document.

## Inline wrappers

Everything ts-gen emits is an `extern "C"` binding, except where the
extern ABI cannot express the declared type. There, the extern binding
is emitted under a private name and a non-extern `pub fn` of the public
name converts over it. The rule is narrow on purpose: a wrapper is
never emitted for ergonomics, only where no extern signature can carry
the type, and the extern form stays reachable (within the module) under
a `__`-prefixed name (`__<name>`). Four constructs qualify today:

* **`null` arms.** The extern ABI has no type that only admits `null`,
  so `f(x: T | null)`'s `f_with_null()` binds `__f_with_null(x:
  &JsValue)` and passes `&JsValue::NULL` (see [Writes](#writes)).
* **Named union alias arguments.** An extern argument cannot be
  `impl Into<T>`, so `f(x: PlainDateLike)` binds `__f(x: PlainDateLike)`
  and the wrapper converts its `impl Into<PlainDateLike>` argument (see
  [named union aliases](#named-union-aliases)). A literal or `null`
  arm's wrapper converts the same way. Under
  `--experimental-generic-mono` the extern takes the alias's trait,
  `impl PlainDateLike`, itself, and needs no wrapper.
* **Overloads keyed by a string literal**, below.
* **Literal fields of a dictionary argument**, after it.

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
    pub async fn get(this: &KVNamespace, key: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_text(this: &KVNamespace, key: &str, arg1: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_json(this: &KVNamespace, key: &str, arg1: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, catch, js_name = "get")]
    async fn __get_array_buffer(this: &KVNamespace, key: &str, arg1: &str) -> Result<Option<ArrayBuffer>, JsValue>;
    // …
}
impl KVNamespace {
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
  overload's literal union is the IR's, taken whole
  (`CompressionStream::new(format: GzipOrDeflateOrDeflateRaw)`), a
  number literal union a C-style one (`enum V0OrV1 { N0 = 0, N1 = 1 }`),
  and it stays whole beside another overload's lone literal:
  `exportKey(format: "jwk", …)` beside `exportKey(format: "raw" |
  "pkcs8" | "spki", …)` is `export_key_jwk(key)` and
  `export_key(format: RawOrPkcs8OrSpki, key)`. A union holding a plain
  `string` arm (`"a" | "b" | string`) keeps the plain `&str` binding,
  since the plain form already covers it.
* A **lone literal** is the cohort of one. A parameter that can hold
  only one string literal is a constant of the call, not a parameter,
  as the IR states it (`@js(args = ("Set-Cookie")) getAll()`, IR.md §7):
  the binding drops it and passes the literal. The literal is written in
  place or named by an alias of it, which declares no type (IR.md §13):
  with `type WakeLockType = "screen"`, `request(type?: WakeLockType)`
  binds `request()` and `request_screen()`.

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
      #[wasm_bindgen(method, js_name = "getAll")]
      fn __get_all(this: &Headers, arg0: &str) -> Vec<String>;
      pub fn close(this: &File);
      // …
  }
  impl Headers {
      pub fn get_all(&self) -> Vec<String> {
          self.__get_all("Set-Cookie")
      }
  }
  impl File {
      pub fn seek(&self) { /* "start" */ }
      pub fn seek_with_offset(&self, offset: f64) { /* "start" */ }
      pub fn close_now(&self) { /* "now" */ }
  }
  impl BrowserRun {
      pub fn quick_action_pdf(&self, options: &PdfOptions) -> Response { /* "pdf" */ }
      pub fn quick_action_screenshot(&self, options: &ScreenshotOptions) -> Response { /* … */ }
  }
  ```

  A literal every binding of the callable passes is the callable's
  constant, and names nothing: `get_all()`, and `seek()` beside
  `seek_with_offset(offset)`, which their remaining parameters name as
  they do any bindings. Where the callable has a binding that doesn't
  pass it, the literal tells its own apart and names them, as a cohort's
  arm is named: beside the call that omits it (`close()` and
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
  the literal's own union (`"a" | string`) covers it, and stays the one
  `&str` parameter. Its extern is named after it (`__get_all`,
  `__close_now`). Constructors, statics and free functions follow, a
  `buffer` result still reads as its bytes beside its `_js_buffer`
  handle (see [Buffers](#buffers)), and an open generic class's
  constructor keeps its `_typed` twin (`LoneClass::<T>::new_typed()`).
* Literal unions repeated across overloads (`tag(m: "a" | "b")` beside
  `tag(m: "b" | "c")`) are an enum each, as the IR has a union each: `tag(m:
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
* The `_promise` and `try_` companions follow per arm
  (`get_json_promise`, `try_describe_raw`) over their own extern
  (`__get_json_promise`, `__try_describe_raw`), and so, under
  `--experimental-generic-mono`, does the `_js_string` return variant
  (`describe_raw_js_string` over `__describe_raw_js_string`). The prefix,
  rather than a suffix, keeps a private binding from reading as one of
  these public variants.
* A plain `null` arm beside the enum keeps `_with_null` (see
  [Writes](#writes)): `mode(kind: "x" | "y" | null)` gives `mode(kind:
  XOrY)` and `mode_with_null()`.
* A generic receiver (`KVStore<Key>`) gives `impl<Key: JsGeneric>
  KVStore<Key>`; the method's own type parameters stay on the wrapper
  fn. A static's wrappers go where wasm-bindgen puts the static: one
  returning its own type hoists those type arguments
  (`impl<T> Boxed<T>`), a bare one binds the type's defaults (`impl
  Boxed`). A wrapper repeats its extern's `where` clause, since it calls the
  extern under the same bounds: the ABI traits a generic import states
  under `--experimental-generic-mono` (`Key: IntoWasmAbi`), and an
  awaited carrier's (`Option<ExpectedValue>: FromWasmAbi` on
  `get_json`).
* A `null` arm beside the enum (`pick(kind: "a" | "b", x: T | null)`)
  is named `_with_null` as a lone `null` arm is. Its wrapper drops the
  `null` parameter and passes `&JsValue::NULL`, over a
  `__pick_with_null` extern taking `&JsValue` there; a type parameter
  only that position named is dropped from both:

  ```rust
  extern "C" {
      pub fn pick(this: &Picker, kind: AOrB, x: &ArrayBuffer);
      fn __pick_with_null(this: &Picker, kind: AOrB, x: &JsValue);
  }
  impl Picker {
      pub fn pick_with_null(&self, kind: AOrB) {
          self.__pick_with_null(kind, &JsValue::NULL)
      }
  }
  ```
* Doc comments move to the wrappers; the extern binding is not `pub`.
* Setters are exempt: `set_disposition("inline")` takes the value. A
  setter taking a named union alias is wrapped like any binding
  (`set_relative_to(&self, val: impl Into<ZonedDateTimeLike>)`).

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
    async fn __get_array_buffer_with_options(this: &KVNamespace, key: &str, options: &GetOptions) -> Result<Option<ArrayBuffer>, JsValue>;
}
impl KVNamespace {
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
* Only a required field typed by exactly an unbounded type parameter is
  filled. One the declaration types by a literal (`mode: "byob"`) is set
  by the dictionary's own factories ([literal-type discriminator
  collapse](#literal-type-discriminator-collapse)), and a parameter
  bounded by literals takes its enum.
* A dictionary whose every field is such a constant, declared literals
  included, leaves the caller nothing to set: its parameter is dropped
  and the wrapper makes the object. Where that collides with the
  overload omitting it, the literal names it.

```ts
getReader(): ReadableStreamDefaultReader;
getReader(options: { mode: "byob" }): ReadableStreamBYOBReader;
```

```rs
pub fn get_reader(this: &ReadableStream) -> ReadableStreamDefaultReader;
impl ReadableStream {
    pub fn get_reader_byob(&self) -> ReadableStreamBYOBReader {
        let options = Object::new();
        let _ = Reflect::set_str(&options, &"mode".into(), &"byob".into());
        self.__get_reader_byob(options.unchecked_ref())
    }
}
```

## `@tw-abi` JSDoc → Rust scalar

TS `number` lowers to `f64`, which is wrong-shaped for most of the
numbers a platform API actually carries (`status: number` is a `u16`,
`port: number` a `u16`, `limit: number` a `u32`). A `@tw-abi` tag forces
the Rust scalar; wasm-bindgen converts the JS number at the boundary:

```ts
interface Response {
  /** @tw-abi u16 */
  readonly status: number;
  /**
   * @tw-abi status: u16
   * @tw-abi u32
   */
  withStatus(status: number, reason?: string): number;
  /** @tw-abi u32 */
  count(): Promise<number>;
}
```

```rust
pub fn status(this: &Response) -> u16;
pub fn with_status(this: &Response, status: u16) -> u32;
pub async fn count(this: &Response) -> Result<u32, JsValue>;
```

* `@tw-abi <type>` applies to the member's own type: a property (getter,
  setter and builder method alike) or a callable's return.
* `@tw-abi <param>: <type>` applies to the named parameter of a method,
  constructor or function; several tags may be stacked.
* The scalar replaces the leaf through `| null` / `| undefined` and an
  optional declaration (read as `Option<u16>`), `T[]` (`Vec<u8>` /
  `&[u8]`) and a promise return's `Promise<…>` (`Promise<u32>`,
  `Promise<Option<u32>>`).
* A generic handle's argument must be a JS type, so inside one the
  tagged leaf keeps the JS number it narrows: `Number`, or `BigInt` for
  `u64`/`i64`. A `Promise<number>` getter or argument is
  `Promise<Number>`, `number[][]` is `Vec<Array<Number>>` and
  `(number | null)[]` is `Vec<JsNullable<Number>>`; the tag still
  applies where the leaf reaches a Rust position.
* Accepted scalars: `u8 u16 u32 u53 u64 i8 i16 i32 i53 i64 f16 f32
  f64`. On a `bigint` leaf only `u64`/`i64` apply, crossing as a JS
  `BigInt`. On a `number` leaf a `u64`/`i64` is the `u53`/`i53` a JS
  number holds exactly, read as `wasm_bindgen::SafeInteger<u64>` /
  `SafeInteger<i64>`, which crosses as a number; `f16` stays `f64`,
  since Rust has no stable `f16`. An unknown scalar, an incompatible
  leaf, or a parameter name that does not exist is an error diagnostic
  and the tag is ignored.

Why a JSDoc tag rather than a branded alias (`type u16 = number`): the
alias form needs the upstream declaration to *use* the alias, which an
upstream file never does, so annotations would still have to be
layered on — and a tag reads as what it is, a Rust-side refinement,
while a `u16` alias in `.d.ts` suggests a TS-level distinction that
does not exist.

## `--annotate` side files

Upstream declaration files (`@cloudflare/workers-types`,
`lib.dom.d.ts`) carry no `@tw-abi`, `@throws` or `{@slice}` tags, and editing a
vendored copy does not survive an upgrade. `--annotate` takes side
`.d.ts` files that re-declare **only the members they tag**; the tags
are applied to the input's declarations by declaration name and member
name, and the side file is otherwise not emitted:

```ts
// annotations.d.ts
interface Response {
  /** @tw-abi u16 */
  readonly status: number;
  /** @throws {TypeError} if the body has already been used */
  clone(): Response;
}
interface Console { /** @throws {never} */ log(...data: any[]): void; }
declare abstract class Cache { /** @tw-abi ttl: u32 */ put(url: string, ttl?: number): Promise<void>; }
```

```sh
ts-gen --input node_modules/@cloudflare/workers-types/index.d.ts \
       --annotate annotations.d.ts …
```

* `@tw-abi` applies as if written on the input member; a property's tag
  reaches its setter too. Parameters match by name.
* A `{@slice}` tag in a side `@param` applies to the input's parameter of
  that name, whatever type the side file gives it.
* `@retype` makes the side member's own type replace the input's: a
  property getter's type, or the return of every overload of a method or
  function. It is for an input type that erases what the API produces
  (`get body(): ReadableStream | null`, a stream of bytes), so the side
  file writes the type it wants:
  `/** @retype */ readonly body: ReadableStream<Uint8Array> | null;`. A
  property's setter keeps its own type.
* A side property with no setter (`readonly url: string`, `get url()`)
  makes the input's read-only: its setter is not emitted. Upstream drops
  `readonly` on properties the runtime defines read-only (workers-types'
  `Response.status`, `WebSocket.url`), whose setters throw a `TypeError`.
  Such a member counts as tagged; a side file that tags a writable
  property declares it writable (`/** @tw-abi u16 */ status: number;`).
* `@throws` replaces the input member's failure mode. Getters are
  infallible, so on a property it contributes only its doc.
* A side member applies to every overload of the input method or
  function, and the `## Errors` section its `@throws` renders is
  appended to the input's doc once. The rest of the side doc is not
  carried over, so a member copied from upstream with its description
  does not repeat it. Overloads may differ in return
  type (`delete(key): Promise<boolean>`, `delete(keys: string[]):
  Promise<number>`), so a return `@tw-abi` applies to the overloads that
  can carry it.
* A declaration, member or parameter named in the side file that does
  not exist in the input fails the run, so a typo cannot silently miss
  a binding; so does an invalid `@tw-abi` tag, or one whose scalar the
  input's type cannot carry. Side members without tags are ignored,
  whatever their description.
* Only classes, interfaces and functions can be annotated: a
  `declare namespace`, `declare module`, variable, or alias that sets no
  type-parameter default (see below) in the side file fails the run
  rather than being skipped, as does a bare name
  that the input declares more than once (globally and inside a
  module), since names are matched without scope.
* A side declaration's type-parameter defaults replace the input's, by
  parameter name; a default for a parameter the input lacks fails the
  run. The output changes wherever a default is read: a class or
  interface default becomes the emitted Rust default, and an alias's
  expansion takes it. The `annotate` fixture, modelled on
  workers-types, declares `Request<Meta = unknown, Cf = CfProperties>`
  and `RequestInfo<Meta = unknown, Cf = CfProperties> = Request<Meta,
  Cf> | string`, where `Cf` defaults to a union of the incoming and
  outgoing shapes (`CfProperties = Incoming | Outgoing`), which erases.
  The side file's `interface Request<Meta = unknown, Cf = Incoming>`
  makes the emitted type `Request<Meta: JsGeneric = JsValue, Cf:
  JsGeneric = Incoming>`, so a bare `Request` reads `cf()` as
  `Incoming`. Its `type RequestInfo<Meta = unknown, Cf = Incoming> = …`
  (whose target is ignored) makes the expansion `Request<JsValue,
  Incoming>`, which is now `Request`'s defaults and so collapses to the
  bare name: `fetch(input: &Request)`.
* The side file may use `interface` for a class and need not repeat
  type parameters or parameter types other than tagged ones; only names
  matter.

## `--attr` annotations

`--attr` states on the command line what a side file states: an
annotation at a JS path. It takes `path=attr` pairs, separated by commas
outside parentheses, and may be repeated:

```sh
ts-gen --input index.d.ts \
       --attr "Response.status=abi(u16),Response.status=readonly" \
       --attr "Cache.put.ttl=abi(u32),Response.clone=throws(TypeError)" …
```

A value in parentheses needs quoting in the shell, which would read the
parentheses itself.

The pairs are written out as a side file of the members they name and
applied as `--annotate` applies one, after any side files, so the rules
above hold: the same matching, overloads and errors.

| `--attr` | side file |
|---|---|
| `Owner.prop=readonly` | `readonly prop: T;` |
| `Owner.member=abi(u16)` | `/** @tw-abi u16 */` on the member |
| `Owner.member.param=abi(u32)` | `/** @tw-abi param: u32 */` on the member |
| `Owner.member=throws(TypeError \| RangeError)` | `/** @throws {TypeError \| RangeError} */` |
| `Owner.member.param=slice(view)` | `/** @param param {@slice view} */` |
| `Owner.member=retype(ReadableStream<Uint8Array>)` | `/** @retype */` with that type |
| `Owner.member.param=once` | — (`@once` in the IR) |

* A path is `Owner.member`, `Owner.member.param`, `function` or
  `function.param`, in JS names; `Owner.constructor` names the
  constructor. `Owner` alone takes none of these.
* A name that is both an instance and a static member (an interface's
  `json()` and its `declare var`'s static `json()`) is an error, since the
  path can't say which: a side file's `static` can.
* Several attributes on one path repeat the path. A property that isn't
  `readonly` stays writable, unlike a side property declared without a
  setter.
* `once` marks a callback parameter called at most once, `@once` in the
  IR (IR.md §14). It shapes only the IR, so the Rust generator rejects it.
* An unknown target, an attribute its target can't take (`readonly` on a
  method, `slice` on a member, `throws` on a parameter), an unknown
  attribute name or a malformed value fails the run.

## Subtyping LUB across unions

`TypeRef::Union` resolution applies a Least Upper Bound across its members
based on the subtyping lattice in `codegen::subtyping`:

```text
TypeError                            -> Error
TypeError | RangeError               -> Error      (both subclass Error)
TypeError | string                   -> JsValue    (no shared ancestor below Object)
BadRequestError | NotFoundError      -> StreamError (when both extend StreamError)
"inline" | "attachment"              -> string     (literal-type widening)
1 | 2 | 3                            -> number
true | false                         -> boolean
"foo" | string                       -> string     (literal joined with primitive)
```

The lattice is built from:

* A static `BUILTIN_PARENTS` table for JS Error / DOM / collection /
  typed-array hierarchies.
* User-declared `class extends X` / `interface extends X` chains, walked
  through the codegen scope.

When the deepest common ancestor is `Object` (no useful narrowing), the
union erases to `JsValue` — the existing default — unless every member is
a shape (a dictionary or interface with no runtime class), which nothing
can tell apart: that union reads as the `Object` they all are, with a
warning. A user generic's type argument and a type parameter default keep
`JsValue`, which any instantiation passes. This rule is universal:
it applies to `@throws` unions and to any TS union return type.
[`--error-enum`](#--error-enum-name--throws-types-become-one-enum) opts
`@throws` unions out of the LUB in favour of a generated enum.

This LUB rule applies when lowering an actual union type. It does not
make generic containers distributive: `Array<TypeError | RangeError>`
is still a single `Array<Error>` type, and `Record<string, string |
number | boolean>` lowers as one `Object` binding rather than separate
record overloads for each value type.

### Intersections take their most specific member

Parsing normalises every intersection: nested `&` is inlined, repeats
and the identity elements `unknown` and `object` are dropped, since
`A & object` is `A`, and `any` absorbs the whole intersection as in
TypeScript. An inline `{ … }` lowers to `object`, so where an
intersection is not hoisted to an interface (see
[Intersections](#intersections) under anonymous interface synthesis)
the common required-field refinement collapses to the named type, and
`(string & {})` inside a union is the plain `string` arm. A single
survivor is used bare; none is `Object`.

Two or more surviving members reach codegen as an `Intersection` and
are lowered to a bound. `A & B` is a subtype of every member, so each
member is a sound upper bound and the only question is which is most
specific: a named member whose ancestor chain contains all the others.
Unrelated members are typed as the first of them that names a declared
type; with none it is `JsValue`:

```text
Options & { onlyIf: Conditional }    -> Options     (literal refines Options)
"a" | "b" | (string & {})            -> "a" | "b" | string
T & { id: string }                   -> T
Derived & Base                       -> Derived     (Derived extends Base)
Derived & any                        -> any
{ a: string } & { b: number }        -> Object
Derived & Unrelated                  -> Derived     (no member subtypes the other: the first)
string & number                      -> JsValue     (no declared member)
```

The IR reads an intersection as the member that is every other, wherever
it's listed (`Base & Derived` is `Derived`, and `D1Meta &
Record<string, unknown>` is `D1Meta`, as every object is an open record),
and with none as its first named member. A read and a write take that
one type alike, so a write of unrelated members is typed as the first of
them and accepts a value that is only that part:

```rust
pub fn covered(this: &Store, value: &Derived); // `value: Base & Derived`
pub fn unrelated(this: &Store, value: &Derived); // `value: Derived & Unrelated`
pub fn set_stamp(this: &Settings, val: &Moment); // `stamp?: Moment & Tagged`
```

The IR states the member alone, so no binding warns of the parts it
leaves out; `--ir` reports them where it lowers the type (`` `Derived &
Unrelated` reads as `Derived` alone ``). An alias that doesn't hoist is
declared as that member too, with a warning naming it (`type Via =
ProviderOf<string> & { y: string }` is `pub type Via =
Provider<Array<JsString>>;`).

An inline `{ … }` beside a named type, where the intersection doesn't
hoist (a property, a free function's parameter), is a member of its own:
the dictionary the IR names for it. Neither is the other, so
`botManagement: Base & { ja3Hash: string }` reads and writes `Base`; a
method's parameter of that type hoists to an interface extending `Base`
and writes that.

Otherwise, in argument position the bound accepts slightly more than TypeScript
does; in a return position that does not hoist (a free function, a
property; a method's `A & { … }` return is hoisted, see
[Method return position](#method-return-position)) the literal's extra
fields are not reachable. Neither is unsound at the ABI.

### Erased return-position unions become dynamic-union enums

When a top-level return-position type is a union that would
otherwise erase to `JsValue` (no useful LUB), ts-gen synthesises a
`#[wasm_bindgen]` enum and uses it as the return type. The enum's
variants are tuple variants — one per TS union member — whose
payload type is the regular return-position lowering of that
member. wasm-bindgen handles dispatch at the JS↔Rust boundary by
trying the variants in source order; see [Dynamic Unions in the
wasm-bindgen guide](https://rustwasm.github.io/wasm-bindgen/reference/types/enums.html#dynamic-unions).

```ts
interface EmailAttachment {
  readonly content: string | ArrayBuffer | ArrayBufferView;
}
```

emits:

```rust
#[wasm_bindgen(private)]
#[derive(Clone, Debug)]
pub enum StrOrBuffer {
    String(String),
    ArrayBuffer(ArrayBuffer),
    ArrayBufferView(Uint8Array),
}

// inside the extern block:
pub fn content(this: &EmailAttachment) -> StrOrBuffer;
```

#### Derives

A synthesised enum derives what a declared one does, so a read can be
compared, printed and kept. One of only literal variants (`"a" | "b"`,
`0 | 1 | 2`) is a plain value like a
[string or numeric enum](#string-and-numeric-enums), deriving
`Debug, Clone, Copy, PartialEq, Eq`; one with a tuple variant holds a
`String` or a JS handle, so it derives `Clone, Debug`, as a
[named union alias](#named-union-aliases) does.

```rust
#[wasm_bindgen(private)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstrainOrReject {
    Constrain = "constrain",
    Reject = "reject",
}

assert_eq!(options.overflow(), Some(ConstrainOrReject::Constrain));
```

#### Shape arms go last

The tuple arms dispatch in order through `dyn_into`, and a
[shape](#shapes-have-no-runtime-class) or `Object` arm (`object`,
`Record<K, V>`, an inline object type) accepts any object, so it would take the values of every arm after it. Such an arm
is moved after the others, before a trailing `JsValue` catch-all. One
shape arm keeps its type and, as the last tuple arm, makes the enum
`#[wasm_bindgen(fallback)]`, which wasm-bindgen recommends for an arm
with no runtime witness: whatever the earlier arms don't take lands
there. Two or more shape arms can't be told apart at runtime, so they
collapse into one `Object(Object)` arm, with a warning. A union left
with only that arm [erases](#arms-a-read-can-tell-apart) instead.

```ts
declare function pick(): RoundingOptions | Ticket;
declare function pickAny(): RoundingOptions | Init | Ticket;
```

```rust
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum RoundingOptionsOrTicket {
    Ticket(Ticket),
    RoundingOptions(RoundingOptions),
}
#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum TicketOrObject {
    Ticket(Ticket),
    Object(Object),
}
```

#### Naming

The IR names no union ([IR.md §8](IR.md#unions)): it writes one by its
arms where it's used, and a union alias where a use names the alias. The
enum's name is Rust's.

An enum is named by the first top-level `type` alias without type
parameters whose target is its union, in declaration order, whichever
use reads it first, and by its arms where no alias is of it.

```ts
type IDBValidKey = number | string | Date | any[];
type L = "p" | 1;
type KeepAlive = 0 | 1;
interface Cursor {
  readonly key: IDBValidKey;
  readonly primary: number | string | Date | any[];
  readonly l: L;
  readonly keepAlive: KeepAlive;
}
```

```rust
pub fn key(this: &Cursor) -> IDBValidKey;
pub fn primary(this: &Cursor) -> IDBValidKey;
pub fn l(this: &Cursor) -> L;
pub fn keep_alive(this: &Cursor) -> KeepAlive;

pub enum IDBValidKey { F64(f64), String(String), Date(Date), VecOfJsValue(Vec<JsValue>) }
pub enum L { P = "p", F64(f64) }
#[repr(u32)]
pub enum KeepAlive { N0 = 0u32, N1 = 1u32 }
```

* The union written in place with an alias's arms takes the alias's
  enum (`primary` above): with `type Format = "gzip" | "deflate"`,
  `format: Format` and a `"gzip" | "deflate"` written in place are both
  `Format`.
* A later alias of the same union is a Rust alias of the first's enum:
  a second `type Key = number | string | Date | any[]` is
  `pub type Key = IDBValidKey;`.
* An alias of integer literals alone is its own enum, as an alias of
  string literals is, its variants named for the values (`N0`, `N1`,
  `Neg1`) under the `#[repr(u32)]` / `#[repr(i32)]` their range asks.
  Each such alias is an enum of its own, two of the same literals
  included.
* Under per-monomorphization an alias that is an
  [argument enum](#named-union-aliases) (`type Body = string | Blob`)
  keeps its trait under the alias's name and its enum as `<Alias>Kind`.

A union no alias names is named by its arms, in the order written,
joined with `Or`. The spelling is the IR's shared naming helper's, the
one the Kotlin and Zena generators name the same union by, up to the
length below:

| Union                                      | Enum                 |
| ------------------------------------------ | -------------------- |
| `string \| Blob`                           | `StrOrBlob`          |
| `string \| ArrayBuffer \| ArrayBufferView` | `StrOrBuffer`        |
| `string \| any[]`                          | `StrOrAnyArray`      |
| `Blob[] \| string`                         | `BlobArrayOrStr`     |
| `Code \| "T1"`, `Code` an enum             | `CodeOrT1`           |
| `"inline" \| "attachment"`                 | `InlineOrAttachment` |
| `0 \| 1 \| 2`                              | `V0OrV1OrV2`         |
| `-1 \| 0 \| 1`                             | `Neg1OrV0OrV1`       |
| `"fast" \| "slow" \| string`               | `FastOrSlow`         |
| `"minute" \| string`                       | `MinuteOrStr`        |
| `"auto" \| 1`, `"auto" \| number`          | `AutoOrF64`          |
| `true \| "x" \| "y"`                       | `BoolOrXOrY`         |

* String literals beside `string` are named by the literals alone when
  there are two or more, and with `Str` when there is one.
* A number or boolean literal beside another kind of arm is named by
  its primitive. Integer literals alone are named by their values.
* A union whose shapes share the one `Object` arm
  ([shape arms go last](#shape-arms-go-last)) is named by the arms it
  reads as: `RoundingOptions | Init | Ticket` is `TicketOrObject`, and
  `Alpha | string | Beta` and `Beta | Gamma | string`, over three
  shapes, are the one `StrOrObject`.
* A name over 64 characters keeps its leading arms, the first two
  whatever their length and then as many as spell 48 characters with
  them, and counts the rest: the eighteen codes of `"server_error" |
  "rate_limit_exceeded" | "invalid_prompt" | "vector_store_timeout" |
  …` are `ServerErrorOrRateLimitExceededOrInvalidPromptOr15More`,
  where every arm spelled is 334 characters, and `string | Part[] |
  Part` is `StrOrPartArrayOr1More` where `Part` is a long name. The
  count is of the arms the name would spell, so not of the `string`
  beside two literals or more. A name of two arms is spelled whole, as
  is one the count wouldn't shorten (two long names and `string`) and
  one of 64 characters, and an alias's name is never shortened. The
  limit is Rust's: the Kotlin and Zena generators spell every arm.
* A name already taken gets a digit suffix, a shortened one included:
  `"code" | "T1"` beside
  `Code | "T1"` is `CodeOrT12`. Unions whose arms name different
  declarations are different enums, so `Foo | Bar` inside a namespace
  declaring its own `Foo` is `FooOrBar2 { Foo(shadow::Foo), Bar(Bar) }`
  beside the root's `FooOrBar`.
* The name says nothing of where the union is used, and every use of
  the same arms takes the one enum: two properties and a parameter of
  `"auto" | "concise"` are all `AutoOrConcise`, and
  `DecompressionStream`'s `format` takes `CompressionStream`'s
  `GzipOrDeflateOrDeflateRaw`.
* A literal type argument is named the same way
  (`RoundingOptions<"year" | "month">` → `YearOrMonth`), and so is the
  instantiation it names (`YearOrMonthOrYearsOrMonths`). An alias in
  the argument counts as the literals it names (`B<M | "e">` with
  `type M = "a" | "b"` → `B<AOrBOrE>`), and an argument whose literals
  are exactly an alias's is that alias's enum (`"year" | "month"`
  beside `type DateUnit = "year" | "month"` → `DateUnit`). Without
  per-monomorphization such an argument is `JsString`.

An enum's identity is the **ordered member list**, so two unions with
the same members in the same order share a single synthesised enum
(and hence a single name). Order matters at runtime — the wasm-bindgen
dispatch tries variants in source order. The IR's union lists its arms in
that order too, literals included (IR.md §8), so a name spelled by its
arms follows it: `32 | "foo"` is `F64OrFoo`, and `Item | "auto"` beside
`"auto" | Item` is an enum of its own. Literal discriminants don't
dispatch by order, though the IR writes two literal unions of the same
values in different orders as two types.

An enum is of a union the IR writes. A union the IR
doesn't write has none: a type parameter's union bound, which is dropped
(`getRandomValues<T extends Int8Array | Uint8Array>`), the result of an
overload another replaces, and a union over a lookup, which is an
overload per arm (`handler: EventListenerOrEventListenerObject<Map[K]>`).
An enum that only such an enum names goes with it, and so does the empty
class standing for a lib type that nothing else names. The values of
`Map[K]` keep their enum where the lookup is written
(`createElement<K extends keyof HTMLElementTagNameMap>(tag: K):
HTMLElementTagNameMap[K]`): it's what the lookup reads as erased (IR.md
§13). What the source declares stays, named or not: a union alias read
anywhere is its enum, under the alias's own name.

A union a union utility leaves has no name in the IR, which writes it
by its arms as it does any other
([type-level evaluation](#type-level-evaluation)):
`eq?: Exclude<Value, string[]>` is `get eq(): (str | f64 | bool)?` and
`set eq(value: union str | f64 | bool)`. What `Exclude` leaves of a
literal union is written the same way, integers and open sets included
(`0 | 1 | 2`, `"minute" | Str`). No union takes another's name: an
anonymous union of the same members, before the utility or after it, in
a namespace or at the root, is the one type in the IR, and the one
enum in Rust, named by its arms (`StrOrF64OrBool`).

A setter takes the union its getter returns. These are written arm by
arm, as any anonymous union in their place is:

* An export's setter over a member that isn't a literal. Over literals
  alone it takes the union (`set g(value: "a" | "b")`).
* Arms the bridge can't tell apart: with
  `type Either = Foo | Bar | string[]`, `fb: Exclude<Either, string[]>`
  has `set fb(value: Foo)` and `set fb(value: Bar)`.
* A typed array beside its copy: with
  `type Bytes = Uint8Array | string | number[]`,
  `t: Exclude<Bytes, number[]>` has `set t(value: Uint8Array)`,
  `set t(value: u8[])` and `set t(value: str)`.
* A lib IR (`--emit-lib`): `set y(value: str)` beside
  `set y(value: bool)`.
* Literals of more than one kind, which are written apart: with
  `type Tone = "soft" | "loud" | true | "off"`, `Exclude<Tone, "off">`
  reads `"soft" | "loud" | bool` and is written as `"soft" | "loud"`,
  beside a constant `true`.

And the Rust setter of a union with a member that isn't a literal keeps
its per-type overloads whatever the IR writes: `set_eq(&str)`,
`set_eq_with_f64(f64)` and `set_eq_with_bool(bool)`.

#### When synthesis fires

wasm-bindgen enum discriminants are either all strings (optionally
beside tuple variants) or all 32-bit integers (unit variants only).
So a union made up entirely of distinct integer literals that fit `u32`
(or `i32`, when any is negative) synthesises a C-style enum directly.
Otherwise number literals first widen to `number` and boolean literals
to `boolean`, then three layered rules decide:

1. **A single remaining member** keeps its plain lowering:
   `true | false` → `bool`, `number | 0` and `0.5 | 1` → `f64`.
2. **Any string literal** ⇒ synthesise. Pure string-literal unions
   (`"a" | "b"`) become string-discriminant enums; mixed
   `"a" | string` becomes a dynamic union with literal variants + a
   fallback tuple, and `true | "x" | "y"` gets a `Bool(bool)` tuple.
3. **Otherwise**, fall back to the named LUB lattice — synthesise
   only when there's no useful narrowing. Unions like
   `TypeError | RangeError` keep the `Error` ancestor; mixed
   `string | ArrayBuffer | ArrayBufferView` synthesises.

Nested unions inside generics (e.g. `Array<32 | "foo">`, a
`_promise` form's `Promise<32 | "foo">`) still go through the
inner-position lowering — the synthesised-enum path doesn't reach into
generic containers because wasm-bindgen requires `T: JsGeneric` for
`Promise<T>` / `Map<K, V>` / etc. and a synthesised enum doesn't
qualify. The awaited value of an `async fn` is a top-level return and
does synthesise (`fetchValue(): Promise<32 | "foo">` →
`Result<F64OrFoo, E>`).

A read admitting an empty synthesises the enum for its other members,
inside its [read carrier](#reads), for a getter, a callable's result and
an awaited value alike: `find(): string | ArrayBuffer | null` →
`Option<StrOrArrayBuffer>`.

#### Union aliases flatten into the read

A read of a [named union alias](#named-union-aliases) whose arms it can
tell apart is the alias's own enum. Otherwise a read resolves each union
alias it names, at the top level or as a union member, to the alias's
members, so nested aliases are one union in normal form, each member
once. An alias whose members would read
differently at the use site (a namespace shadowing one of them) stays
whole, as it does for [writes](#type-aliases-and-export--x-as-y-). A
read of `x: Mode | Foo` with `type Mode = 0 | 1` is the same read as
`x: 0 | 1 | Foo`.

An alias declared in a namespace flattens the same way, named inside
the namespace or through a qualified reference: with `namespace NS {
type Keyish = number | string | any[] }`, a `Keyish` property inside
`NS`, an `NS.Keyish` property or result outside it, and the union
written in place all read `F64OrStrOrAnyArray`.

#### Arms a read can tell apart

wasm-bindgen dispatches a read by trying each tuple arm's runtime check
in order (`instanceof` for a class, `typeof` for a primitive), so the
members become arms it can decide between:

* Members lowering to the same Rust payload are one arm, the first.
* Shapes and `Object` handles (`object`, `Record<K, V>`, an inline
  object type) accept any object, so they are one arm, after the others,
  as [Shape arms go last](#shape-arms-go-last) describes: one keeps its
  type, several share an `Object` arm, with a warning, and as the last
  arm it is the enum's `#[wasm_bindgen(fallback)]`.
* A member lowering to `JsValue` takes anything, so it is one arm, last.
  The shape arm before it keeps its `is_object` check and isn't the
  fallback.
* A union left with a single arm can't be told apart and keeps its
  regular lowering, so a union of dictionaries reads as `Object`
  (`Option<Object>` for an optional property), with a warning.

```ts
declare namespace Temporal {
  type PlainDateLike = PlainDate | ZonedDateTime | PlainDateTime | DateLikeObject | string;
  type ZonedDateTimeLike = ZonedDateTime | ZonedDateTimeLikeObject | string;
  type TimeZoneLike = ZonedDateTime | string;
  interface DurationRelativeToOptions {
    relativeTo?: ZonedDateTimeLike | PlainDateLike | undefined;
  }
  interface InstantToStringOptions {
    timeZone?: TimeZoneLike | undefined;
  }
}
```

```rust
pub fn relative_to(this: &DurationRelativeToOptions) -> Option<ZonedDateTimeOrStrOrPlainDateOrPlainDateTimeOrObject>;
// The alias read whole is its own enum.
pub fn time_zone(this: &InstantToStringOptions) -> Option<TimeZoneLike>;

#[wasm_bindgen(private, fallback)]
#[derive(Clone, Debug)]
pub enum ZonedDateTimeOrStrOrPlainDateOrPlainDateTimeOrObject {
    ZonedDateTime(temporal::ZonedDateTime),
    String(String),
    PlainDate(temporal::PlainDate),
    PlainDateTime(temporal::PlainDateTime),
    Object(Object),
}
```

#### Variant kinds and naming

A synthesised enum can mix two variant forms in the same body:

* **Literal-discriminant variants** for string literal members, and
  integer literal members of a C-style enum. The variant name is
  PascalCased from the literal value (`N1`, `Neg1` for numbers); the
  discriminant is the literal itself, which wasm-bindgen routes as
  the literal value at the FFI boundary. An alias of literals names
  its variants as a union written in place does: two literals of one
  PascalCased name are numbered (`"a b"` and `"A_B"` are `AB` and
  `AB2`), and the empty string is `Empty`.
  ```rs
  pub enum UserOrAssistantOrSystem {
      User = "user",
      Assistant = "assistant",
      System = "system",
  }

  pub enum Neg1OrV0OrV1 {
      Neg1 = -1,
      N0 = 0,
      N1 = 1,
  }
  ```
* **Tuple variants** for everything else. The variant name is the
  Rust payload type; the payload is the regular return-position
  lowering of the TS type:

  | TypeScript        | Rust (return)   | Variant         |
  | ----------------- | --------------- | --------------- |
  | `string`          | `String`        | `String(String)` |
  | `number`          | `f64`           | `F64(f64)`      |
  | `bigint`          | `BigInt`        | `BigInt(BigInt)` |
  | `boolean`         | `bool`          | `Bool(bool)`    |
  | `symbol`          | `Symbol`        | `Symbol(Symbol)` |
  | `ArrayBuffer`     | `ArrayBuffer`   | `ArrayBuffer(ArrayBuffer)` |
  | `ArrayBufferView` | `Uint8Array`    | `Uint8Array(Uint8Array)` |
  | `Array<Foo>`      | `Vec<Foo>`      | `VecOfFoo(Vec<Foo>)` |
  | `Foo` (named)     | `Foo`           | `Foo(Foo)`      |

Mixed unions like `"user" | "system" | (string & NonNullable<unknown>)`
emit literal variants for each named string + a tuple
`JsValue(JsValue)` fallback for the residual — wasm-bindgen tries
the literal arms first, and falls back through the tuple chain in
declaration order.

`ArrayBufferView` is a TS-only union alias for the typed-array
family + `DataView`, so there's no single Rust type that captures
the shape. We specialise:

* Return position (including dynamic-union variants) →
  `Uint8Array`. The most useful concrete typed-array; callers can
  re-cast to a different typed-array via `JsCast::dyn_into` if
  needed.
* Argument position → `&Object`, with the dictionary-builder path
  switching to a generic `<T: TypedArray>` when applicable.

## Module declarations and namespace nesting

A `declare module "<spec>" { ... }` block introduces a set of
declarations whose `module_context` is `Module("<spec>")`. They are
**resolved** at parse time so cross-module references work, but
whether they are **emitted** is governed by `--export` and
`--external`.

As in TypeScript's binder, an ambient module is one symbol with one
exports table: everything a `declare module "x"` block exports merges
into the module, from any input file and also from a module
augmentation (`import "x"; declare module "x" { … }` in a module file).
An interface declared in two blocks is one type with the members of
both, a function's declarations are its overloads, and a namespace's
members are one module. A block's imports and, in a block with an
export declaration (`export { … }`, `export =`), its unexported
declarations are its own: they merge with no other block's, and a name
in the block resolves through them first, then through the module's
exports, its file and the globals. A block without an export
declaration exports every declaration; one with an export declaration
exports those with an `export` modifier and those it names. Each
`namespace N { … }` declaration is bound the same way: what it exports
is a member of the namespace, shared with its other declarations in any
file, and the rest is its own.

A name in a merged declaration resolves from the declaration it is
written in, as in TypeScript: each method, property, construct
signature and `extends` clause from its own interface or class body,
and each namespace member from its own `namespace` block. Two files'
`declare module "x"` blocks importing different `T`s each keep theirs
in one merged interface, and with `import { T as Ev } from "ia"; declare
global { interface Win { b: Ev } }` in a module file, `b` is `ia`'s `T`
while a script's `interface Win { a: Ev }` keeps the global `Ev` for
`a`.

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
   route through the external map (`use ::other::email::Bar as Bar;`
   plus a bare-ident use site).

3. **Resolution-only** — `<spec>` is in the type universe but listed
   in neither `--export` nor `--external`. Its exports are not emitted,
   but a type an emitted signature reaches through an import is, as a
   type only (see [Global scope](#global-scope)). A reference that
   doesn't import the module's declaration doesn't see it at all (see
   [The export map](#the-export-map)).

`--external` always wins over `--export`: a module in both is
externalised, not emitted.

For `Global` declarations (top-level `declare class`, `declare
function`, `declare const`, etc. in a script file) the rule is simpler:
a file's globals are emitted when the file is in `--export`.

A file with any top-level `import` or `export` is a module, and with
`--lib-name` every top-level declaration in it is `Module("<lib>")`,
with or without an `export` prefix. An unexported `interface Options`
or `declare var _Foo` is still exported by name through
`export { _Foo as Foo }`, or referred to by the exported declarations,
and either way it merges and resolves with them rather than being a
global the output never emits. As in TypeScript, `import x =
require("m")` is such an import, but `import x = N.M`, which aliases an
entity, makes a file a module only as `export import x = N.M`.

### The export map

Each block (file, `declare module` body, namespace body) exports every
declaration unless it contains `export { … }`, `export … from`,
`export *`, `export =` or `export default <expr>`; then only what those
and `export` modifiers name. `export default class C {}` is a modifier.
`export = X` adds the exports of the namespace merged with `X` as named
exports. Per block, not per merged scope:

```ts
namespace test { export { test }; }        // exports: test
namespace test { function after(): void; } // exports: after
```

Imports look up public names and bind the local: `export { _Foo as
Foo }` makes `import { Foo }`, `D.Foo` and `extends Foo` all reach
`_Foo`, and the Rust reference is `_Foo`.

The output is built from export maps: each export of a selected file or
module is emitted under its public name, a function or variable once
per name and a type under its local name with an alias per public name
(see [Type aliases and `export { X as Y }`](#type-aliases-and-export--x-as-y-)).
A default export takes its local's Rust name, or `default` when a named
export of the same declaration has it: `export { f, f as default }`
binds `f()` and `default()`. An `export default` declaration's local
name is not exported, also in a block without `export { … }`, so
`export default function f()` binds only `default`, as `f()`.

Qualification keys off the *resolved* declaration's `module_context`,
not the textual name, so a global `interface Foo` and a module-scoped
`class Foo` resolve independently — scope-chain resolution at the use
site picks the visible one. Each module body is a child scope of its
file, as in TypeScript: its declarations see the file's globals, but
are not visible to the file or to other modules, and repeated
`declare module "<spec>"` blocks share only what the module exports.
Another file or module reaches them with `import { Foo } from
"<spec>"`, which resolves against the module's scopes before looking
for a file.

A name resolves only from where it is written, as in TypeScript: through
the enclosing declarations, blocks and file, then the global scope. A
declaration the use site neither sees nor imports is not found, even
when nothing else has its name and another file or module declares it:
a module file's or `declare module` block's unexported declarations, or
a module's exports from a script. TypeScript reports "Cannot find name";
ts-gen declares the name as a class of no members and warns of it, and
binds it like any other name nothing declares, through the external map
or as an [opaque type of its own](#external-type-mapping-and-web-platform-defaults),
so the output still compiles:

```ts
// a.d.ts, a module file with --lib-name
interface Shared { fromA(): void; }
export declare function a(): void;
export {};
// main.d.ts
export declare function useShared(s: Shared): void;
```

```text
`Shared` is declared nowhere in the input, so it is an empty class
```

```rust
pub type Shared;
pub fn use_shared(s: &Shared);
```

So a second file's `interface Shared` doesn't make the reference depend
on which file comes first.

A file is looked for from the directory of the file the import is
written in, also for an import in a `declare module` block, so the
output does not depend on where ts-gen runs: `import { P } from "pkg"`
in a block finds the `pkg` in the `node_modules` beside its file. As in
TypeScript, two kinds of import are not resolved, each reported with
TypeScript's message: a relative name such as `"./dep"` in a script's
`declare module` block (TS2439), and any import or re-export in a module
augmentation (TS2667, TS2666), whose imports belong at the top of its
file. A
name such an import would bind resolves as if it were absent.

```ts
// a.d.ts, a script
declare module "lib" {
  import { P } from "pkg";   // a's directory's node_modules/pkg
  import { R } from "./rel"; // warning, not resolved
}
// b.d.ts, a module
import { R } from "./rel";   // b's directory's rel.d.ts, seen by the block
declare module "lib" {
  import { Q } from "pkg";   // warning, not resolved
}
```

### Global scope

As in TypeScript, there is one global scope. A script file's top-level
declarations and every `declare global` block declare into it, after the
built-in types, so declarations of a name in different files merge into
one, as they do within a file:

```ts
// a.d.ts
interface Win { a(): void; }
// b.d.ts
interface Win { b(): void; }
```

```rust
pub type Win;
pub fn a(this: &Win);
pub fn b(this: &Win);
```

That includes the split TypeScript's own libs use, an interface in one
file and its constructor `var` in another (`declare var X: { new(): X;
… }` or `declare var X: XConstructor`): in either order they are one
class, as within a file. Every file's `interface XConstructor` blocks
are the static side of that class and are not emitted as a type, so
`from` and `of`, which lib.es2015.core adds to `ArrayConstructor`, are
statics of `Array`. Its construct signatures, from every file in file
order, are the class's constructor overloads, which expand as `new`,
`new_with_…` like any overloads. A value never takes a type's
name, so `interface F` and `declare function F(): F` in different files
keep `F` the interface.

A file without `--lib-name` is read as a script, its globals are its
exports, and selecting it emits each of them whole, members from other
files included. Without `--export`, every input file is selected.

What a selected export's signatures reach and no selected export
provides is emitted as a type only: an interface, alias or enum as is,
a class without its constructor and statics, and a namespace only as
the `pub mod` path to what is emitted. A function or variable is
emitted only as an export. With `--export b.d.ts`, a function in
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
  selection](#root-selection)). A file with no global of its own adds
  nothing, and it is an error when that leaves no `--export` at all.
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
with `tail_stream` only the `pub mod` path to it. Functions and
variables are named by their export, the source spelling (`--export
setTimeout`).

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
::other::email::Bar as Bar;` alias at the top of the file plus a bare
`Bar` at use sites).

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
#[wasm_bindgen(js_namespace = ["Outer", "Inner"])]
pub fn run();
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
`"util"`, so it needs both:

```ts
declare module "util" {
  export function inspect(object: any): string;
  export namespace inspect {
    let defaultOptions: InspectOptions;
  }
}
```

```rust
pub mod util {
    #[wasm_bindgen(module = "util")]
    extern "C" {
        pub fn inspect(object: &JsValue) -> String;
    }
    pub mod inspect {
        #[wasm_bindgen(module = "util")]
        extern "C" {
            #[wasm_bindgen(thread_local_v2, js_name = "defaultOptions", js_namespace = "inspect")]
            pub static default_options: super::InspectOptions;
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

A namespace the module assigns with `export =` is the module itself, so
its members are the module's exports and are emitted directly in the
module's `pub mod`, without `js_namespace`. In `node:assert`
(`function assert` + `namespace assert` + `export = assert`),
`strictEqual` binds as `import { strictEqual }`, since the module has
no `assert` export to reach it through.

The assigned binding itself, a function, class or variable, is the
default export of the module's ESM shape. It keeps its local Rust name
and binds with `js_name = "default"`:

```rust
pub mod node {
    pub mod assert {
        #[wasm_bindgen(module = "node:assert")]
        extern "C" {
            #[wasm_bindgen(js_name = "default")]
            pub fn assert(value: &JsValue);
        }
    }
}
```

Binding the namespace members as named exports assumes the module
exposes them that way, which Node builtins and packages with an ESM
facade do. A plain CommonJS `module.exports = f; f.x = …` exposes only
the default, since `cjs-module-lexer` does not detect `f.x`.

A `--lib-name` module file's top-level `export =` is handled the same
way. The assigned namespace may also be declared outside the module, as
`workers-types` does with `declare namespace CloudflareWorkersModule`
and `declare module "cloudflare:workers" { export = CloudflareWorkersModule; }`.
It is then the module's rather than a global, so its members are emitted
in the module's `pub mod` with `module = "cloudflare:workers"`, imports
from the module resolve to them, and global references such as
`CloudflareWorkersModule.WorkerEntrypoint` qualify to that `pub mod`.
Emitting them takes `--export cloudflare:workers`.

This needs the namespace to be the global the name binds as a value, and
first declared in the module's file; a later file reopening it adds to
the module. A binding of the module's own with that name is what it
assigns instead. A global function or class merged with the namespace,
a namespace an earlier file declares, a second module assigning the same
namespace, and any other `export =` of a global are skipped with a
diagnostic.

A namespace merged with a same-named class, function or interface
(`class Foo {}` + `namespace Foo { interface Options {} }`) leaves
that declaration as the type `Foo`, while `Foo.Options` resolves
through the namespace, in either declaration order. The functions and
variables of a namespace merged with a class or an enum are its statics
(IR.md §4), as they are in JS: with `namespace Foo { function helper():
void }` beside `class Foo`, `helper` is `Foo::helper()`, bound with
`static_method_of = Foo`, and `pub mod foo` holds the namespace's types
alone.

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
    pub fn create();
    pub mod create {
        #[wasm_bindgen(module = "m")]
        extern "C" {
            #[wasm_bindgen(js_namespace = "create")]
            pub fn helper();
        }
    }
}
```

With `export default make`, the members take `js_namespace = "default"`
and the module keeps the local name, as `default` is no name of its own. A
namespace exported under its own name as well keeps it.

## Type aliases and `export { X as Y }`

* `type Foo = Bar;` → `pub type Foo = Bar;` if `Bar` is a recognised
  type, or chases the alias chain to its terminal during codegen. An
  alias inside a namespace is emitted in the namespace's `pub mod`.
  A reference to an alias, qualified or not, lowers to its target, a
  generic instantiation with its arguments substituted (below):

  ```ts
  declare namespace Events {
    type Name = string;
    type Listener<E> = (event: E) => void;
  }
  declare function onEvent(name: Events.Name, listener: Events.Listener<string>): void;
  ```

  ```rust
  pub mod events {
      pub type Name = JsString;
      pub type Listener<E> = Function<fn(E) -> Undefined>;
  }
  pub fn on_event(name: &str, listener: &Function<fn(JsString) -> Undefined>);
  ```
* A generic alias instantiation `Foo<A, B>` chases to the target with
  the parameters substituted, so `type Info<M> = Request<M> | string`
  used as `send(input: Info<Meta>)` fans out exactly like the written
  union. A bare `Info` substitutes the parameter defaults (`any` when
  none is declared), in order, so a default can name an earlier
  parameter. A qualified instantiation (`Events.Result<number>` for
  `type Result<T> = Pair<T, string>` in `Events`) lowers where it is
  written, so the arguments keep their meaning. Each name in the target,
  or in a default standing in for an omitted argument, that would bind
  differently there is qualified through the path's namespaces:
  `Events.Pair`, or `Events.X` for an `X` that an alias in
  `Events.Inner` takes from `Events` while a global `X` exists. Each
  namespace's export map is read forward, so a name exported under
  several public names is reached by any of them, its own first. A
  target naming something no such path reaches is not chased; the
  reference then names the alias.

  The alias itself is still emitted, as its
  [enum](#named-union-aliases) when it names a union of value arms,
  except a union alias without type
  parameters that erases to `JsValue`: every use lowers through it to its
  members, so `pub type Like = JsValue;` would name nothing. One that
  reaches itself (below) is named by its uses and stays, and so does a
  generic one, which an instantiation that isn't chased names. A Rust alias can't declare a type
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
  pub fn skip(value: &Pair<JsString, Boolean>) -> JsValue;
  pub fn defaults(a: &Pair<Number, JsString>, b: &Pair<Number, Number>);
  ```

  `Erased` has no declaration: a conditional type has no IR form, so the
  IR doesn't declare the alias and each use reads `JsValue`
  ([IR lowering warnings](#ir-lowering-warnings)).

  An alias's target, defaults included, resolves where the alias is
  declared, through every link of an alias chain, and is qualified from
  where it is used. A namespace that shadows one of its names still gets
  the alias's meaning, and a bundler's re-export of a renamed declaration
  under its original name (`export { ns_Position as Position }` inside
  `ns`) reaches the declaration instead of naming itself again. A union
  alias, bare or qualified (`Ns.Alias`), fans out into overloads only when
  every alternative means the same at the use site; otherwise the
  parameter keeps the alias whole:

  ```ts
  interface Inner { top: string; }
  type TopX = Pair<Inner, Inner>;
  type InnerOrName = Inner | string;
  declare namespace Shadow {
    interface Inner { shadow: boolean; }
    function use(a: TopX, b: InnerOrName): void;
  }
  ```

  ```rust
  pub mod shadow {
      pub type Inner;
      pub fn use_(a: &super::Pair<super::Inner, super::Inner>, b: &JsValue);
  }
  ```
* An alias that reaches itself, through its own target or a parameter
  default, directly or through other aliases, is never chased: expanding
  it would not end. Its references name the alias, generic arguments
  lowered as usual:

  ```ts
  type Next<T> = (next: Next<T>) => void;
  type Ping = (pong: Pong) => void;
  type Pong = (ping: Ping) => void;
  declare function step(next: Next<string>, ping: Ping): void;
  ```

  ```rust
  pub type Next<T> = Function<fn(Next<T>) -> Undefined>;
  pub type Ping = Function<fn(Pong) -> Undefined>;
  pub type Pong = Function<fn(Ping) -> Undefined>;
  pub fn step(next: &Next<JsString>, ping: &Ping);
  ```

  Rust rejects a cyclic `pub type` (E0391), so such an alias only
  generates; the bindings that name it don't compile.
* `export { Local as Public };` (sourceless) → exports what the binding
  `Local` declares in the exporting block under the public name, as an
  entry in its [export map](#the-export-map). A declaration of the block
  named `Public` is a different binding and is not that export. The
  public names are what the module exports, so value bindings import by
  them. The first public name is the declaration's JS name, unless it is
  also exported under its own name; `default` comes last:
  * Functions and variables are emitted once per public name, with no
    alias: `function _connect(...); export { _connect as connect };`
    emits `pub fn connect(...)` bound to the JS export `connect`.
  * A constructor variable on its own is a value nothing refers to by its
    local name, so its class takes the JS name as its Rust name; any
    further names alias it.
  * A class keeps its local name as the Rust type, since the module refers
    to it by that name, but binds `js_name` to the JS name, and its
    constructors and static members carry `js_class` with the same name.
    Each other public name gets an alias (`pub type Server = _Server;`).
    A constructor variable with an instance interface of the same name
    (`interface _Foo {…}; var _Foo: { new(): _Foo }`, or `var _Foo:
    _FooConstructor`) is a class in this sense: the interface's members
    refer to `_Foo`, so the merged class is `_Foo` with `js_name = "Foo"`
    and `pub type Foo = _Foo;`.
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
  WritableStream = Writable;`.
* `export { X as Y } from "...";` (with source) → registered as an import
  from the named module.
* `export default class C`, `export default function f` and `export
  default x` (naming a declaration in the module) bind the declaration as
  the module's `default` export. A default export has no name of its own,
  so the Rust name stays the local one, as for the binding an `export =`
  assigns: the class gets `js_name = "default"` and its constructor and
  statics `js_class = "default"`, and the function or static gets
  `js_name = "default"`. As in TypeScript, `export default x` exports every
  meaning of `x`, so a namespace alone is the default too and its members
  bind through `js_namespace = "default"` in a `pub mod` of its local name.
  `export default x` of a name the module doesn't declare is skipped with
  a diagnostic. Outside a module there is no export to
  bind: `export default class C` and `function f` are emitted as plain
  globals, and `export default x` is skipped.

  ```ts
  declare module "processor" {
    export default class Processor { constructor(name: string); }
  }
  declare module "version" {
    const version: string;
    export default version;
  }
  ```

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
          #[wasm_bindgen(thread_local_v2, js_name = "default")]
          pub static version: String;
      }
  }
  ```

## String and numeric enums

```ts
enum Color { Red = "red", Green = "green" }
type Kind = "text" | "bytes";
```

Both a string `enum` and a type alias over string literals emit a
wasm-bindgen string enum, whose variant discriminants are the JS
string values. An alias of one string literal (`type WakeLockType =
"screen"`) is the exception: it declares no enum, and each use reads as
the literal written in its place
([IR lowering warnings](#ir-lowering-warnings)). A TypeScript `enum` of
one member is still its enum.

```rust
#[wasm_bindgen(private)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Red = "red",
    Green = "green",
}
```

Numeric enums lower similarly with explicit discriminant values and a
`#[repr(u32)]` / `#[repr(i32)]` chosen from the value range. A type
alias over integer literals alone is such an enum too, its variants
named for the values:

```ts
type KeepAlive = 0 | 1;
type Step = -1 | 0 | 1;
```

```rust
#[wasm_bindgen(private)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum KeepAlive {
    N0 = 0u32,
    N1 = 1u32,
}
#[repr(i32)]
pub enum Step { Neg1 = -1i32, N0 = 0i32, N1 = 1i32 }
```

### Member aliases and constant initialisers

Member initialisers are evaluated as TypeScript does: numeric and string
literals, unary and binary constant expressions with JS numeric
semantics (bitwise operators on int32, `>>>` on uint32), string
concatenation, references to the same enum's members, bare or qualified,
and references to another enum's members through its path
(`Base.Default`, `Ns.Inner.Value`, `Base["Other"]`), including one in
another file. A reference into the member's own declaration can only reach
an earlier member, but one into another declaration of the enum can reach
any. An enum is numeric when any member evaluates to a number, so
`Read = 1 << 0` alone is enough, and a string enum otherwise.

A member without an initialiser is numbered only in a `const enum`, as
TypeScript does: 0 as the first member of its declaration, otherwise one
more than the previous member's value when that is a number, and no value
after a string member or one without a value. Every enum in a `.d.ts` is
ambient, and TypeScript treats a member without an initialiser of an
ambient non-`const` enum as computed rather than auto-incremented: its
value is only known at runtime, so it has no value here either, and is
skipped as below. (tsc's own declaration emit always writes the
initialisers out, `A = 0`.)

```ts
declare enum Computed { A, B }
declare enum Mixed { A = 1, B, C = 4 }
declare const enum Numbered { A, B, C = 10, D }
```

```rust
// `Computed` has no declaration, and is `f64` in signatures
pub enum Mixed { A = 1, C = 4 }
pub enum Numbered { A = 0, B = 1, C = 10, D = 11 }
```

The declarations of a merged enum, those of one name in the same namespace
path of one scope, are evaluated in order as one enum, whose members can
reference each other's, and emitted once at the first. The scope is the
global scope of every file (script files and `declare global` blocks), the
`declare module` blocks of one module, or a module file's top level, so a
same-named enum in an imported module file stays a separate enum:

```ts
declare enum Base { Default = 2 }
declare const enum Mode { A = Base.Default, B, C = A | 8 }
declare enum Merged { A = 1 }
declare enum Merged { B = A + 1 }
```

```rust
pub enum Base { Default = 2 }
pub enum Mode { A = 2, B = 3, C = 10 }
pub enum Merged { A = 1, B = 2 }
```

A member whose value can't be evaluated, such as `B = Undeclared.X`, one
in a reference cycle, a member without an initialiser of a non-`const`
enum, or a `const enum` member continuing from one of these, is skipped
with a diagnostic. Its value is only known at runtime, and a guessed
discriminant could repeat a real member's value and turn that member into
an alias of it. wasm-bindgen can't export an enum without variants, so an
enum left with none is erased with a diagnostic: the IR doesn't declare
it ([IR lowering warnings](#ir-lowering-warnings)), and each use reads
what it is erased to. When no member has an
initialiser it's erased to `number`, like `type Computed = number`, so it
crosses as `f64`: TypeScript requires a computed member to be a number and
accepts any number where the enum is expected. Otherwise it's erased to
`JsValue`, since an initialiser that didn't evaluate, like `Undeclared.X`,
could be a string.

A member whose value repeats an earlier member's is an alias, not a
second variant: wasm-bindgen rejects duplicate discriminants, and two
string variants with one value could not be told apart when decoding.
The first member with a value is the variant; later ones become
associated consts of it, so `Version::Latest == Version::V2` holds and
both round-trip identically:

```ts
declare enum Version { V1 = 1, V2 = 2, Latest = 2, Current = V2 }
declare enum Flags { Read = 1 << 0, Write = 1 << 1, ReadWrite = Read | Write }
declare enum Kind { Text = "text", Bytes = "bytes", Default = "text" }
```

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
Slices and `js_sys` containers are unchanged by the mode.

`Kind::from_js_value(&value)` converts back. A
[dynamic union](#erased-return-position-unions-become-dynamic-union-enums)
carries an enum as a payload, `Kind | number` → `Kind(Kind)`, `F64(f64)`,
dispatched through the enum's `TryFromJsValue`.

Generated enums describe values on the JS side, not anything the crate
exports, so every string enum, numeric enum and dynamic union is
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

## Type-level evaluation

`keyof`, indexed access, mapped types and the object and union utilities
describe a type in terms of others, so they have no lowering of their own.
Once every file is parsed, ts-gen evaluates them over their concrete
operands and rewrites each use in place. The utilities with an evaluation
are `Partial`, `Required`, `Readonly`, `Pick`, `Omit`, `Exclude`, `Extract`
and `NonNullable`; the rest of TypeScript's (`ReturnType`, `Awaited`, …)
approximate to their first argument as before.

```ts
type Unit = "hour" | "minute" | "second";
interface Options { name: string; size?: number; readonly fixed: boolean }

declare function roundTo(unit: Exclude<Unit, "hour">): void;
declare function configure(partial: Partial<Options>, picked: Pick<Options, "name">): void;
type Sized = Pick<Options, "size">;
type OptionKey = keyof Options;
interface Named extends Omit<Options, "size"> { label?: string }
```

emits:

```rust
pub fn round_to(unit: MinuteOrSecond);
pub fn configure(partial: &PartialOptions, picked: &PickOptionsName);

pub enum MinuteOrSecond { Minute = "minute", Second = "second" }
pub enum OptionKey { Name = "name", Size = "size", Fixed = "fixed" }

// All-optional dictionaries with builders:
pub type PartialOptions;   // name?, size?, fixed? (readonly)
pub type PickOptionsName;  // name
pub type Sized_;           // size? (`Sized` is in the prelude)

// `Named` has `label`, `name` and `fixed` as its own members and no parent.
```

* **An object result named by a reference takes the reference's
  spelling.** An object result named at a use site by a reference becomes
  a dictionary interface of that spelling, PascalCased with its
  arguments: `Partial<Options>` is `PartialOptions`. A literal result is
  a union like any other,
  [named](#erased-return-position-unions-become-dynamic-union-enums) by
  an alias of it or by its literals: `Exclude<Unit, "hour">` is
  `MinuteOrSecond`, `keyof Extended` is `ExtraOrNameOrSizeOrFixed`, and
  `Extract<Unit | "day", Unit>`, every literal of `Unit`, is `Unit`. An
  inline union that evaluates to literals is named the same way, so a
  `"auto" | Plural<U>` field is
  `AutoOrHourOrMinuteOrSecondOrHoursOrMinutesOrSeconds`.
  An object utility names its dictionary wherever it is written, not only
  where it is the whole type: `Partial<Options>[]`,
  `Promise<Partial<Options>>` and `() => Partial<Options>` hold the
  `PartialOptions` a `Partial<Options>` parameter takes, so a function type
  written out and an alias of it are one type. Inside a generic alias it
  is named at the alias's arguments: `type Opt<T> = Partial<T>[]` at
  `Opt<Options>` is an array of `PartialOptions` too.
* **A spelling names by its words.** The characters an identifier can't
  hold separate the words of a literal, so `NonNullable<"text/plain" |
  "a.b" | null>` is `TextPlainOrAB`. A literal without a
  word is its symbols spelled out (`"*"` is `Star`), or `Empty`. An
  argument with no spelling of its own, an inline object, function or
  tuple type, is the words of its text: `Promise<{ value: string; ms?:
  number }>` names its dictionary `PromiseValueStringMsNumber`. The name is
  an identifier however the reference is spelled, so inside a namespace or
  a `declare module` it names the declaration beside it. Two results whose
  spellings have the same words are numbered: `Exclude<"b.c" | "d" | "e",
  "e">` is `BCOrD` and `Exclude<"b-c" | "d" | "e", "e">` is
  `BCOrD2`.
* **An argument filling the alias's role replaces it.** A one-argument
  alias name is read as its first PascalCase word, the head, then the
  role its argument plays. When the role's last word is also a word of
  the argument's spelling, the argument names the role, and the result is
  the head followed by the argument: `PartialTemporalLike<ZonedDateTimeLikeObject>`
  is `PartialZonedDateTimeLikeObject` (role `TemporalLike`, argument
  `…LikeObject`). Otherwise, or with a one-word
  alias name (`Plural`) or several arguments, the name is the alias
  followed by its arguments, as is a short name some declaration or
  another instantiation already has. An instantiation keeps its name at
  every use, so `PartialTemporalLike<DateLikeObject>` is the one
  `PartialDateLikeObject` in both `PlainDate#with` and `PlainMonthDay#with`.
* **One shape is one type.** Two evaluations with the same members in the
  same scope share a declaration, under the first name given, whichever
  declarations write them: `Omit<Options, "fixed">` in one function and
  `Pick<Options, "name" | "size">` in another are the same dictionary. An
  evaluation is a utility's or a mapped type's result. The first name is
  the first in the order the declarations are evaluated: the aliases, in
  the order declared, then the rest in theirs, each member in turn. So a
  promoted alias's name comes before a use's, `type Sized = Pick<Options,
  "size">` making every `Pick<Options, "size">` a `Sized_`, and otherwise
  the name depends on which use is declared first. A
  utility that changes nothing keeps the type it was given: `Partial<T>`
  over an all-optional `T` is `T`. So does a mapped type over `keyof T`
  whose result has exactly `T`'s members:
  `PartialTemporalLike<TimeLikeObject>`, which only makes optional what
  already is, is `TimeLikeObject`.
* **An inline object type is its declaration's own.** It isn't an
  evaluation: it is named for where it is written, `<Owner><Member>`, and
  shares a dictionary with the same members only under the same
  declaration or the same name. `type AiImageClassificationOutput = {
  score?: number; label?: string }[]` and an `AiObjectDetectionOutput`
  written the same way are an `AiImageClassificationOutputItem` and an
  `AiObjectDetectionOutputItem`, and neither is a `Partial<Scored>` with
  those members.
* **Reading a type's members declares nothing of its own.** `I["q"]`,
  `keyof I` and `Pick<I, "q">` evaluate every member of `I`. The
  dictionaries its members name are `I`'s, the ones its own declaration
  has, whichever of the two is declared first. Where the reader's are
  types of its own, the members of `Box<T>` at `Box<string>`, only those
  the result names are declared: `Box<string>["q"]` declares a dictionary
  for `q` and none for `p`.
* **An alias to an evaluated type is promoted.** `type Sized = Pick<…>`
  is the dictionary `Sized_`; `type OptionKey = keyof Options` is the enum
  `OptionKey`. A utility over such an alias reads it evaluated, so
  `Exclude<Unit, Minute>` and `Pick<Options, Exclude<OptionKey, "fixed">>`
  work wherever the alias is declared.
* **A dictionary capturing a type parameter is generic over it.** Inside
  `interface Holder<T> { partial: Partial<Box<T>> }` the field is
  `PartialBox<T>`, a dictionary declared with `T` as its own parameter;
  the parameter it stays generic over is left out of its name.
* **A utility in `extends` flattens.** wasm-bindgen inheritance is
  `extends = Parent`, which needs a declared parent, so `Omit<…>`,
  `Pick<…>`, `Partial<…>` and an instantiated generic alias in an
  interface's `extends` list become the interface's own members, after
  the members it declares itself. A property several parents carry
  (`Pick<V, "id">` and `Omit<V, "values">` both carry `id`) is a member
  once, typed by the first parent to name it, and one the interface
  declares itself keeps its own type. A plain parent, generic or not, stays
  `extends = Parent` as before, and `Deref` reaches its members.
* **Generic aliases instantiate only when they must.** `Foo<Bar>` stays a
  Rust generic alias unless `Foo`'s target contains one of these
  constructs, in which case each instantiation evaluates with its
  arguments. The alias's own declaration evaluates at its parameters'
  bounds, so `type Plural<T extends Unit> = T | { … }[T]` is the enum
  `Plural` of every unit, and an instantiation at the bound shares it.
* **An alias every use instantiates isn't emitted.** A use of a generic
  alias like `type PartialLike<T> = { [P in keyof T]?: T[P] }` is
  replaced by its instantiation, so nothing in the output names the
  alias. Its own type has no IR form, so the IR doesn't declare it
  ([IR lowering warnings](#ir-lowering-warnings)): a use that couldn't
  be evaluated reads `JsValue`, and `--export` of its name selects
  nothing. An alias promoted to its own enum, like `Plural` above, is a
  type of its own and stays.
* **A type parameter out of scope evaluates at its bound.** Inside
  `interface Rounding<U extends Unit> { smallestUnit?: Plural<U> }` the
  field is `Plural`, every unit: Rust can't vary an enum per
  instantiation, and the bound is the one type every instantiation is
  assignable to.
* **Mapped types** evaluate over a literal key set. Over `keyof T`
  (possibly through `Exclude`) they are homomorphic: a property keeps the
  optionality and `readonly` it has in `T` unless a `?` / `-?` /
  `readonly` modifier says otherwise, and keeps its type when the mapped
  type gives none. An `as` clause is not followed.
* **Indexed access on an optional property admits `undefined`.**
  `Options["size"]` is `number | undefined`, so a function returning it
  returns `Option<f64>`. `-?` and `Required` remove the `undefined` again
  from a property they make required, as TypeScript does:
  `Required<Options>` has `size: f64`, while a `note: string | undefined`
  that was never optional keeps its `undefined`.
* **`never`** is dropped from a union and erases to `JsValue` alone.
* **What can't be evaluated keeps its old lowering**, with a warning: a
  utility is its first argument (`Partial<Widget>` over a class with
  methods is `Widget`, since a method has no property type), and `keyof`,
  indexed access and mapped types erase to `JsValue`. An unconstrained
  type parameter is the usual cause.

## Multiple-context name resolution

When the same name appears in different `ModuleContext`s (e.g. a global
`interface EmailMessage` and a `cloudflare:email`-scoped class
`EmailMessage`), they remain distinct types. `merge_class_pairs` keys on
`(name, ModuleContext)` to keep them separate. Same-context same-name
still merges as expected, as long as TypeScript allows the pair (see
[Duplicate identifiers](#duplicate-identifiers)).

## Duplicate identifiers

Declarations of one name in one container (a file's top level, a
namespace, a `declare module` body, or the global scope across files)
merge only as TypeScript merges them. TypeScript reports "Duplicate
identifier" for a declaration whose keyword can't merge with one the
name already has:

| Later declaration | Conflicts with an earlier                 |
| ----------------- | ----------------------------------------- |
| `type`            | `type`, `interface`, `class`, `enum`      |
| `class`           | `type`, `class`, `enum`                   |
| `interface`       | `type`, `enum`                            |
| `enum`            | `type`, `interface`, `class`              |

What a `type` alias becomes doesn't matter: one [promoted to an
interface](#type-alias-position), a discriminated union or a string enum
is still an alias, so it merges with no interface. As in TypeScript's
binder, the first declaration keeps the name. The later one is skipped
with a warning pointing at its name, and nothing of it is emitted, not
even the interfaces its inline literals would hoist:

```ts
type Dup = { a: number };
interface Dup { b: string }   // warning: Duplicate identifier `Dup`: interface conflicts with the type alias `Dup` declared earlier, skipping it
```

```rust
pub type Dup;
pub fn a(this: &Dup) -> f64;   // no `b`
```

Everything else still merges: interfaces with interfaces and with a
class, enums with enums, a namespace with a class, function, enum or
alias, an alias with a constructor `var` (see [Constructor variables
named by a type alias](#constructor-variables-named-by-a-type-alias)),
an interface with a constructor `var`, and a function's overloads. Only
these four keywords are checked: a value TypeScript also rejects, such as
a `var` beside a `class` or an `enum`, merges as before.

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
   `my_intl::Locale`), below its explicit maps.
3. **Built-in defaults**:
   * The web platform types: `Blob`, `Event`, `Headers`, `DOMException`,
     `ReadableStream`, `Response`, `URL`, `URLSearchParams`, `WebSocket`,
     … all map to their `::web_sys::*` equivalents automatically. The full
     list lives in `external_map::WEB_SYS_DEFAULTS`. Run with
     `--no-web-sys` to disable these defaults (e.g. for environments that
     don't link `web_sys`).
   * The one `js_sys` class whose Rust spelling differs from TS,
     `URIError`, maps to `::js_sys::UriError`
     (`external_map::JS_SYS_RENAMES`).
   * The lib's `Intl` namespace: `Intl.<Name>` maps to
     `::js_sys::Intl::<Name>` for each type js-sys has there
     (`external_map::JS_SYS_INTL`): the `Collator`, `DateTimeFormat`,
     `DisplayNames`, `DurationFormat`, `ListFormat`, `Locale`,
     `NumberFormat`, `PluralRules`, `RelativeTimeFormat` and `Segmenter`
     classes, their `…Options`, `Resolved…Options` and `…Part` types, and
     the few records around them (`SegmentData`, `Segments`, `WeekInfo`,
     `TextInfo`, `Duration`, `LocaleMatcherOptions`). js-sys's string
     enums (`Intl::LocaleMatcher`, …) aren't mapped: TypeScript spells
     those as literal unions, which lower on their own.

   The `js_sys` defaults survive `--no-web-sys`, as they need nothing
   beyond js-sys.
4. **Fallback**: a lib name none of these maps (`ArrayIterator`) is a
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
pub fn make() -> Empty;
pub fn use_secret(s: &Secret);
pub fn load() -> Response;
```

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
trailing options, and in the list it would make the element a union that
erases to `JsValue`. An `Intl::Locale` is passed as its `to_string()`.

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
pub fn to_locale_string(this: &PlainDate) -> String;
pub fn to_locale_string_with_str(this: &PlainDate, locales: &str) -> String;
pub fn to_locale_string_with_slice(this: &PlainDate, locales: &[String]) -> String;
pub fn to_locale_string_with_str_and_options(
    this: &PlainDate,
    locales: Option<&str>, // `None` is the default locale
    options: &::js_sys::Intl::DateTimeFormatOptions,
) -> String;
pub fn to_locale_string_with_slice_and_options(
    this: &PlainDate,
    locales: &[String],
    options: &::js_sys::Intl::DateTimeFormatOptions,
) -> String;
```

Under [per-monomorphization](#in-scope-generic-type-parameters) the single
locale takes `impl JsStringLike` and the list `&[impl JsStringLike]`, as
every `string` and `string[]` argument does, and the locale before options
`Option<&str>`.

## `--provides` results

`--provides` states what the module provides to JS, which the IR producer
(`src/lower`) lowers to exports ([IR.md §17](IR.md#17-exports)): a `.d.ts`
whose exports are the module's, or `Name[.member,...]`, an input interface
the default export implements. It shapes the IR, so the Rust generator
doesn't take it.

A result that is declared as a type or its promise is provided as the
promise: `T | Promise<T>` as `Promise<T>`, and `void | Promise<void>` as
`Promise<void>`. The module is the one producing the value, JS awaits
either, and so the provider may always return the promise. It's one rule
for every result the module provides: that of a function, of a member of
an exported object (the default export's `fetch`), and of an instance or
static method of an exported class.

```ts
// An input declares:
type Awaitable<T> = T | Promise<T>;

// The `--provides` file:
export declare function version(): string | Promise<string>;

export declare class Counter extends DurableObject {
  constructor(ctx: DurableObjectState, env: Env);
  fetch(request: Request): Response | Promise<Response>;
  alarm(): void | Promise<void>;
  find(key: string): Response | null | Promise<Response | null>;
  reset(): Awaitable<number>;
  static open(name: string): Counter | Promise<Counter>;
}
```

```
export version(): future<str>;

export class Counter extends DurableObject {
  new(ctx: DurableObjectState, env: Env) throws;
  fetch(request: Request): future<Response>;
  alarm(): future<unit>;
  find(key: str): future<Response!>;
  reset(): future<f64>;
  static open(name: str): future<Counter>;
}
```

* The result is a union of exactly one `Promise<P>` and the members that
  together are `P`, in any order: `T | Promise<T>`,
  `A | B | Promise<A | B>`, `T | null | Promise<T | null>`,
  `T | undefined | Promise<T | undefined>`, and `void | Promise<void>`,
  whose `void` is `undefined` as in any union. It is written out, or named
  by a type alias at its type arguments (`Awaitable<number>` above). The
  alias is one an input declares: a `type` in the `--provides` file itself
  declares nothing, and isn't seen.
* Every other result is provided as declared: a `Promise<T>` alone, one
  with no promise in it, and a union whose other members aren't its one
  promise's type. `Promise<A> | Promise<B>`, `A | Promise<B>` and
  `A | B | Promise<A>` keep every member, and so does `T | PromiseLike<T>`:
  only `Promise` is taken for the promise. Left as declared too:
  * Members that are the promise's type only once resolved. They are
    compared as written: `true | false | Promise<boolean>`,
    `A | B | Promise<AB>` for `type AB = A | B`, function types whose
    parameter names differ, and `(A & B) | Promise<B & A>` don't match.
  * An alias that isn't the whole result: `Awaitable<T> | null` is not
    expanded.
  * An alias that names a type which means something else, or isn't
    visible, where the result is written. The promise is read there, so
    for `type Aw = Thing | Promise<Thing>` in a namespace or module with
    its own `Thing`, a result `NS.Aw` stays the alias, unless the
    `--provides` file's `Thing` is that same one. An alias the shape is
    reached through is such a name: for
    `export type Chain = Awaitable<number>` in a module that declares
    `Awaitable`, a file that imports `Chain` alone keeps it as declared,
    and one that imports `Awaitable` too has `future<f64>`. A type
    parameter's default is one of the alias's names whether or not the
    result gives the argument.
  * An alias over a type with no evaluated form (`typeof x`, a conditional
    type, `keyof T` of a type parameter), wherever it's declared. A type
    parameter's default isn't evaluated either: with one that is an inline
    object, template, mapped, `keyof` or indexed-access type
    (`type Dflt<T = { a: number }> = T | Promise<T>`), `Dflt<Response>`
    stays as declared though it gives the argument. The usual defaults are
    followed: `unknown`, `any`, `void`, `{}`, `object`, `never`, a named
    type, `Record<…>` and `string[]`.
  * An alias whose default names an earlier parameter
    (`type Aw<T, U = T> = T | Promise<U>`): the default is not
    substituted, so `Aw<Response>` doesn't match.
* The rule is a call result's alone. A property of an exported class keeps
  its declared type, as its getter's result and its setter's parameter: it
  has no call for JS to await, and a writable one hands back the value JS
  set. That holds for a property of function type, result included
  (`handler: () => T | Promise<T>` is a getter of `fn() -> TOrFuture`),
  where the same property of an exported object is a provided function and
  takes the rule. A parameter keeps its type too, being a value JS passes.
* It applies only to what `--provides` names. Everywhere else, in an
  import's result or a function type's, `T | Promise<T>` stays an enum
  with a `Future` arm, and `void | Promise<void>` a `future<unit>?`.
* An exported class's methods took the rule later than functions did. An
  IR produced before then has such a method as the enum
  (`fetch(request: Request): ResponseOrFuture throws`) or the nullable
  future (`alarm(): future<unit>? throws`), where it is now `future<T>`:
  the language's implementation of it returns the future.

## IR lowering warnings

Whatever the IR producer (`src/lower`) reads less precisely than the
TypeScript says, by widening, dropping or merging, it reports as a
warning located at its use (`` `Owner.Anchor` ``), so every known loss
can be reviewed and later improved on. `ts-gen` prints each one
(`[ts-gen] ir: …`) whatever it goes on to emit: a generator is given the
IR, and repeats none of them. tests/workers-types.diagnostics
lists them for workers-types. The kinds are:

* **Widened**
  * A literal type widens to its primitive: `"text"` to `str`, `0.5 | 1`
    to `f64`, `true` to `bool`. A lone string literal result and a
    literal type argument (`KVNamespaceGetOptions<"text">`) are the usual
    cases. Literal parameters are kept as `@js(args)` constants instead.
    The IR has no literal type for a value (IR.md §13), so each one a
    value has widens: a result, a getter, an element, a callback's
    parameter. A property's write is the constant instead, as a
    parameter is: `mode: "byob"` is `get mode(): str` beside
    `@js(name = "mode", args = ("byob")) set modeByob()`.
  * An alias of one string literal (`type WakeLockType = "screen"`)
    declares no enum, and each use reads as the literal written in its
    place: `readonly type: WakeLockType` widens to `get type(): str`,
    `request(type?: WakeLockType)` is `request()` beside
    `@js(name = "request", args = ("screen")) requestScreen()`, and
    `number | AutoKeyword` is `f64 | "auto"`. An alias of the alias
    (`type Lock = WakeLockType`) is declared as the primitive (`type
    Lock = str`). Only as the argument of a type parameter that takes
    literals alone is it an enum of one arm: `Rounding<Hour>` over
    `Rounding<U extends "hour" | "minute">` names `enum Hour`, as
    `Rounding<"hour">` does. Rust declares that enum per
    monomorphization, where the argument is read; erased, the parameter
    reads at its bound and the enum is not emitted.
  * `null` alone reads as `Any?`.
  * A constructor's own type parameter, which the IR has no place for,
    reads as its default, its class or interface bound, or `Any`.
  * A union over type parameters reads as `Any`, since an enum has no
    type parameters to carry it.
* **Absent values merged**
  * `T | null | undefined` reads as `T?`, one absence writing
    `undefined`, or as `T?!` under `--strict-nullable`. `T | null` keeps
    `null` at any depth (`T!`).
  * `undefined`, `void` or `never` inside another type, other than as a
    type argument, reads as `Any?`.
  * `never` as a type argument reads as `unit`, except `Promise<never>`,
    which reads as `future<never>`. An `undefined` or `void` argument, or
    default, reads as `unit` too, and as `undefined` where the alias or
    default it instantiates is read: `Opt<undefined>` over `type Opt<T> =
    T | undefined` is `undefined`, as written out.
* **Read as `Any`**
  * A type with no IR form (a conditional type, `typeof x`, an
    unevaluated intersection), a recursive alias, an empty tuple, a lib
    type outside the `with` libs, a type declared outside the input, and
    a value named as a type.
  * Type parameters of a generic `--provides` class, in its instance and
    static members and its base. A method's own type parameter of the
    same name is kept.
* **Narrowed**
  * An intersection with no member that is every other (`Derived` of
    `Base & Derived`) reads as its first named member alone.
  * A type parameter bounded by anything but a class, interface or enum
    is unbounded.
* **Dropped**
  * A member or parameter of type `never`: the overload is uncallable.
  * A property whose type holds no value (`undefined`, `never`). A
    required one leaves its dictionary without a constructor, which
    would build it without the property: `interface Sealed { label:
    string; seal: never }` has `set_label` and no `Sealed::new`.
  * An index signature keyed by neither string nor number.
  * Construct signatures returning anything but a class or interface:
    the value keeps its getter.
  * An unevaluated TS `enum`.
  * A type alias's own declaration (`type Name = type;`, IR.md §3), when
    its type has no IR form (a conditional type), holds no value
    (`never`, `void`), is a union over its own type parameters (an enum
    for each use's type arguments), would add an enum or a lib type that
    no use declares, or names a function alias that is itself dropped,
    or when another declaration has its name. Its uses still read
    through it.
  * The alias of a type exported under another name (`export { Local as
    Public }` in a script or a namespace, IR.md §3), for the same
    reasons.
  * A value named as a type alias, where both are one class: `declare
    var SVGMatrix: typeof DOMMatrix` beside `type SVGMatrix = DOMMatrix`.
    The IR keeps the alias, which names the class, and the value has no
    Rust static. Any other value named as an alias is renamed (below),
    as is this one where the alias has no declaration.

  A dropped member, property, index signature or construct signature has
  no Rust binding, and its warning is printed whether or not `--export`
  selects its declaration. A binding the Rust generator skips that
  wasn't dropped here has the generator's own warning (`the IR declares
  no such member; skipped`, or `no binding for` the type it couldn't
  state). An overload set of which only some were dropped binds the
  rest.
* **Requiring nothing**
  * A dictionary whose constructors IR.md §7 leaves open keeps
    `@js(object) new()`, the empty object, and each required property
    stays a setter. The warning names the dictionary and the reason:
    * a required property keyed by a symbol (`[Symbol.iterator]`), which
      no field of a fill names. One named by a string that is no
      identifier (`"content-type"`) is a parameter
      ([Dictionary builders](#a-required-property-that-is-no-identifier));
    * a required property whose setter writes what its getter doesn't
      read (`get style(): CSSStyleDeclaration` beside `set style(cssText:
      string)`);
    * a parent that isn't a dictionary interface of the input (a class, a
      lib type, a union alias), or one given fewer type arguments than
      it takes. `Record<string, V>` and `Record<number, V>` are index
      signatures alone and no such parent; a `Record` over other keys
      (`Record<"a" | "b", V>`) is one;
    * a discriminated union with two discriminants, or two constructors
      that would share a key: branches of `kind: "a-b"` and `kind: "a b"`,
      both `new aB()`, or a property of literals no one type holds (`v:
      "a" | 1`), each a constant of its own `new()`.
* **Declared nowhere**
  * A name nothing declares is an empty class, as a lib type no `with`
    lib declares is: `declare function open(s: Secret): void` with no
    `Secret` gives `class Secret {}`. Nothing declares it when it's
    neither in the input, nor in a `with` lib, nor one of the built-in
    lib types (the js-sys globals, the web platform defaults, the
    iteration interfaces), so a type of a package whose `.d.ts` isn't an
    input is one, and so is a lib type outside those (`ReadonlyMap`).
    The warning names it once, not at each use, and only where the IR
    comes to declare the class: nothing in the IR tells it from one the
    input declares, and a Rust type for it is `--external`'s to give.
* **Renamed**
  * Overloads whose keys collide, and a parameter repeating an earlier
    one's name.
  * A value named as a type of its scope, without a warning, as its JS
    name is kept. TypeScript keeps types and values in separate
    namespaces, and the IR has one (IR.md §4), so `declare const
    Cloudflare: Cloudflare` beside `interface Cloudflare` is the getter
    `cloudflare`, `@js(name = "Cloudflare")`: the name in lower camel
    case (`URL` is `url`), numbered where a type, value or namespace of
    the scope has it (`env2`). A `var`'s getter and setter take one name.
    A function the module provides (`--provides`) is renamed the same
    way, and is still exported to JS under its own name.
    The Rust binding is the same either way: a static is named for its
    JS name in snake case, with `js_name` where they differ.
* **Read as another arm**
  * A payload enum with arms the bridge tests the same way, such as two
    interfaces (any object), two numbers, two arrays or two tuples of one
    length: reading one, the first of them in discrimination order takes
    every value of the others (IR.md §8). An array ahead of a tuple is
    reported with it, as it takes the tuple too. The warning is located
    at each member that reads the enum, by its key
    (`` `RequestInit#get:body()` ``), and names the result or the
    parameter, the enum, the arms and the test they share. A JS value is
    read into an import's result, a getter's included, an export's
    parameter, the arguments of a callback JS calls and the result of one
    JS provides, also through `T?`, `arr<T>`, a tuple, `future<T>` and
    the payloads of an enum read there. A parameter or setter that only
    writes the enum isn't reported. Nor, yet, is an enum read as the type
    argument of a class or interface (`Map<Str, E>`).
