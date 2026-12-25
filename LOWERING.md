# Lowering: TypeScript → IR

This document is the reference for how the producer (`src/`) lowers
TypeScript declarations to the ts-gen IR: the constructs it handles, the
IR each lowers to, and the rule behind it. [IR.md](IR.md) specifies the
IR, and states many of the producer's rules beside the forms they
produce; those are linked from here rather than repeated. Every
generator reads the IR this produces, so a rule here holds for all of
them. What the Rust generator makes of the IR is in
[CONVENTIONS.md](CONVENTIONS.md).

The IR of an example is what `ts-gen --input <file>.d.ts --ir` prints,
less its `ir 1;` header and the declarations of the lib types it names.
Keep the file in sync with the producer's fixtures (`tests/fixtures/*.d.ts`
and `tests/lower/*.d.ts`, each paired with its `<name>.tw`).

> **Maintenance**: when changing how a construct lowers, or lowering a
> new one, update this file in the same PR. Diff-only snapshot changes
> that aren't documented are a smell.

## Contents

* [Primitive and built-in types](#primitive-and-built-in-types)
* [Optional and nullable types](#optional-and-nullable-types)
* [Arrays and typed arrays](#arrays-and-typed-arrays)
* [Unions](#unions)
* [Intersections take their most specific member](#intersections-take-their-most-specific-member)
* [Classes and interfaces](#classes-and-interfaces)
* [Anonymous interface synthesis](#anonymous-interface-synthesis)
* [Discriminated unions](#discriminated-unions)
* [`var X: { new(...): T }` patterns](#var-x--new-t--patterns)
* [Module-scoped constructor variables](#module-scoped-constructor-variables)
* [Variables](#variables)
* [Constants](#constants)
* [Overloads and parameters](#overloads-and-parameters)
* [Cancellation](#cancellation)
* [`Iterable<T>` returns](#iterablet-returns)
* [Type parameters](#type-parameters)
* [Doc comments](#doc-comments)
* [`@throws` JSDoc](#throws-jsdoc)
* [`@tw-abi` JSDoc](#tw-abi-jsdoc)
* [Deprecation](#deprecation)
* [Features](#features)
* [`--annotate` side files](#--annotate-side-files)
* [`--attr` annotations](#--attr-annotations)
* [Module declarations and namespaces](#module-declarations-and-namespaces)
* [Type aliases](#type-aliases)
* [Enums](#enums)
* [Type-level evaluation](#type-level-evaluation)
* [Reach](#reach)
* [Synthesized names](#synthesized-names)
* [Duplicate identifiers](#duplicate-identifiers)
* [`--provides` results](#--provides-results)
* [IR lowering warnings](#ir-lowering-warnings)

---

## Primitive and built-in types

| TypeScript                            | IR                                              |
| ------------------------------------- | ----------------------------------------------- |
| `string`                              | `str`                                           |
| `number`                              | `f64`                                           |
| `boolean`                             | `bool`                                          |
| `bigint`                              | `bigint`                                        |
| `symbol` / `unique symbol`            | `Symbol`                                        |
| `void`, `undefined`                   | no result; `unit` as a type argument            |
| `null`                                | `Any!`; `Any?` inside another type              |
| `any` / `unknown`                     | `Any`                                           |
| `never`                               | `never`, as a result                            |
| `object`                              | `Object`                                        |
| `T[]`, `Array<T>`, `ReadonlyArray<T>` | `arr<T>`                                        |
| `[A, B]`                              | `(A, B)`; `Tuple<A, B>` as a type argument      |
| `(a: A, ...rest: B[]) => R`           | `fn(A, ...arr<B>) -> R`                         |
| `Promise<T>`, `PromiseLike<T>`        | `future<T>`                                     |
| `ReadonlySet<T>`, `ReadonlyMap<K, V>` | `Set<T>`, `Map<K, V>`                            |

The types are [IR.md §3](IR.md#built-in-types)'s. A `Promise<T>` result
makes its callable async, whose failures are the future's
([`@throws`](#throws-jsdoc)).

`never` is dropped from a union, so a merged `value: T` /
`value?: never` property is `T?` (see
[Optional and nullable types](#optional-and-nullable-types)). A property
that holds only `never`, `void` or `undefined` isn't lowered, nor an
overload with a `never` parameter; inside another type `never` reads as
`Any?`, and as a type argument `unit`. A parameter of `null` alone is a
[constant](#literal-parameters) of the call.

TypeScript's built-in `PropertyKey` is recognised without a declaration
and lowers exactly like `string | number | symbol`.

## Optional and nullable types

`null` and `undefined` are ordinary union members to the producer, as in
TypeScript. Every union is built through one constructor that keeps it
in a canonical form: nested unions are flattened, repeats are dropped,
`void` inside a union is `undefined`, value members keep their source
order and the empties come last, `null` before `undefined`. A union of
one value and an empty is still a union, so `T | null`, JSDoc `?T` and
`T?` are all `T | null`, and `null | undefined` is a union of the two
empties. Optionality is a property of the declaration, not the type:
`x?: T` and `f(x?: T)` record `optional` beside a plain `T`, and a
parameter with a default initializer (`f(x = 1)`) is optional too.

The IR states which empties a position admits as `T?`, `T!` or `T?!`.
[IR.md §9](IR.md#9-nullability) has which of them a TypeScript union
lowers to, by default and under `--strict-nullable`, and the setter's,
which takes its property's type less `undefined` in both modes. `any`
and `unknown` are `Any` whatever empties the union adds, and `null |
undefined` with nothing else is `Any?`.

* `undefined` is absence. A parameter is omittable when it is optional,
  or when it is trailing and its type admits `undefined` (so a required
  trailing `x: T | undefined` lowers like `x?: T`). Trailing-ness
  follows the omission chain: a parameter is trailing when every
  parameter after it can be omitted too. An omittable parameter is an
  [overload per prefix](#overloads-and-parameters) and drops `undefined`
  from its type; one that cannot be omitted, or that another argument
  follows, keeps `T?`. A trailing parameter that admits only `undefined`
  (`a: undefined`, `a: void`) is left no arm, so it is only ever omitted:
  `f(a: undefined)` is `f()` alone. One that another argument follows is
  no parameter either, and the call passes `undefined` in its place:
  `f(a: A, b: undefined, c: A)` is `@js(args = (a, undefined, c)) f(a: A,
  c: A)`.
* A required `x: null | undefined` has `null` as the one value to write,
  which the constructor fills (`x = null`) and its setter passes
  (`@js(args = (null)) set x();`).

```ts
f1(x: T | null): void;
f2(x: T | undefined): void;
f3(x?: T | null): void;
f4(a: T | undefined, b: number): void;
f5(a?: T, b?: T | null, c?: number): void;
```

```
f1(x: T!) throws;
f2() throws;
f2(x: T) throws;
f3() throws;
f3(x: T) throws;
f4(a: T?, b: f64) throws;
f5() throws;
f5(a: T) throws;
f5(a: T?, b: T) throws;
f5(a: T?, b: T?, c: f64) throws;
```

### `--strict-nullable`

`--strict-nullable` (library: `ts_gen::lower::Options::strict_nullable`)
lowers `T | null | undefined` and `x?: T | null` to `T?!` rather than
`T?`, keeping `null` apart from `undefined`: `lookup(): string | null |
undefined` is `lookup(): str?!`, and above `f3(x: T!)`, `f5(a: T?, b:
T!)` and `f5(a: T?, b: T?!, c: f64)`.

## Arrays and typed arrays

`T[]`, `Array<T>` and `ReadonlyArray<T>` are the same TypeScript type
and lower identically, to the sequence `arr<T>`
([IR.md §11](IR.md#11-sequences-and-memory)); `ArrayLike<T>` is the
distinct TS type that stays a reference to the lib's class
(`ArrayLike<Str>`).

### Typed-array unions

`TypedArray | number[]` (or `bigint[]` with `BigInt64Array` /
`BigUint64Array`) is how wasm-bindgen declares a numeric slice
argument, and how libraries accept either form. The IR states the union
as its enum, as any other:

```ts
function take(values: Uint8Array | number[]): void;
function take64(values: BigInt64Array | bigint[]): void;
function fill(data: Uint8ClampedArray | number[]): void;
```

```
take(values: TakeValues) throws;
take64(values: Take64Values) throws;
fill(data: FillData) throws;

enum TakeValues { Uint8Array(Uint8Array); F64Array(arr<f64>); }
enum Take64Values { BigInt64Array(BigInt64Array); BigIntArray(arr<bigint>); }
enum FillData { Uint8ClampedArray(Uint8ClampedArray); F64Array(arr<f64>); }
```

The typed array's copy, `u8[]` for a `Uint8Array`, is no overload the
IR declares, for a bare typed array (`f(data: Uint8Array)`), a union of
one, an alias or a setter's value alike: a language derives it where it
copies one in ([IR.md §11](IR.md#11-sequences-and-memory)). A bare
`bigint[]` stays `arr<bigint>`, like a scalar `bigint`.

### `{@slice}` JSDoc hints

A `{@slice view}` inline tag in a `@param` description adds a view of
the caller's memory as an overload of its own
([IR.md §11](IR.md#views-t-and-mut-t)), and `{@slice mut view}` one the
callee writes into: `data: Float64Array | number[]` of `Sink.write`
hinted `view` is the overloads `data: SinkData` and `data: *f64[]`, and
`buf: Uint8Array` hinted `mut view` is `buf: Uint8Array` and `buf: *mut
u8[]`. `{@slice
array}` adds the plain `Array` of a typed array's elements
(`values: BigInt64Array | bigint[]` is `values: EntriesValues` and
`values: arr<i64>`), and `{@slice copy}` makes a `number[]` the typed
array's copy (`values: f64[]`).

An `ArrayBufferView` is any typed array or a `DataView`, so its view is
of its bytes, as [a buffer's](#buffers) is: `into: ArrayBufferView`
hinted `mut view` is `into: ArrayBufferView` and `into: *mut u8[]`. The
callee is given a `Uint8Array`, whatever array it reads the bytes as.

A view beside a handle is never `null`: where the parameter can be, the
handle is. `pixels: ArrayBufferView | null` hinted `view` is `pixels:
ArrayBufferView!` and `pixels: *u8[]`, and `data: ArrayBuffer |
ArrayBufferView | null` is `data: buffer!` and `data: *u8[]`.

A view of a typed array with an `ArrayBuffer` argument
(`Uint8Array<ArrayBuffer>`), whose callee rejects shared memory, is
`@js(unshared) data: *u8[]`. An `ArrayBufferView<ArrayBuffer>` and a
buffer of one [drop the argument](#typed-array-buffer-arguments) before
the hint is read, so their views don't state it. The tag is stripped
from the doc comment, and an unknown mode or parameter name warns and is
ignored.

A tag in a property's doc comment states how the constructor parameter
that fills the property takes a list. Its setter takes what its getter
reads, since a property is one field ([IR.md §6](IR.md#member-forms)):
`values: Float64Array | number[]` hinted `array` is `new(values:
WeightsValues)` and `set values(value: WeightsValues)`. A property
retains its value, so `view` and `mut view` there read as `copy`, with a
warning.

### Typed-array buffer arguments

Since TS 5.7 the typed arrays, `DataView` and `ArrayBufferView` are
generic over their buffer (`Uint8Array<ArrayBuffer>`,
`Float64Array<ArrayBufferLike>`). The lib's classes aren't, so the
argument is dropped in every position without a warning, and
`Uint8Array<ArrayBuffer>` lowers exactly like `Uint8Array`.

### Buffers

`ArrayBuffer | ArrayBufferView`, however it's spelled (`BufferSource`
included) and whatever else the union holds, is how a JS API says
"bytes": the IR's `buffer` ([IR.md §11](IR.md#11-sequences-and-memory)).

```ts
function digest(data: BufferSource): Promise<ArrayBuffer>;
function put(key: string, value: string | ArrayBuffer | ArrayBufferView): void;
function read(key: string): ArrayBuffer | ArrayBufferView | undefined;
```

```
digest(data: buffer): future<ArrayBuffer>;
put(key: str, value: PutValue) throws;
read(key: str): buffer? throws;

enum PutValue { Str(str); Buffer(buffer); }
```

A named alias of the union is the same `buffer`, under any name (`type
BufferSource = buffer`), and one that holds the buffer beside other arms
is its enum (`enum Body { Str(str); Buffer(buffer); }`). A typed array named beside the
buffer (`ArrayBuffer | ArrayBufferView | Uint8Array`) keeps an overload
of its own (`buffer`, `Uint8Array`), and a `{@slice
view}` is an overload beside the buffer's (`peek(data: buffer)`,
`peek(data: *u8[])`), also where the buffer can be `null`
(`peekMaybe(data: buffer!, label: str)`, `peekMaybe(data: *u8[], label:
str)`). An `ArrayBufferView` without the `ArrayBuffer` is no `buffer`,
and [is lent the same bytes](#slice-jsdoc-hints).

## Unions

A union lowers to an `enum` of its arms, in the order the TypeScript
writes them ([IR.md §8](IR.md#8-enums)). An enum's arms are tested as
declared and a union is unordered, so an arm is listed ahead of an
earlier one whose test would take its values: a string literal ahead of
`string`, a class ahead of an interface with no `instance`, a subclass
ahead of its class (`Event | MessageEvent` is `MessageEvent(MessageEvent);
Event(Event);`), an interface with an `instance` ahead of a class it
extends, one that is [told from what it
extends](#an-interface-told-from-what-it-extends) ahead of that and
after every other class, array, function, promise and buffer, and
`any` or a type parameter last. Arms whose tests
share no value stay as written, but for a class beside a buffer, which
is listed ahead of it unless an arm is tested after the buffer and ahead
of the class (`ParcelBytes | BufferSource | Parcel`, with `interface
ParcelBytes extends Parcel` told by its `byteLength`, is `Buffer(buffer);
ParcelBytes(ParcelBytes); Parcel(Parcel);`). `null` and `undefined` are its
empties, written on the use and never arms
([Optional and nullable types](#optional-and-nullable-types)). The IR has
no union type: a generator binds the declaration, and the producer alone
decides which uses share one and what it is named.

An arm that names a union alias is an arm of that alias's enum, a nested
enum arm ([IR.md §8](IR.md#flattened-payload-enums)): `Zoned | Like` is
`enum … { Zoned(Zoned); Like(Like); }`. A named set of string literals
is one too beside another type, `Mode | number` being `Mode(Mode);
F64(f64);`, and a literal the set holds isn't an arm again. Among
literals alone its literals are listed in its place, since an enum of
literals has no payload: `Mode | "x"` is `Fast`, `Slow`, `X`.

Literals alone, of more than one kind or numbers alone, are one enum of
them, each an arm in the order written ([IR.md §8](IR.md#unions)):
`mode: true | "x" | "y"` in `Options` is
`enum OptionsMode { @js(true) True; @js("x") X; @js("y") Y; }`,
`"auto" | 0 | 1 | 2` is `Auto`, `0`, `1`, `2`, `Mode | 1` is
`Fast`, `Slow`, `1`, and `level: 0 | 1 | 2` in `Options` is
`enum OptionsLevel { 0; 1; 2; }`. A number
is a literal of any size, and one that is no integer is one too:
`0.5 | "auto"` is `0.5; @js("auto") Auto;`. It is the type
of every use, read or written: a result, a parameter, a setter's value,
a constructor's field. So adding a literal of any kind to them adds one
arm. A carrier enum is only a TypeScript `enum` of numbers
([Enums](#enums)).

Literals beside their own primitive are an open set, which ends in the
primitive as its `@fallback`, taking every other value as a box:
`"fast" | "slow" | string` is `@js("fast") Fast; @js("slow") Slow;
@fallback Other(Str);`, and `200 | 404 | number` is `200; 404;
@fallback Other(F64);`, a literal that is no integer included. The set holds the union's other members too: `1 | Blob |
number` is `1; Blob(Blob); @fallback Other(F64);`. An enum has
one `@fallback`, so where `string` and `number` each stand beside
literals of their own, both are tested arms, after the literals they
take: `"a" | 1 | string | number` is `@js("a") A; 1; Str(str);
F64(f64);`. Beside a primitive with no literals of its own, the other
is still the fallback: `"a" | string | number` is `@js("a") A;
F64(f64); @fallback Other(Str);`.

One literal alone is the enum of it, in every position a value crosses
([IR.md §8](IR.md#unions)): `c1(t: "screen")` is `c1(t: C1T)` with
`enum C1T { @js("screen") Screen; }`, `mode: "x"` in `Opts` is
`OptsMode`, and `type Lone = "only"` is `enum Lone`. A binding of the
one value is then a binding of an arm, which another literal only adds
to ([Literal parameters](#literal-parameters)). A readonly numeric
literal of a static side or a `const` crosses nothing: it is a
[constant](#constants), and declares no enum.

Any other literal isn't an arm: a literal beside another type widens to
its primitive. `number | "auto"` is `F64(f64); @js("auto") Auto;`,
`Foo | true` is `Foo(Foo); Bool(bool);`, `1 | Foo` is `F64(f64);
Foo(Foo);`, and `true | false | "x"`, which is `boolean | "x"`, is
`Bool(bool); @js("x") X;`.

### Declared and named

A union an alias names is the enum of that name. Any other is the enum of
where it is written, declared after the declarations of the container it
is written in (the top level, a namespace, a `module` block), and named
for its owner, a class, an interface or a function, and its use there:

1. `<Owner><Use>`, the path to the value: `MailContent` for a property,
   `ElementContent` for a parameter of a method of `Element`,
   `ConnectAddress` for the parameter of a function `connect`, and
   `ShapeKind` for a property named `kind`. What a method gives is
   `<Owner><Method>Result`, a method's name being what it does:
   `R2BucketGetResult` for the result of `R2Bucket.get`, and
   `<Function>Result` for a function's own.
2. `<Owner><Method><Use>`, for a method's parameter that can't have the
   first: `SubtleCryptoSignAlgorithm`.
3. Either with `Kind`, beside a declaration of it, or of [its
   words](#names-of-the-same-words): with an `interface RequestInit`,
   `init: string | RequestInit` in `Request` is `RequestInitKind`, and
   with an `interface IncomingRequestCfPropertiesTLSClientAuth`, the
   `tlsClientAuth` of `IncomingRequestCfProperties` is
   `IncomingRequestCfPropertiesTlsClientAuthKind`. A literal alone is no
   kind of its use.
4. Otherwise for its arms, `StrOrStrArray`, and every enum of those arms
   named so in the container is the one enum. A name over 64 characters
   keeps its leading arms and counts the rest (`AOrBOr3More`), and two
   that still spell the same are numbered. A literal alone is a word of
   any meaning, so it is named for its own use too, `ModeByob`, which no
   other use of the literal renames.

Each is [spelled](#synthesized-names) so that its parts' words keep their
boundaries: the `ELEMENT_NODE` of `Node` is `NodeElementNode`.

A use takes the first of its names it can have. Uses that ask for one
name with the same arms are one enum, so the parameters `content` of
`Element.before` and `Element.after` are the one `ElementContent` while
they agree. Where uses with different arms ask for one name, none of them
has it and each takes its next: the `algorithm` of `SubtleCrypto.sign`
and of `SubtleCrypto.digest` are `SubtleCryptoSignAlgorithm` and
`SubtleCryptoDigestAlgorithm`. A use inside a declaration that owns
nothing, an alias's body or a class's type parameters, asks for
`<Declaration>Kind`.

Nothing is shared between owners. The same arms under the same name in
two interfaces are two enums, and a union written in place is no alias's
enum for having its arms: what the source writes once, through an alias,
is what changes together.

So an enum is renamed only by its own owner, and by what spells exactly
its name. Adding `Cache.remove(keys: string | string[])` leaves `KvKeys`
as it is, and so does a `type Keys = string | string[]`. Adding
`Kv.list(keys: string | number)` makes `KvKeys` the `KvDeleteKeys` and
`KvListKeys` of its two methods, and adding an `interface KvKeys` renames
the enum `KvDeleteKeys`.

Another owner's use spells a name too, since a name is the words of its
path joined: `Foo.barBaz` and `FooBar.baz` both ask for `FooBarBaz`. They
are one enum while their arms agree, and a use of other arms under that
name in either owner, `FooBar.qux(baz: boolean | number)`, leaves it to
none of them: both are then `FooBarBazKind`.

A use names the one union its type is, or is of: `keys: (string |
number)[]` in `Kv` is `arr<KvKeys>`. A union inside another's arm is the
type of an element or an argument of it and takes no name of the use, so
`to: string | (string | number)[]` in `Nest` is `NestTo`, of `Str` and
`arr<StrOrF64>`. Two unions a use is of both claim its name and are named
for their arms: a getter's and its setter's where they differ (`get x():
string | number` beside `set x(v: string | number | boolean)` are
`StrOrF64` and `StrOrF64OrBool`, of [two methods](#a-setters-union)),
the results of two overloads, and a
function type's parameter and its result.

A dictionary's [object constructor](#classes-and-interfaces) takes the
properties its parents require too, each a use of its own: the `to:
string | Blob` of `Base` is `ChildTo` in the constructor of `Child
extends Base`, an enum of the property's arms. A union the property's
type is only of is the enum the property names in the parent beside it,
since a list of another enum is no list of it: `keys: (string |
number)[]` of `Base` is `arr<BaseKeys>` in both constructors.

An arm is named for what it holds ([IR.md §8](IR.md#8-enums)), in
[its words](#synthesized-names): `"deflate-raw"` is `DeflateRaw`,
`"NOT_FOUND"` is `NotFound`, and one word is as it is written (`"BGRA"`
is `BGRA`, a class `URL` is `URL`). A
number literal's arm is named by the number, and written as it: `200 |
404 | -1` has the arms `200;`, `404;` and `-1;`, and each generator
spells the name as its language's identifier. Any other name the
producer makes is an identifier, an enum's own name included, where a
number is spelt as a word. One that is a lone digit is its word, a
number's as a string's (`0` and `"0"` are `Zero`, to `Nine`); any other
that starts with a digit takes `N` (`404` is `N404`, `"2d"` is `N2d`);
and a negative number is `Neg` before its magnitude (`NegOne`,
`Neg16`). So `0 | 1 | 2` is `enum ZeroOrOneOrTwo { 0; 1; 2; }`, and the
parameter of a required property `0` is `zero`.

```ts
interface Mail {
  to: string | string[];
  cc?: string | string[];
  disposition: "inline" | "attachment";
}
interface Pool { pooling: "mean" | "cls" }
interface Rank { queries: string | string[]; pooling: "mean" | "cls" }
interface Element {
  before(content: string | Blob): void;
  after(content: string | Blob): void;
}
interface SubtleCrypto {
  sign(algorithm: string | SignAlgorithm): void;
  digest(algorithm: string | DigestAlgorithm): void;
}
```

```
interface Mail {
  get to(): MailTo;
  get cc(): MailCc?;
  get disposition(): MailDisposition;
}
interface Pool { get pooling(): PoolPooling; }
interface Rank { get queries(): RankQueries; get pooling(): RankPooling; }
interface Element {
  before(content: ElementContent) throws;
  after(content: ElementContent) throws;
}
interface SubtleCrypto {
  sign(algorithm: SubtleCryptoSignAlgorithm) throws;
  digest(algorithm: SubtleCryptoDigestAlgorithm) throws;
}
enum MailTo { Str(str); StrArray(arr<str>); }
enum MailCc { Str(str); StrArray(arr<str>); }
enum ElementContent { Str(str); Blob(Blob); }
```

`to` and `cc` are two uses of `Mail` and two enums, as `pooling` is one
of `Pool` and one of `Rank`. The two `content` of `Element` ask for one
name with the same arms and are one enum; the two `algorithm` of
`SubtleCrypto` differ, and each is its method's.

An enum has no type parameters. A union alias that has them declares
nothing: each use is the enum of its arguments, named as the alias where
they are the defaults (`Info`) and as any union the use writes otherwise,
and an arm naming a type parameter still open there is `Any`. Literals
alone as a type argument, an element of an `in` bound, or its default are
the one enum of their set at the top level, named for the literals
(`HourOrMinute`), since an argument is told to be in a bound by its name
([IR.md §13](IR.md#bounds)).

A lib (`--emit-lib`) states such an alias all the same, read there or
not, as the one enum of its defaults: an input against the lib names the
lib's declarations, and has no arms of the alias to make an enum of its
own arguments from. std's `type IteratorResult<T, TReturn = any> =
IteratorYieldResult<T> | IteratorReturnResult<TReturn>` is

```
enum IteratorResult {
  IteratorYieldResult(.IteratorYieldResult<Any>);
  IteratorReturnResult(.IteratorReturnResult<Any>);
}
```

and an input's `next(): IteratorResult<string>` is `next():
IteratorResult`. The arguments are dropped, and the producer warns of
each such use once, as it is written (``` `IteratorResult<Str>`: the lib
`std` declares `IteratorResult` as an enum, which takes no type
arguments, so they are dropped ```), unless every one of them is `any`.

A union the input writes is the input's own enum, even with the arms of
an enum a `with` lib declares: only a use that names the lib's alias is
the lib's enum. It is named apart from every name of its libs, so a use
named `timeZoneName` in an input's own `DateTimeFormatOptions` leaves
`DateTimeFormatOptionsTimeZoneName` to std's `Intl` and is
`DateTimeFormatOptionsTimeZoneNameKind`.

### A parameter's union

A parameter or setter typed by a union is typed by the union's enum,
however the declaration spells it: a named alias is its enum, and a
union written in place the enum of its use. The IR has no flag for how a
generator takes it. Which parameters have a variant per arm is derived
from the enum ([IR.md §7](IR.md#a-parameter-of-an-enum)), and each
generator binds the enum as its language does
([CONVENTIONS.md](CONVENTIONS.md#reads-and-writes) for Rust):

```ts
type Whole = Blob | Fields | string;
type Generic = Stream<string> | string;
type Lists = string[] | number[];
type Nested = Whole | number;
declare function whole(x: Whole): void;
declare function generic(x: Generic): void;
declare function lists(x: Lists): void;
declare function nested(x: Nested): void;
declare function inline(x: Blob | number): void;
declare function beside(x: Generic | Blob): void;
declare function many(x: Whole[]): void;
```

```
whole(x: Whole) throws;
generic(x: Generic) throws;
lists(x: Lists) throws;
nested(x: Nested) throws;
inline(x: InlineX) throws;
beside(x: BesideX) throws;
many(x: arr<Whole>) throws;

enum Nested { Whole(Whole); F64(f64); }
enum InlineX { Blob(Blob); F64(f64); }
enum BesideX { Generic(Generic); Blob(Blob); }
```

An arm that is an enum of payloads is the one type it is, so
`fetch(input: RequestInfo | URL)` is `fetch(input: FetchInput)` alone:
a caller holding a `RequestInfo` passes it through the enum's derived
variant, `fetch(input: RequestInfo)` ([IR.md
§7](IR.md#a-parameter-of-an-enum)), and the producer declares no
overload of it. A union written in place is its enum too, where the
bridge can't tell two of its arms apart (`Foo | Bar`, of interfaces with
no `instance`, is `enum EitherX { Foo(Foo); Bar(Bar); }`): the caller
states the arm.

A typed array beside a list of numbers is the enum alone, [with no
overload of its copy](#typed-array-unions). An enum a `with` lib
declares is a named alias's, and is written the way the lib's own build
writes it.

An overload that is one arm of another overload's enum parameter, the
same call with the same result, is dropped: the enum's
[derived variants](IR.md#a-parameter-of-an-enum) state it. So is one
whose every variant another overload states, the same call with the
same parameter names. An overload whose parameter is named apart from
the enum's stays, and so does one beside any other parameter, a
`buffer`'s among them:

```ts
type Whole = Blob | string;
declare class K {
  f(x: Whole): void;
  f(x: string): void;
  f(x: number): void;
  g(x: ArrayBuffer | ArrayBufferView): void;
  g(x: ArrayBuffer): void;
}
```

```
class K {
  f(x: Whole) throws;
  f(x: f64) throws;
  g(x: buffer) throws;
  g(x: ArrayBuffer) throws;
}
```

### A setter's union

A setter takes what its getter reads ([IR.md §6](IR.md#6-properties)),
so a property typed by a union has one setter of its enum, as a
parameter of the same union would. A union a union utility leaves is
declared as any other is
([type-level evaluation](#type-level-evaluation)), integers and open
sets included:

```ts
type Value = string | number | boolean | string[];
type Either = Foo | Bar | string[];
type Bytes = Uint8Array | string | number[];
type Tone = "soft" | "loud" | true | "off";
interface Filter {
  eq?: Exclude<Value, string[]>;
  fb: Exclude<Either, string[]>;
  t: Exclude<Bytes, number[]>;
  tone: Exclude<Tone, "off">;
}
```

```
interface Filter {
  @js(object = { fb = fb, t = t, tone = tone })
  new(fb: FilterFb, t: FilterT, tone: FilterTone);
  get eq(): FilterEq?;
  set eq(value: FilterEq);
  get fb(): FilterFb;
  set fb(value: FilterFb);
  get t(): FilterT;
  set t(value: FilterT);
  get tone(): FilterTone;
  set tone(value: FilterTone);
}

enum FilterEq { Str(str); F64(f64); Bool(bool); }
enum FilterFb { Foo(Foo); Bar(Bar); }
enum FilterT { Uint8Array(Uint8Array); Str(str); }
enum FilterTone { @js("soft") Soft; @js("loud") Loud; @js(true) True; }
```

A property is one field ([IR.md §6](IR.md#member-forms)), so its
setter has no overloads: the variants a parameter of its enum derives,
a typed array's copy among them, are each language's. A constructor
that fills the property takes what the setter does, or what a `{@slice}`
hint on the property says.

An accessor pair TypeScript declares that is no field, a setter of
another type than its getter's (`set classList(value: string)` beside
`get classList(): DOMTokenList`), or one that doesn't take the `null`
its getter reads (`get parent(): Node | null` beside `set parent(v:
Node)`), is two methods, in a provided class too:

```
@js(getter, name = "classList")
getClassList(): DOMTokenList;
@js(setter, name = "classList")
setClassList(value: str);
```

They're named `get` and `set` and the property's name, numbered where a
member already has the name (`getTitle2`), static or not. A setter of a
constant arm (`@js(args = ("auto")) set p();`) writes no value of the
field's, so it stays a setter beside them. Types are compared as the
validator compares them, so an alias and its expansion are one type:
`get cb(): Cb` beside `set cb(v: (x: number) => void)` is one field.
A setter's value is still
what TypeScript declares less `undefined`: `set title(v: string |
number)` beside `get title(): string` is `setTitle(value:
ElementTitle)`.

## Intersections take their most specific member

Parsing normalises every intersection: nested `&` is inlined, repeats
and the identity elements `unknown` and `object` are dropped, since
`A & object` is `A`, and `any` absorbs the whole intersection as in
TypeScript. An inline `{ … }` reads as `object`, so where an
intersection is not hoisted to an interface (see
[Intersections](#intersections) under anonymous interface synthesis)
the common required-field refinement collapses to the named type, and
`(string & {})` inside a union is the plain `string` arm. A single
survivor is used bare; none is `Object`.

Two or more surviving members are read as one of them, a bound. `A & B`
is a subtype of every member, so each member is a sound upper bound and
the only question is which is most specific: a named member whose
ancestor chain contains all the others. Unrelated members are typed as
the first of them that names a declared type; with none it is `Any`:

```text
Options & { onlyIf: Conditional }    -> Options     (literal refines Options)
"a" | "b" | (string & {})            -> "a" | "b" | string
T & { id: string }                   -> T
Derived & Base                       -> Derived     (Derived extends Base)
Derived & any                        -> any
{ a: string } & { b: number }        -> Object
Derived & Unrelated                  -> Derived     (no member subtypes the other: the first)
string & number                      -> Any         (no declared member)
```

The IR reads an intersection as the member that is every other, wherever
it's listed (`Base & Derived` is `Derived`, and `D1Meta &
Record<string, unknown>` is `D1Meta`, as every object is an open record),
and with none as its first named member. A read and a write take that
one type alike, so a write of unrelated members is typed as the first of
them and accepts a value that is only that part:

```
covered(value: Derived) throws;    // `value: Base & Derived`
unrelated(value: Derived) throws;  // `value: Derived & Unrelated`
set stamp(value: Moment);          // `stamp?: Moment & Tagged`
```

The IR states the member alone, and the producer reports the parts it
leaves out where it lowers the type (`` `Derived & Unrelated` reads as
`Derived` alone ``).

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

## Classes and interfaces

A class is a `class` of the IR and an interface an `interface`
([IR.md §4](IR.md#classes-and-interfaces)), with a member per
declaration ([IR.md §6](IR.md#member-forms)): a property is a `get` and
a `set`, a `readonly` one the `get` alone, a static `readonly` one of a
numeric literal a [constant](#constants), and an `abstract` class has
no `new` (you can't `new` an abstract class).

```ts
declare class Greeter {
  constructor(name: string);
  greet(): string;
  readonly bar: string;
  baz: number;
}
```

```
class Greeter {
  new(name: str) throws;
  greet(): str throws;
  get bar(): str;
  get baz(): f64;
  set baz(value: f64);
}
```

Interfaces are classified by shape (see `parse/classify.rs`):

* **Class-like** — has methods, used as a type: its members, and no
  constructor.
* **Dictionary** — properties only, no methods, used as an options bag:
  its getters and setters, and an object constructor over the properties
  it requires. [IR.md §7](IR.md#object-constructors) has what the
  constructors take and fill: required, literal, union-typed, `readonly`
  and index-signature properties, and those whose name is no identifier.

Classification looks through the parents: an interface with no members
of its own that extends dictionaries is a dictionary, and one under a
class or a class-like interface, however far up, is class-like whatever
its own members: an object built of `readonly id: string` alone would
lack the `fetch()` its parent `Fetcher` declares, so `interface Stub
extends Fetcher { readonly id: string }` has no constructor.

Multiple interface declarations with the same name + module context merge:
their members union, their `extends` lists merge. An interface also merges
into a same-named class, its parents [the class's](#a-classs-parents) after
the class's own; two classes, or an interface and a type alias or
enum, don't (see [Duplicate identifiers](#duplicate-identifiers)). As in
TypeScript, a method's overloads accumulate across the merged declarations
(see [overloads](#overloads-and-parameters)), while a property,
getter or setter declared again stays one member.

### An interface the lib declares too

TypeScript merges an input's global interface with the one its lib
declares under that name: `interface Promise<T> { tap(...): Promise<T>
}` adds `tap` to the built-in, and `Promise<Config>` is the built-in
promise still. So it is here. A global interface with no JS value of its
own adds to the declaration the input is read beside, where its name
is one of

* a class or an interface of a `--with` lib (the standard library's
  `Map`, `Set`, `Iterable`, `Error`), or
* a type of TypeScript's own lib that is read with no declaration: one
  the IR has a type for (`Promise`, `PromiseLike`, `Array`,
  `ReadonlyArray`, `Record`, `ReadonlySet`, `ReadonlyMap`), a built-in
  class of the standard library no lib IR declares (`WeakMap`,
  `WeakRef`, `TypeError`), a utility type, and a name read by itself
  whatever declares it (`String`, `Object`, `Awaited`, `ThisType`).

Every reference lowers as it does with no such block written, wherever
the block is: in the same file, after its uses, in a `declare global`
of a module, in another file. So does what extends it: `interface Failed
extends Error` extends the lib's `Error`. The block declares nothing.

```ts
interface Promise<T> { tap(f: (value: T) => void): Promise<T>; }
interface Map<K, V> { shuffle(): void; }
declare function load(): Promise<Config>;
declare function all(): Map<string, Config>;
```

```
load(): future<Config>;
all(): Map<Str, Config> throws;
```

**What the block adds is left out**, with one warning for the interface
that names each member: the IR states no member of a declaration
another IR has ([IR.md §5](IR.md#lib-irs)), so `tap` and `shuffle` have no
binding. A block with no member (`interface Disposable {}`, as a
declaration file written for an older lib has it) adds nothing and
warns of nothing. A type computed from the interface (`keyof Error`,
`Error["code"]`, `Partial<Error>`) is still computed from the members
the input writes, which are all the producer has of it.

A declaration that is the type itself isn't added to anything, and
shadows the lib's for the input, as before:

* one of a namespace or of a module (`declare module "m" { interface
  Promise<T> { … } }`), which is that scope's own;
* one with a JS value of its own, which TypeScript rejects beside its
  lib, so the input is the environment for it: a `declare class`, an
  interface with a construct signature, an interface and the `declare
  var` that constructs it (workers-types' `EventTarget`);
* one of the web platform's (`Event`, `ReadableStream`) where no
  `--with` lib declares it: an environment's to declare, and the input
  is the only one;
* any declaration of an input read beside no lib at all, which is its
  own environment, and a root of a lib (`--lib-name`).

A name the parse reads by itself is the exception to shadowing: `class
Array<T>` declares a class no `Array<X>` names, since that is `arr<X>`
whatever declares `Array`.

### A class's parents

A JS object has one prototype chain, and an interface is no object: a
WebIDL mixin's members are installed on the prototype of each class that
includes it. TypeScript writes both as `extends`, and a class of the IR
tells them apart ([IR.md §4](IR.md#classes-and-interfaces)): it extends
the one class, and implements the interfaces, whose members it is given
as its own.

```ts
interface Clickable { click(): void; onclick: (() => void) | null; }
interface Labelled<T> { label: T; relabel(label: T): this; }
declare class Widget { readonly id: string; }

interface Button extends Widget, Clickable, Labelled<string> {}
declare var Button: { prototype: Button; new (id: string): Button };
```

```
class Button extends Widget implements Clickable, Labelled<Str> {
  new(id: str) throws;
  click() throws;
  get onclick(): fn()!;
  set onclick(value: fn()!);
  get label(): str;
  set label(value: str);
  relabel(label: str): Button throws;
}
```

* **A parent is what the IR declares it as**: a class is a `class`, a
  constructor `var` with its interface, or a `with` lib's class, and
  an interface an `interface`, a lib's, or a class of a module that no
  export reaches, which has no JS value
  ([Module declarations](#module-declarations-and-namespaces)). An alias is what it
  names, at its arguments: with `type Listed<T> = Labelled<T[]>`, a
  class over `Listed<number>` implements `Labelled<Arr<f64>>`.
* **The class it extends is the first parent that is a class**, wherever
  TypeScript lists it. `interface Toggle extends Clickable, Widget` is
  `class Toggle extends Widget implements Clickable`. A class
  declaration's own `extends` comes before the parents of an interface
  merged into it.
  * With no class among them, it extends **the first class an interface
    of its extends**: an interface that extends a class is implemented
    by that class's subclasses. With `interface ErrLike extends Error`,
    `declare const CodeErr: { new (): ErrLike }` is `class CodeErr
    extends Error implements ErrLike`.
  * With no class there either it extends nothing: `interface Surface
    extends Clickable, Labelled<string>` is `class Surface implements
    Clickable, Labelled<Str>`. So is a class declaration whose parent
    the input declares as an interface alone, `declare class Response
    extends Body` over `interface Body`, and a constructor `var` whose
    instance is one ([below](#var-x--new-t--patterns)).
  * A second class is left out, with a warning: a class has one
    prototype chain. The class it extends named again, by an interface
    merged into a class declaration (`declare class A extends Base {}`
    beside `interface A extends Base, Mix {}`), is that one class. `interface FontFaceSet extends EventTarget,
    Set<FontFace>` is `class FontFaceSet extends EventTarget`. A class
    that an interface of a class with its own class extends is no
    parent of it: its members are copied as the interface's are, so
    `interface Cross extends Other, Mixed` over `interface Mixed
    extends Widget` is `class Cross extends Other implements Mixed`
    with `Widget`'s members, by the shape TypeScript gives it and not
    by its prototype chain.
* **The members of each interface it implements are its own**, after
  those it declares, in the order implemented: the interface's, then
  those of each parent the interface extends, a class's included.
  Each is read in the interface's scope and written where the class is,
  so a type it names is a path from the class (`a.Item`), TypeScript's
  `this` is the class, and a union of its own is the class's enum
  ([Declared and named](#declared-and-named)), declared once per class
  that has the copy.
  * **A property is one declaration's**, as [a utility's](#type-level-evaluation)
    is: the class's own where it declares it, else the first interface
    to name it, with every overload that interface gives the name and
    none of a later one's. `interface Link extends Clickable,
    Hoverable { describe(): string }` has its own `describe` whichever
    of them declares one, and `Clickable`'s `on` overloads without
    `Hoverable`'s. A read and a write are each one declaration's, so
    `get split()` of one interface and `set split(value)` of another
    are both the class's, and so are the element accesses of an index
    signature by number and one by string. Members keyed by a symbol
    come after the named ones, whichever interface declares them.
  * **An interface's type parameters are the arguments it is
    implemented at**: `Labelled<string>`'s `label: T` is `get label():
    str;`, and a default stands for an argument left out. A member's
    own type parameter keeps apart from a name those arguments are
    written with: `map<U>(f: (value: T) => U): U` of `Mapper<T>` is
    `map<U2>(f: fn(U) -> U2): U2` on `class Box<U> implements
    Mapper<U>`. Its bound and its default are at the arguments too:
    `pick<U extends T>(u: U): U` is `pick<U: Item>(u: U): U` on a class
    over `Mapper<Item>`, and `or<V = T>(): V` is `or<V = Item>(): V`.
    An argument that bounds no type parameter, a string or an array,
    leaves the copy's unbounded, with a warning that names the class.
  * **A declaration a copy names is the one its interface names.** A
    type parameter of the class is in scope where the copy is written
    and not where it is read, so a declaration of its name is named
    from the root, past it: `item(): Item` of `HasItem` is `item():
    .Item` on `class Queue<Item> implements HasItem`, where `Item`
    alone is the parameter. So for the name a copy's own parameter is
    renamed to (`.U2` beside `map<U2>`), and for a class made up for a
    name the input doesn't declare.
  * **What the class it extends has is not copied again.** The members
    of an interface that class implements, or extends through an
    interface, are the class's by its prototype chain: with `Button`
    above, `interface IconButton extends Button, Clickable, Hoverable`
    is `class IconButton extends Button implements Clickable, Hoverable`
    with `Hoverable`'s members alone. Nor is a property that a class it
    extends declares itself, where the input declares that class:
    the class's own stands, as it does on the prototype chain. A class
    that class left out gives nothing.
  * **What is stated of a member holds on each copy**: its
    [`@throws`](#throws-jsdoc), its [`@tw-abi`](#tw-abi-jsdoc) width,
    and what an [`--annotate`](#--annotate-side-files) file or an
    [`--attr`](#--attr-annotations) states of the interface's member.
    A copy has no name of its own to annotate: `--attr
    Button.click=…` names no member, and `Clickable.click` holds on
    `Button`'s too.
  * **A copy has its member's [features](#features) and those of the
    interface that declares it**, which cover the interface's members
    and no class's: `click` of `/** @tw-feature input */ interface
    Clickable` is `@feature("input") click()` on `Button`. A
    [`@deprecated`](#deprecation) member's copy is deprecated, and
    one of a deprecated interface is not, as the interface's own
    members aren't.
* **A class implements an interface whose every member it has a
  declaration of**, but an [optional](#optional-methods) one, which is
  what the IR's validator holds it to. An interface with a member it
  lacks is left out, with a warning naming the member, and the copies
  it could be given stay:
  * a `with` lib's interface, whose members are in the lib's IR and
    aren't copied, unless the class declares them itself. `interface
    Bag extends Iterable<string> { [Symbol.iterator](): … }` implements
    `Iterable<Str>`, and one without the method doesn't. An iterator
    that declares `next()` implements `Iterator<T>`, whose `return` and
    `throw` are optional. So for an interface of the input that extends
    a lib's;
  * an interface with a member that has no value at the arguments it
    is implemented at, as `readonly last: T` of `Signal<T>` at
    `Signal<void>`.
* TypeScript's `implements` clause is not read: `declare class Impl
  implements Clickable { click(): void }` is `class Impl` with the
  members it declares. Only `extends`, of the class and of an interface
  merged into it, names a parent.
* An interface keeps the parents it extends, as does a class of a
  module that no export reaches, and a provided class (`--provides`)
  its first alone.

### An interface told from what it extends

Every value of an interface is one of each class and interface it
extends, so in a union with one of them that one's test would take them
all: `instanceof` for a class, and any object for an interface with no
`instance`. `R2ObjectBody` is read beside the `R2Object` it extends:

```ts
interface R2Object {
  readonly key: string;
}
interface R2ObjectBody extends R2Object {
  get body(): ReadableStream;
  get bodyUsed(): boolean;
  text(): Promise<string>;
}
declare abstract class R2Bucket {
  get(key: string): Promise<R2ObjectBody | R2Object | null>;
}
```

The interface is told from what it extends by what it adds: its
`instance` ([IR.md §4](IR.md#instance)) tests for each required property
it declares that nothing it extends does, and its arm is listed ahead of
the other's. An object of another class may have those properties too,
as a `Response` has a `body` and a `bodyUsed`, so in
`R2ObjectBody | Response` the `Response` arm is listed first, as is an
array's, a function's, a promise's and a buffer's.

```
interface R2Object {
  get key(): str;
}
@js(instance = [body, bodyUsed])
interface R2ObjectBody extends R2Object {
  get body(): ReadableStream;
  get bodyUsed(): bool;
  text(): future<str>;
}
enum R2BucketGetResult { R2ObjectBody(R2ObjectBody); R2Object(R2Object); }
```

* A property counts when it is required, a property or a getter that
  isn't optional and whose type holds neither `null` nor `undefined`, and
  is named by an identifier. The type is read through its aliases
  (`type Etag = string | undefined`), and `any`, `unknown` and a type
  parameter may hold either, so a property of one isn't required. Nor
  is one of a type that isn't evaluated and reads as `any`: a
  conditional type, a `typeof` query. A
  method doesn't count, nor does a property a
  class or interface above it declares, in the input, a `with` lib or the
  standard library, as the values of that one have it too.
* Up to four are tested, in the order declared.
* What it extends is a class or an interface, of the input, a `with` lib
  or the standard library, and the test is the same over either. A class
  is never named by it: over `declare class R2Object` the interface is
  `[body, bodyUsed]` too, listed ahead of the class, whose `instanceof`
  reads the rest. An interface that extends nothing has no such test.
* An interface it extends that has an `instance` is named: with
  `interface Shape`, `interface Cube extends Shape` adding `volume` is
  `[volume]`, and `interface Box extends Cube` adding `lid` is
  `Cube[lid]`. Over `interface Fail { kind: "fail" }`,
  `interface Fatal extends Fail { code: number }` is `Fail[code]`. It
  is the first such interface in `extends`, wherever a class is written
  there: `interface Fatal extends Base, Fail`, over a class `Base`, is
  `Fail[code]` too, and `Fail` where it adds nothing.
* An interface with a required property of a literal type is tested by
  that instead, as an instance of the class it extends
  ([IR.md §4](IR.md#instance)).
* One that adds no required property has no `instance` of its own: it
  is tested as the interface it extends that has one (`instance = Box`),
  or else as any object. Read beside what it extends it can't be told
  from it, which [is warned of](#ir-lowering-warnings).
* The test is the interface's wherever a value is checked for being one
  ([IR.md §4](IR.md#instance)), not in a union alone: a result typed
  `R2ObjectBody` is one with a `body` and a `bodyUsed`.

### An arm told from a later one

Two interfaces of a union may share a discriminator's literal, and the
one with fewer is listed first, as the narrower test: it then takes
each value of the other that has a literal of its own. `InputMessage`
and `EasyMessage` share two roles, and differ in what `content` holds:

```ts
interface InputMessage {
  role: "user" | "system";
  content: InputPart[];
  status?: string;
}
interface EasyMessage {
  role: "user" | "system" | "assistant";
  content: string | InputPart[];
}
declare function next(): InputMessage | EasyMessage;
```

By `role` alone `{ role: "user", content: "hi" }` is an `InputMessage`,
which it isn't. The earlier arm is told from the later one by the kind
of value a property holds, in a test of the arm's own
([IR.md §8](IR.md#8-enums)), which is its interface's test with the
property added:

```
@js(instance = [role = "user"] | [role = "system"])
interface InputMessage {
  get role(): InputMessageRole;
  get content(): arr<InputPart>;
  get status(): str?;
}
@js(instance = [role = "user"] | [role = "system"] | [role = "assistant"])
interface EasyMessage {
  get role(): EasyMessageRole;
  get content(): EasyMessageContent;
}
enum NextResult {
  @js(instance = InputMessage[content: arr]) InputMessage(InputMessage);
  EasyMessage(EasyMessage);
}
```

A message whose `content` is an array is read as `InputMessage`, and
one whose `content` is a string as `EasyMessage`, whatever its role.

* An arm is given a test where its own takes whole an alternative of a
  later arm's test, each of which [is otherwise warned
  of](#ir-lowering-warnings): here `[role = "user"]` and
  `[role = "system"]` of `EasyMessage`. The arm holds a class or an
  interface, named or through an alias, and the later arm holds one too.
* For each such alternative the arm asks one property to be of a kind:
  the first, as the arm's class or interface declares them and then as
  each one it extends does, that the arm requires to be of one kind and
  the later arm doesn't hold to that kind. A property the alternative
  asks to be of that kind already, by a literal of it, isn't one. A
  property is what a getter reads, and so is that of an [accessor that
  is no field](#a-setters-union), by its `@js(getter)` method: `get p():
  string` beside `set p(v: string | number)` is a string, on either
  arm.
* The arm requires a property to be of one kind when the property is
  required, as [above](#an-interface-told-from-what-it-extends), and
  each value its type holds is of the same one of five kinds: a string
  (`str`), a number (`f64`), a boolean (`bool`), a bigint (`bigint`),
  or an array or a tuple (`arr`). A literal is of its kind, and a union
  or an enum of one kind's values is of that kind: `"a" | "b"` is a
  string. An enum with a `@fallback` that holds nothing, which a
  `with` lib may declare, is of any. `string | string[]` is of two, and an object, a function, a
  class, a buffer, a typed array and a promise are of none: a property
  of a class type is never asked for, as a class may have no value at
  runtime to test by ([IR.md §8](IR.md#8-enums)). A property tagged
  `i64` or `u64` is of none either, as a number is taken for it too,
  nor is one of an enum whose values are that wide
  (`enum Limit: i64`).
* The later arm holds a property to a kind when it declares the
  property, on itself or on what it extends, and each value its type
  holds is of that kind: it may then be neither absent nor `null`. A
  property of a type parameter's type is held to whatever kind is asked,
  as each use of the type decides what it is, and an `i64` or a `u64`,
  or an enum of one, is held to a number and to a bigint, being read
  from either. A property of a class's or an interface's type is held
  to an array, which its value may be, as a test takes the two
  ([IR.md §4](IR.md#instance)): `interface StringList extends
  Array<string>` is an interface like any other in the IR, so
  `content: string[]` isn't told from `content: Blob`. A property the later arm
  doesn't declare, an optional one, and one of `any` aren't held to a
  kind: `content` of `EasyMessage` holds a string too.
* The arm is told from every alternative it takes or from none, by one
  property each, written once in the order the arm's type declares
  them. Where one alternative has no such property the arm has no test,
  and each alternative is warned of. An arm that shares its test with
  another arm, which is warned of too, is given none.
* An arm told from what it took leaves those values to the next arm,
  which may take them whole in turn and is then told from them the same
  way, each arm once in the order tested.
* The test is the enum's arm's alone. It follows from the enum's arms
  and their declarations, so it is the same wherever the union is
  written, as a result or a parameter, and for the arms in any written
  order, and it moves no arm: the arms are listed as they are without
  it. The interface's own test is unchanged, as is every other enum
  that holds it.
* An arm with a test of its own keeps it, as an error's arm does. An
  arm of an enum the enum extends is that enum's, and an arm of a
  union alias named in the union is given its test in the alias's enum,
  by that enum's arms alone. A nullable union is told as its arms
  are. Declarations of a namespace, a module and a `with` lib are read
  as any other.
* The arms of a union alias named in a union aren't compared with the
  union's own arms, either way: the alias is one arm of the union's
  enum, tested by its own arms in its place
  ([IR.md §8](IR.md#8-enums)). Over `type AC = A | C`, `X | AC` is
  `enum { X(X); AC(AC); }`, and an `X` that takes whole an alternative
  of `A` or of `C` is given no test for it, whatever kinds their
  properties are of, nor is that alternative
  [warned of](#ir-lowering-warnings): each value of `A` or `C` it
  describes reads as `X`. Written out, `X | A | C` tells `X` from both
  or warns of each.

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

```
interface Handlers {
  @js(object)
  new();
  get chunk(): (fn(Chunk) -> future<unit>?)?;
  set chunk(value: fn(Chunk) -> future<unit>?);
  get end(): fn()?;
  set end(value: fn());
  get label(): str?;
  set label(value: str);
}
```

An inline object type reads the same way (`{ write?(chunk: string): void }`
is a dictionary). The methods stay methods to call, each under
`@js(optional)` ([IR.md §6](IR.md#6-members-and-keys)), which a class
that implements the interface needn't declare
([A class's parents](#a-classs-parents)): `alarm?(): void` is
`@js(optional) alarm() throws;`. An export states none, as the language
provides what it declares:

* beside a required method, a construct signature, or under a parent
  with either: the interface is an object to call through, whose method
  needs its receiver (`interface DurableObject { fetch(…): …; alarm?(): … }`
  keeps `alarm()`);
* on a class;
* where one is generic or overloaded, which a function type can't spell;
  the interface then stays class-like as a whole.

### Call signatures

WebIDL declares a callback as a function, and TypeScript writes one as
an interface whose only member is a call signature. An interface that
declares one call signature and nothing else is the function type that
signature writes, so it lowers as the [alias](#type-aliases) of it,
generic as the interface is:

```ts
interface FrameRequestCallback {
  (time: DOMHighResTimeStamp): void;
}
interface TransformerTransformCallback<I, O> {
  (chunk: I, controller: TransformStreamDefaultController<O>): void | PromiseLike<void>;
}
interface Window {
  requestAnimationFrame(callback: FrameRequestCallback): number;
}
```

```
interface Window {
  requestAnimationFrame(callback: FrameRequestCallback): f64 throws;
}

type FrameRequestCallback = fn(f64);

type TransformerTransformCallback<I, O> = fn(I, TransformStreamDefaultController<O>) -> future<unit>?;
```

A use of it reads as a use of `type FrameRequestCallback = (time:
DOMHighResTimeStamp) => void` does, as a parameter, a property or the
arm of a union. The signature reads as that function type does, so a
`this` parameter is no argument (`(this: Window, ev: Event): any` is
`fn(Event) -> Any`) and a result left off is `any`. Its JSDoc is the
alias's where the interface has none of its own, and a `@throws` on it
is dropped with a warning.

An object type literal that is one call signature, `{ (time: number):
void }`, is the same function type wherever it is written, so a `var`
typed by one is a function: `declare var debug: { (message: string):
void }` is `debug(message: str) throws;`. Beside an interface of the
var's name, the order the two are declared in says which they are, as
it did before a call signature was read:

```ts
interface Before { a: string }
declare var Before: { (x: number): Before };

declare var After: { (x: number): After };
interface After { a: string }
```

```
interface Before {
  @js(object = { a = a })
  new(a: str);
  get a(): str;
  set a(value: str);
}

@js(name = "Before")
before(x: f64): Before throws;

class After {
  get a(): str;
  set a(value: str);
}
```

The interface declared first is the type and the var a function that
returns it. Declared after the var, it merges with it into a class
whose static side the literal is, and a call signature there is dropped
with "Call signatures on a class static side are not supported".

That is said of the whole interface, once its declarations have merged,
in one file or several. A signature declared again is one signature
where the two are identical, whatever their parameters are named. A
call signature beside anything else is dropped with a warning, and the
interface stays the interface of what else it declares:

* beside another member, a construct signature or a second call
  signature (overloads, which one function type can't spell), declared
  in the same block or in another. As for any interface declared in
  blocks, the first says how the whole is classified: `interface F {
  (x: number): void }` before `interface F { label: string }` has no
  object constructor, and after it has `new(label: str)`;
* on an interface that `extends` another;
* inherited from a function type. An interface that extends one, an
  interface of one call signature or an alias written as a function
  type, has that call signature beside what else it is, so the parent is
  dropped with the warning: `interface Ext extends FrameRequestCallback
  { tag: string }` is the dictionary of `tag`, and with no member of its
  own the empty interface. An intersection with an interface of one call
  signature is hoisted as the interface extending it
  ([Intersections](#intersections)), and reads the same way: `type
  Tagged = FrameRequestCallback & { tag: string }` is the dictionary of
  `tag`. With an alias written as a function type it isn't hoisted, and
  [reads as the function type alone](#intersections-take-their-most-specific-member);
* with type parameters of its own (`<T>(x: T): T`), which an alias of a
  function type has nowhere to declare;
* reaching its own interface, in its own types or through the aliases
  they name: `interface Visitor { (node: string, children: Visitor[]):
  void }`, or `interface Ping { (pong: Pong): void }` beside `interface
  Pong { (ping: Ping): void }`. A class or another interface between
  ends the cycle, being a type of its own, unless an indexed access
  reads a member of it: `interface Handler { (next: Ctx["next"]): void
  }` reaches itself where `Ctx` has `next: Handler`. The check is of
  what is written, so it also skips what an inline object type, a union
  alias or a `keyof` would have kept apart. A recursive alias of a function type is
  valid IR ([IR.md §3](IR.md#type-aliases)), and it is what `type Next =
  (next: Next) => void` lowers to, but the Rust generator has no spelling
  for one yet: a Rust type alias can't name itself, so that alias
  generates Rust that doesn't compile. An interface isn't made one until
  it does;
* on an interface that a class, or the class of a
  [constructor `var`](#var-x--new-t--patterns), takes as its instance
  side, and on a static side, with a construct signature beside it or
  without.

### Index signatures

An index signature is element access
([IR.md §6](IR.md#member-forms)): an `at` that reads `o[k]` and, unless
it is `readonly`, a `setAt` that writes `o[k] = v`. A `string` key is
`key: str` and a `number` key `i: u32`; a signature keyed by neither is
[not lowered](#ir-lowering-warnings). A key the object doesn't hold
reads as `undefined`, so the read is nullable whatever the signature
states, and the write takes the signature's type. Neither `throws`,
which no declaration states of one.

```ts
interface ItemList {
  readonly [i: number]: Item;
}
declare class Registry {
  static [key: string]: number;
  [key: string]: Item;
  [i: number]: Item;
}
```

```
interface ItemList {
  @js(index)
  at(i: u32): Item?;
}
class Registry {
  @js(index)
  static at(key: str): f64?;
  @js(index)
  static setAt(key: str, value: f64);
  @js(index)
  at(key: str): Item?;
  @js(index)
  setAt(key: str, value: Item);
  @js(index)
  at(i: u32): Item?;
  @js(index)
  setAt(i: u32, value: Item);
}
```

* A `static` signature is of the class's own properties, and its access
  `static`.
* Signatures of both keys are the overloads of one `at` and one `setAt`.
* A method named `at` or `setAt` is another overload of the name. One
  whose parameters are the access's would share its key, so the access
  is named apart, `atIndex` or `setAtIndex` (numbered where that is
  taken), whichever is declared first: the method keeps the name it
  calls. The access by the other key takes the name with it, so the two
  stay the overloads of one.

  ```ts
  interface Lookup {
    [key: string]: any;
    at(key: string): number;
  }
  ```

  ```
  interface Lookup {
    @js(index)
    atIndex(key: str): Any?;
    @js(index)
    setAt(key: str, value: Any);
    at(key: str): f64 throws;
  }
  ```

## Anonymous interface synthesis

An inline `{ … }` type — or a union or intersection built from `{ … }`
types and named references — that appears in a position where a named
interface would do is promoted to a named interface, so consumers
get a typed dictionary rather than an opaque `Object`. Three positions
name it for its declaration, and merge a union or an intersection of
literals into one interface; in [any other](#hoisting-scope) each
literal hoists on its own:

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

is treated as if the user had written `interface SendEmailBuilder` with
those members, and `send(builder: SendEmailBuilder)`.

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
members bind them: those a literal nested in one of its properties
mentions (`nested(): { data: { value: T } }` is `CursorNestedReturn<T>`
with `data: CursorNestedReturnData<T>`), and those of the named parts
of an intersection, which the interface extends (`o: Options<T> & {
extra: string }` is `interface CursorO<T> extends Options<T>`).
A free function's literals are named for the function: `declare function
free(o: { x: number }): { y: string }` is `free(o: FreeO): FreeReturn`.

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
  appears, a [union](#unions) like any other.
* **Read-only**: writable iff writable in every branch where it
  appears. A `readonly` declaration in any branch downgrades the
  merged property to read-only.
* **Methods of the same name**: every branch's signature survives as
  an [overload](#overloads-and-parameters).
* **Index signatures**: dedup by structural equality; the first one
  wins on conflict.

The synthesized type lands in one of two kinds depending on whether a
discriminator is detected (see [Discriminated unions](#discriminated-unions)):

* **An interface like any other** when no shared literal-typed required
  field exists: [classified](#classes-and-interfaces) as a written one is, a
  property typed `from: string | EmailAddress` a setter and a
  constructor parameter of its enum.
* **A discriminated union** when at least one shared literal-typed
  required field exists, with the constructor per branch described in
  the next section.

### Intersections

`A & B & { … }` is exactly what the user would have written as
`interface X extends A, B { … }`, so that is what it becomes: every
named reference in the intersection is an `extends` parent and every
inline literal contributes own members. The result is an interface
like any other, whose object constructor takes every part's required
fields. This is what makes the common required-field refinement
produce a usable type:

```ts
interface R2Bucket {
  get(key: string, options: R2GetOptions & { onlyIf: R2Conditional | Headers }): …;
  get(key: string, options?: R2GetOptions): …;
}
type D1Result<T = unknown> = D1Response & { results: T[] };
```

```
interface R2BucketOptions extends R2GetOptions {
  @js(object = { onlyIf = onlyIf })
  new(onlyIf: R2Conditional);
  @js(object = { onlyIf = onlyIf })
  new(onlyIf: Headers);
  get onlyIf(): R2BucketOptionsOnlyIf;
  set onlyIf(value: R2Conditional);
  set onlyIf(value: Headers);
}
interface D1Result<T = Any> extends D1Response {
  @js(object = { ok = ok, results = results })
  new(ok: bool, results: arr<T>);
  get results(): arr<T>;
  set results(value: arr<T>);
}
enum R2BucketOptionsOnlyIf { R2Conditional(R2Conditional); Headers(Headers); }
```

Several literals in one intersection are merged with the **meet** of
the union rules above (a value is every branch at once): a property is
required if any branch requires it, writable if any branch allows
writing, and a property typed differently across branches carries the
intersection of those types, which reads as one of them (see
[Intersections take their most specific member](#intersections-take-their-most-specific-member)).

A parenthesised union of literals as a part — `R2Objects`' `& ({
truncated: true; cursor: string } | { truncated: false })` — merges
like a [union of inline literals](#union-of-inline-literals): `cursor`
becomes optional. Members declared alongside win over the union's
narrowing, so `truncated` keeps the explicit `boolean`.

Every parent must be something an interface could `extends`. A type
parameter (`T & { id: string }`) or an alias to a non-object type (`type
Id = string`) leaves the intersection unhoisted, to be read as one
member. Aliases to other names are followed (`type Id2 = Id`), and so
are the parents of an intersection alias, so `Id & { … }` as a parent
refuses too. A generic alias as a part (`type Same<T> = T`, `type Of<T>
= Provider<T>`) is instantiated at its arguments, and the instance's
members are the interface's own, with no parent: with `interface
Provider<T> { p: T }`, `type V = Of<string> & { y: string }` is an
interface of `p: str` and `y: str`. Imported names and names the input doesn't
declare have no local binding and are allowed through. A part that only
narrows in TS (a conditional or indexed-access type, or a union other
than of literals, see below; parenthesised or not) has no structural
reading and is dropped with a warning, and `object` / `unknown` add
nothing, so `(T extends X ? … : unknown) & { fetch(): … }` is still an
interface with `fetch`. An alias of such a union as a part is a parent
the interface is lowered without, with a warning, as nothing extends a
union.

In parameter position an intersection of named types alone
(`refine(value: Derived & Base)`) is not hoisted: a fresh subtype would
force callers to cast a value they already hold, and the bound names
the member the value is (`Derived`). An alias supplies a name of its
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

A name already in scope (a declared type or another synthesized one)
takes the member's name as well: `send2` and `send3` of `SendEmail`,
both taking `(options: { … })`, produce `SendEmailOptions` and
`SendEmailSend3Options`, and `Foo.m(options: { … })` beside a declared
`FooOptions` produces `FooMOptions`.

### Hoisting scope

An inline literal is hoisted wherever it is written, not only in the
three positions above: as a property's type, an array's element, a type
argument, or an arm of a union. A property's is named
`<Owner><Property>`, recursively (`nested: { inner: { deep: string } }`
on `I` is `INested` over `INestedInner`), an array's the same (`arr: { z:
number }[]` on `Nested` holds `NestedArr`), each arm of a property's
union by its first property too (`u: { a: 1 } | { b: 2 } | string` is
`enum NestedU { NestedUA(NestedUA); NestedUB(NestedUB); Str(str); }`), and
one a type argument holds by
[the words of the reference](#type-level-evaluation) (`Record<string, {
z: number }>` holds a `RecordStringZNumber`).

## Discriminated unions

A type alias `type Foo = A | B | …` whose branches share at least one
**required, literal-typed** property is a discriminated union: its
interface has a named constructor per branch
([IR.md §7](IR.md#object-constructors)).

A property qualifies as a discriminator when, in **every** branch, it
is present, required (no `?:` marker), and typed as a string, number,
or boolean literal. TypeScript's narrowing accepts all three; the
rule matches.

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

```
interface ReadableStreamReadResult<R = Any> {
  @js(object = { done = false, value = value })
  new false(value: R);
  @js(object = { done = true })
  new true();
  …
}
interface Status {
  @js(object = { code = 200, body = body })
  new "200"(body: str);
  @js(object = { code = 404, reason = reason })
  new "404"(reason: str);
  …
}
```

Each constructor is named for its branch's literal (`new inline(…)`,
`new attachment(…)`), fills the discriminant as a constant and takes
the fields its own branch requires. The getters and setters are those of the
[merged shape](#union-of-inline-literals).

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
variable's type the constructor and statics, and the symbol is a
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

```
namespace R {
  class Q {
    new() throws;
    q() throws;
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
is not declared as a type of its own. Declaration order does not matter.
If something else refers to `URIErrorConstructor` by name it reads as
`Any` with an unresolved-type diagnostic, like any undeclared type.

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

is the class `N.Foo` with `new`, a static `create` and `go`. A module's
constructor variable with no interface of its own is a class of its own
(see below), taking its constructor and statics the same way. A global
or namespace variable with no interface of its name is a value of the
constructor interface's type, which stays an interface. One whose type
is an inline object of numeric literals alone is
[a namespace of constants](#an-object-of-constants).

A variable typed by an inline object literal is a class even without a
same-named interface when the literal has constructor shape (a `new`
signature or a `prototype` member). The construct signature's return
type then describes the instance: an inline literal supplies the
instance members, and a named type is the parent, [extended or
implemented](#a-classs-parents) as any other:

```ts
declare const WebSocketPair: { new (): { 0: WebSocket; 1: WebSocket } };
declare const TcpSocket: { new (address: string): Socket };
```

```
class WebSocketPair {
  new() throws;
  get "0"(): WebSocket;
  set "0"(value: WebSocket);
  …
}
class TcpSocket implements Socket {
  new(address: str) throws;
  get readable(): bool;
}
```

A same-named interface in another file replaces that instance, as it
does within one file.

A construct signature on any other object type (`interface Factory {
new (): Widget }`, or an inline `{ new (): T }` parameter type) is the
type of a constructor *value*, not a constructor of that type. It is
dropped with a warning rather than made a constructor of the wrong
class.

A construct signature may declare its own parameters — `new <T>(initial:
T): MyClass<T>` — which bind the class parameter of the same name, so
the constructor is `new(initial: T) throws;` in `class MyClass<T>`. A
parameter of another name binds the class parameter the return type
passes it as: with `interface Renamed<T>`, `new <U>(data: U):
Renamed<U>` is `new(data: T) throws;`. The interface's type parameters
and body scope carry over to the merged class.

A constructor variable with no instance interface is a class without
parameters, so there is none to bind. The signature's parameter reads as
its default, else the class or interface it is bounded by, else `Any`,
in the constructor and wherever the result names it: `declare const
Sealed: { new <T>(value: T): Slot<T> }` over `interface Slot<T> { value:
T }` is `class Sealed implements Slot<Any> { new(value: Any) throws; get
value(): Any; set value(value: Any); }`, and an inline instance's `{
value: T }` is `get value(): Any;`.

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

Recognised as a module-scoped class declaration, under the name it is
exported by ([the export map](#the-export-map)):

```
module "cloudflare:email" {
  class EmailMessage {
    new(from: str, to: str, raw: EmailMessageRaw) throws;
  }
  enum EmailMessageRaw { ReadableStream(ReadableStream); Str(str); }
  export { EmailMessage };
}
```

Upstream pairs this with a **global** `interface EmailMessage { … }`
holding the instance shape (the constructor's return type names it).
The two collapse into the one module-scoped class: the interface's
members (and `extends`) move onto the class, the interface is dropped,
and every reference to `EmailMessage` — `ForwardableEmailMessage
extends EmailMessage`, `reply(message: EmailMessage)` — resolves to the
class. A global reference is therefore a reference into
`cloudflare:email` (`"cloudflare:email".EmailMessage`), like any other
[module's declaration](#module-declarations-and-namespaces).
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
`@js(new = …)` naming the variable ([IR.md §6](IR.md#member-forms)),
whichever is declared first:

```
namespace Rpc {
  interface Stub<T> {
    @js(new = "cloudflare:workers".RpcStub)
    new(value: T) throws;
  }
}
module "cloudflare:workers" {
  type RpcStub<T> = Rpc.Stub<T>;
  export { RpcStub };
}
```

## Variables

A `var`, `let` or `const` that is no function, constructs no class
([above](#var-x--new-t--patterns)) and is no [constant](#constants) is
a value JS holds, which the IR states by its accessors
([IR.md §6](IR.md#member-forms)): a `get` that reads it, and a `set`
where JS can assign it.

```ts
declare var innerWidth: number;
declare const origin: string;
/** @throws {RangeError} when out of range */
declare var guarded: number;
declare namespace Settings {
  let depth: number;
}
declare module "counter" {
  export let count: number;
  export namespace config {
    let depth: number;
  }
}
```

```
get innerWidth(): f64;
set innerWidth(value: f64);
get origin(): str;
/// ## Errors
///
/// * `RangeError` — when out of range
get guarded(): f64 throws RangeErr;
set guarded(value: f64);

namespace Settings {
  get depth(): f64;
  set depth(value: f64);
}

enum RangeErr {
  @js(instance = RangeError) RangeError(Str);
  @fallback Error(Str);
}

module "counter" {
  get count(): f64;

  namespace config {
    get depth(): f64;
    set depth(value: f64);
  }

  export { count, config };
}
```

* A `const` has no setter.
* Neither has a module's own binding, `let` or `var`: an import of
  `count` is read-only in JS, where only the module that declares it
  assigns it. A variable of a namespace is a property of the namespace
  object, a module's too, and keeps its setter. A namespace the module
  assigns as its exports (`export = ns`) is the module itself, so its
  variables are the module's bindings and have no setter either.
* `@throws {X}` is the read's, as [a getter's](#throws-jsdoc). Untagged,
  or tagged with no type (`@throws when detached`), a read doesn't
  throw, and the tag is its doc alone.

## Constants

WebIDL's `const unsigned short ELEMENT_NODE = 1;` reaches a `.d.ts` as a
readonly property of a numeric literal type. Its value is known when the
bindings are generated, so it lowers to a constant member
([IR.md §6](IR.md#member-forms)), with no import behind it, in place of
a getter of the [enum of its literal](#unions):

```ts
declare class Shape {
  static readonly SIDES: 4;
  static readonly BELOW: -1;
  static readonly HALF: 0.5;
  static readonly MASK: 0x8000;
}
```

```
class Shape {
  static const SIDES: f64 = 4;
  static const BELOW: f64 = -1;
  static const HALF: f64 = 0.5;
  static const MASK: f64 = 32768;
}
```

A constant is a readonly, required member of a static side whose type is
one numeric literal, written in place: `static readonly` (or a `static
get` with no `set`) in a class, and a `readonly` property of the
`declare var` an interface [merges with](#var-x--new-t--patterns). Any
other literal-typed member is the getter it was, of its literal's enum:

| declaration | lowers to |
|---|---|
| `readonly dimensions: 2` on instances only, as a mixin declares it | `get dimensions(): ShapeDimensions;` |
| `static count: 3`, writable | `static get count(): ShapeCount;` and its `set` |
| `static readonly EITHER: 1 \| 2` | `static get EITHER(): ShapeEither;` |
| `static readonly MAYBE?: 4` | `static get MAYBE(): ShapeMaybe?;` |
| `static readonly LABEL: "shape"`, `static readonly CLOSED: true` | `static get LABEL(): ShapeLabel;`, `static get CLOSED(): ShapeClosed;` |
| `/** @throws {RangeError} */ static readonly LIMIT: 9`, whose read is [annotated to throw](#throws-jsdoc) | `static get LIMIT(): ShapeLimit throws RangeErr;` |
| `scale(by: 2): void` | `scale(by: ShapeBy) throws;` ([literal parameters](#literal-parameters)) |

### The instance's declaration

`lib.dom.d.ts` declares a WebIDL constant on both sides, as JS has it on
the interface object and on its prototype. An instance property of the
constant's name and value, readonly and required, declares the constant
again and is left out, with the enum only it named:

```ts
interface Node {
  readonly nodeType: number;
  readonly ELEMENT_NODE: 1;
}
declare var Node: {
  prototype: Node;
  new (): Node;
  readonly ELEMENT_NODE: 1;
};
```

```
class Node {
  new() throws;
  static const ELEMENT_NODE: f64 = 1;
  get nodeType(): f64;
}
```

* One of another value, optional or writable is no declaration of the
  constant, and stays a getter beside it: `static readonly ORDER: 1`
  with `readonly ORDER: 2` is `static const ORDER: f64 = 1;` and `get
  ORDER(): ShapeOrder;`.
* Only the declaration's own instance members fold. A constant a parent
  or a mixin declares on its instances (`WebGLRenderingContextBase`'s
  `readonly DEPTH_BUFFER_BIT: 0x00000100`) is that interface's getter.
* A property of an interface the class
  [implements](#a-classs-parents) is the class's member, which it has
  to implement it, and stays a getter beside the constant: the copy
  the class is given, with what the copy states, or its own
  declaration of the property. With `interface Mixin { readonly LEVEL:
  3 }`, `interface Context extends Mixin` over a `declare var Context`
  with `readonly LEVEL: 3` is `class Context implements Mixin` with
  `static const LEVEL: f64 = 3;` and `get LEVEL(): ContextLevel;`. The
  interface's own statics are its alone, and no class it is
  implemented by is given a constant.
* A class of a module that no export reaches has no JS value, and so no
  constant: what its instances declare stays, on the interface it is
  ([Module declarations](#module-declarations-and-namespaces)).
* The constant takes the static declaration's doc, or the instance's
  where that has none, and [states](#what-it-states) what the static
  declaration does.

### Its type

A constant is an `f64`, unless a [`@tw-abi` tag](#tw-abi-jsdoc) on the
static declaration states its scalar, in the JSDoc or from an
[`--annotate` side file](#--annotate-side-files) (whose `static` names
the static side, and which may write the member as `number`):

```ts
declare class Shape {
  /** @tw-abi u16 */
  static readonly KIND: 7;
  /** @tw-abi i64 */
  static readonly WIDE: 5000000000;
}
```

```
class Shape {
  static const KIND: u16 = 7;
  static const WIDE: i53 = 5000000000;
}
```

The scalar is one that holds the value exactly, as the IR has a
constant's be: `@tw-abi u16` on `-1` or on `0.5`, or `f32` on `0.1`, is
an error diagnostic, and the constant stays an `f64`.
[`--attr`](#--attr-annotations) names a constant by its path
(`Shape.KIND=abi(u16)`), but not one an instance declares too, where a
side file's `static` says which.

The tag states the scalar of a constant, so on a numeric literal that
lowers to none it is an error, and the literal lowers as it does
untagged:

| tagged | error |
|---|---|
| `/** @tw-abi u16 */ readonly dimensions: 2`, on instances only | `` `@tw-abi u16` on `Shape.dimensions`: `2` cannot cross as `u16` (the tag states the scalar of a constant, and this literal is none) `` |
| the instance's declaration of a constant, `interface Node { /** @tw-abi u16 */ readonly ELEMENT_NODE: 1 }`, which is left out | … on `` `Node.ELEMENT_NODE` `` |
| `/** @tw-abi u8 */ static count: 3`, writable | … on `` `Shape.count` `` |
| `/** @tw-abi u8 */ sides(): 4`, `/** @tw-abi by: u8 */ scale(by: 2): void` | … on `` `Shape.sides` ``, `` `Shape.scale.by` `` |
| a static declaration that [stays a getter](#where-the-ir-has-no-constant): `/** @tw-abi u8 */ static readonly MAYBE?: 4`, one beside another property of its name | … on `` `Shape.MAYBE` `` |
| a namespace's `const` that stays a getter, by its path: `/** @tw-abi u8 */ const Level: 2` beside `interface Level` in `namespace Outer.Inner` | … on `` `Outer.Inner.Level` `` |
| a property of an object of constants that stays a value | … on `` `Usage.READ` `` |
| each tag of a constant its declarations state as two scalars | … on `` `Shape.KIND` ``, once for `u8` and once for `u16` |

A constant declared again, of the same name and value where it is
declared, is one constant, with the first doc among its declarations,
[stating](#what-it-states) what they state together.
That is so however it is declared twice, in one input file or in two,
whichever comes first: a `const` at the top level, in two blocks of a
namespace or of a `declare module`, a property of an object of constants
whose `declare var` is written twice (the namespace has the properties
of each), a static of a `declare var` static side written twice, and a
static of a class with a `const` of the
[namespace merged with it](#a-namespace-merged-with-a-declaration). Its
scalar is the one stated among them, by one or by several, and `f64`
where none states one. Stated as two, `f64` being one as any other, it
is the one getter of its literal:

| declarations | lowers to |
|---|---|
| `/** @tw-abi u8 */ const A: 1` and, in another block of the namespace, `const A: 1` | `const A: u8 = 1;` |
| `declare const A: 1` in one file and `/** @tw-abi u8 */ declare const A: 1` in another, in either order | `const A: u8 = 1;` |
| `declare var K: { new (): K; /** @tw-abi u8 */ readonly X: 1 }` and again with `readonly X: 1` | `static const X: u8 = 1;` |
| `static readonly A: 1` and the merged namespace's `/** @tw-abi u8 */ const A: 1` | `static const A: u8 = 1;` |
| `/** @tw-abi u8 */ const A: 1` and `/** @tw-abi u16 */ const A: 1`, in one file or in two | `get A(): AOne;`, and an error of each tag |

A class's instance property is a declaration of the constant only where
the static is one: beside the getter two scalars leave, `readonly A: 1`
is the `get A(): CA;` it was.

Declared again with another value, it is no declaration of the same
constant, as TypeScript rejects a redeclaration of another type. The
first declaration is the constant, of the scalar stated for its value,
and each later one is left out with an error naming the constant by its
path and the two values, the IR still produced:

```ts
declare namespace N { const A: 1; }
declare namespace N { const A: 2; }   // error: `N.A` is declared as `1` and again as `2` (a constant has one value, and the first declared is kept)
```

```
namespace N {
  const A: f64 = 1;
}
```

It is the same on each of those paths, in one file or across two: for
`static readonly A: 1` beside the merged namespace's `const A: 2`, or
beside a second `static readonly A: 2`, the error names `` `C.A` ``. Only
two constants are held to it: beside a `var` or a `let` of its name a
constant is [the getter of its literal](#where-the-ir-has-no-constant),
and an object of constants that [stays a value](#an-object-of-constants)
is the first file's declaration of it, as any `var` that a later file
declares again is.

It is an error of where the tag is written, as any other `@tw-abi`
error is: in the input's JSDoc it is reported and the IR is still
produced, and from a side file or an `--attr` it fails the run. The
static declaration is the one to tag, so a side file for a constant
that `lib.dom.d.ts` declares on both sides writes `static`.

### What it states

A constant is deprecated and has features as the declaration it lowers
from is ([Deprecation](#deprecation), [Features](#features)): a JSDoc
`@deprecated` and a `@tw-feature`, in the input, in a
[side file](#--annotate-side-files) or as
[`--attr`](#--attr-annotations), are on the constant as they are on the
getter it would be.

```ts
declare class Shape {
  /**
   * How many sides.
   * @tw-feature geometry
   * @deprecated Use `EDGES`.
   */
  static readonly SIDES: 4;
}
/** @tw-feature filters */
declare var NodeFilter: {
  /** @deprecated */
  readonly FILTER_ACCEPT: 1;
};
```

```
class Shape {
  /// How many sides.
  @feature("geometry")
  @deprecated("Use `EDGES`.")
  static const SIDES: f64 = 4;
}
@feature("filters")
namespace NodeFilter {
  @deprecated
  const FILTER_ACCEPT: f64 = 1;
}
```

* **An object of constants** is a block of the namespace of its name,
  so the variable's tags are that namespace's, as a `declare namespace`
  block's are: beside a namespace of its name, or declared twice, the
  namespace has the features of each and is deprecated when each is.
  Folded into the statics of an `enum`, its constants keep the
  variable's features, as the values of a namespace
  [merged into its class](#a-namespace-merged-with-a-declaration) do,
  and its deprecation is no static's. A property's tags are its
  constant's.
* **The instance's declaration** of a constant is
  [left out](#the-instances-declaration), and its tags with it, as a
  tag on any declaration the IR leaves out is: only the doc's text is
  the constant's, where the static declaration has none. `/**
  @deprecated */ readonly ELEMENT_NODE: 1` on `interface Node` beside an
  untagged `readonly ELEMENT_NODE: 1` on `declare var Node` is
  `static const ELEMENT_NODE: f64 = 1;`.
* **A constant [declared again](#its-type)** is one declaration of
  several blocks: it is deprecated when each of its declarations is,
  with the first note there is, and has the features of each, a
  namespace's among them where one is a `const` of the namespace
  merged into its class.
* **`--attr`** names a constant by its path, `Shape.SIDES=feature(geometry)`
  or `VERSION=feature(meta)`, and an object of constants by its
  variable's name. As for [`abi`](#its-type), a constant that an
  instance declares too is no path's, since the path can't say which:
  a side file's `static` does. What a namespace or an object of
  constants declares has no path, as nothing a namespace declares has,
  so a constant there takes its tags from the JSDoc.

### `const` variables

A `const` whose type is one numeric literal is a constant where it is
declared: at the top level, in a namespace, in a `declare module` block
that exports it, or, in a namespace
[merged with a class or an enum](#a-namespace-merged-with-a-declaration),
among its statics. Its JSDoc states its width as a member's does; a
side file annotates no variable but with a
[`@tw-feature`](#what-it-states). A `var` or a `let` is assigned, and
stays the [variable](#variables) it is: its getter, and its setter
where JS can assign it (a module's own `export let cursor: 5` is the
getter alone). A `const` whose read is annotated `@throws {X}` stays
one too, the getter that throws.

```ts
declare namespace GPUBufferUsage {
  const MAP_READ: 1;
  /** @tw-abi u32 */
  const MAP_WRITE: 2;
  let cursor: 5;
}
declare const VERSION: 3;
```

```
namespace GPUBufferUsage {
  const MAP_READ: f64 = 1;
  const MAP_WRITE: u32 = 2;
  get cursor(): CursorFive;
  set cursor(value: CursorFive);
  enum CursorFive { 5; }
}
const VERSION: f64 = 3;
```

### An object of constants

A variable (`var`, `let` or `const`) whose type is an inline object type
of readonly, required properties of one numeric literal each, and of
nothing else, is the namespace of its name with a constant per property,
rather than a value of an interface made up for its type:

```ts
type NodeFilter = ((node: Node) => number) | { acceptNode(node: Node): number };
declare var NodeFilter: {
  readonly FILTER_ACCEPT: 1;
  readonly FILTER_REJECT: 2;
  /** @tw-abi u32 */
  readonly SHOW_ALL: 0xFFFFFFFF;
};
```

```
namespace NodeFilter {
  const FILTER_ACCEPT: f64 = 1;
  const FILTER_REJECT: f64 = 2;
  const SHOW_ALL: u32 = 4294967295;
}
enum NodeFilter { Fn(fn(Node) -> f64); Object(Object); }
```

It is lowered as a `namespace` of that name would be: beside a type of
its name, as here, with what a namespace of its name declares, and into
the statics of an `enum` of its name. An object with any other member
(a writable, optional, string or union-typed property, a method, a
property keyed by a symbol) is the value it was, as is one whose
interface merges with it, which is a class's static side, and one whose
read is annotated `@throws {X}`.

A namespace is no value, so an object that a `typeof` type query names
stays the value it was, which the query reads:

```ts
declare var Flags: { readonly A: 1 };
declare function take(flags: typeof Flags): void;
```

```
get Flags(): Flags2;
set Flags(value: Flags2);
take(flags: Any) throws;
```

A query's value isn't resolved ([it reads as `Any`](#ir-lowering-warnings)),
so the variable is matched by name, in whichever scope: a variable of a
name that a query names stays a value, whether or not it is the one the
query reads. A query names

* each segment of its path: `Flags` of `typeof Flags.A`, `Inner` of
  `typeof NS.Inner`, `Flags` of `typeof import("m").Flags`;
* a string literal written as the index of an indexed access into a
  query: `Flags` of `(typeof globalThis)["Flags"]` and of
  `(typeof import("m"))["NS"]["Flags"]`;
* what a name it names is an alias of, through any number of aliases: the
  imported name of a renamed import (`Flags` of `import { Flags as F }`,
  for `typeof F`), `default` of a default import, the local name of a
  renamed export (`Flags` of `export { Flags as Bits }`, with or without
  a `from`, and of `export default Flags`), and each segment of the path
  of an `import F = NS.Flags`.

Aliases are by name too, with no regard to the module or the scope they
are written in. Nothing else is followed: a name the query reaches
through a type is not, as by an index that is no string literal written
in place (`(typeof globalThis)[Key]`, `Pick<typeof globalThis, "Flags">`),
or through `export =` and an `import F = require("m")`. An object so
reached is a namespace of constants, and the query reads `Any`.

Every query and alias of every file counts, wherever it is written: in
a type parameter's constraint or default, a type predicate or a
conditional type, in a declaration that isn't lowered, and in the
[`--provides`](#--provides-results) file or an
[`--annotate` side file](#--annotate-side-files).

As a value the object has no constant: it is the getter it was, of the
interface made up for its type, whose properties are getters of
one-value enums. The enum-object idiom is one, as its type queries its
value:

```ts
declare const LogLevel: { readonly DEBUG: 0; readonly INFO: 1 };
type LogLevel = typeof LogLevel[keyof typeof LogLevel];
```

```
get LogLevel(): LogLevel2;
@js(instance = [DEBUG = 0, INFO = 1])
interface LogLevel2 {
  @js(object = { DEBUG = 0, INFO = 1 })
  new();
  get DEBUG(): LogLevel2Debug;
  get INFO(): LogLevel2Info;
}
enum LogLevel2Debug { 0; }
enum LogLevel2Info { 1; }
```

### Where the IR has no constant

A constant has its JS name alone and is the one property of its name
([IR.md §6](IR.md#member-forms)), so a declaration the IR would reject
as one stays the getter of its literal's enum:

* one named as a type of its container, which is
  [renamed](#ir-lowering-warnings): `declare const Mode: 1` beside
  `interface Mode` is `@js(name = "Mode") get mode(): ModeOne;`;
* one beside another property of its name that is no constant, as a
  namespace's `let A: 1` folded into a class with `static readonly A: 1`
  (another constant of the name is [the same one, or an
  error](#its-type));
* one under a name the IR escapes (`new`), and an object of constants so
  named (`Any`);
* one keyed by a symbol, which is the `@js(symbol = iterator)` getter it
  was, or left out where the symbol is no well-known one
  ([IR.md §6](IR.md#member-forms));
* one whose literal is no finite number (`1e400`, which JS reads as
  `Infinity`): the IR has no literal of it, and it fails validation as
  it did;
* a variable its `declare module` block doesn't export, which has no
  value, as before.

## Overloads and parameters

TypeScript can describe a single callable in several ways that all mean
"there are multiple shapes of arguments this accepts": explicit
overloads, optional parameters, union-typed parameters, variadics. The
IR states all four as the callable's overloads
([IR.md §7](IR.md#7-overloads-and-the-js-call-dsl)):

```ts
// Explicit overloads — one or more sibling declarations sharing a name.
function fetch(url: string): Promise<Response>;
function fetch(url: string, init: RequestInit): Promise<Response>;

// Optional parameters — `?` is an overload per prefix.
function f(a: string, b?: number, c?: boolean): void;

// Union-typed parameters — one parameter of the union's enum.
function send(body: string | ArrayBuffer): void;

// Variadic — `...args` is a rest parameter.
function log(...args: any[]): void;
```

```
fetch(url: str): future<Response>;
fetch(url: str, init: RequestInit): future<Response>;
f(a: str) throws;
f(a: str, b: f64) throws;
f(a: str, b: f64?, c: bool) throws;
send(body: SendBody) throws;
log(...args: arr<Any>) throws;

enum SendBody { Str(str); ArrayBuffer(ArrayBuffer); }
```

A rest parameter (`...args: T[]`) is the declaration's own
([IR.md §6](IR.md#member-forms)): `...args: arr<T>`, the last parameter, in
the member's key. It follows every fixed parameter, so of an overload's
prefixes it is on the full one alone. `@js(args)` spreads it only where the
call has more to say than its parameters in order, a constant among them:

```ts
function log(...data: any[]): void;
function log(data: any[]): void;
function tagged(kind: "all", ...items: string[]): string;
```

```
log(...data: arr<Any>) throws;
log(data: arr<Any>) throws;
@js(args = ("all", ...items))
tagged(...items: arr<str>): str throws;
```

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

```
parse(input: str): Object throws;
parse(input: ArrayBuffer): Object throws;
parse(input: str, reviver: fn() -> Any): Object throws;
```

Methods, static methods and constructors are the same: every merged
declaration of a class or interface contributes its overloads, whether
the declarations are interfaces, an interface and a class, or
constructor interfaces supplying a class's static side. As in
TypeScript's overload resolution, the later declaration's overloads come
first, each declaration's in its own order. An overload declared
identically twice is one overload, and when two declare the same
parameters, the later one's return type wins.

```ts
interface Stream { write(data: string): void; now(): number; }
interface Stream { write(data: number): void; write(data: string): void; now(): Date; }
```

```
interface Stream {
  write(data: f64) throws;
  write(data: str) throws;
  now(): Date throws;
}
```

### Literal parameters

A parameter that can hold only one literal, written in place or named
by an alias of it, takes [the enum of it](#unions) as any union of
literals does, and a `null` beside it its `!`. Overloads that differ in
a literal parameter alone are each kept, the enum of each literal
naming one:

```ts
get(key: string): Promise<string | null>;
get(key: string, type: "text"): Promise<string | null>;
get(key: string[], type: "json"): Promise<Map<string, any>>;
close(how?: "now"): void;
exportKey(format: "jwk", key: string): void;
exportKey(format: "raw" | "pkcs8" | "spki", key: string): void;
mode(kind: "x" | "y" | null): void;
```

```
get(key: str): future<str!>;
get(key: str, type: TypeText): future<str!>;
get(key: arr<str>, type: TypeJson): future<Map<Str, Any>>;
close() throws;
close(how: KvHow) throws;
exportKey(format: FormatJwk, key: str) throws;
exportKey(format: KvFormat, key: str) throws;
mode(kind: KvKind!) throws;

enum TypeText { @js("text") Text; }
enum TypeJson { @js("json") Json; }
enum KvHow { @js("now") Now; }
enum FormatJwk { @js("jwk") Jwk; }
enum KvFormat { @js("raw") Raw; @js("pkcs8") Pkcs8; @js("spki") Spki; }
enum KvKind { @js("x") X; @js("y") Y; }
```

The enum of one literal takes its use's name as any other does, unless
the enum of a union beside it claims that name: then, and where
literals alone of one parameter claim it, each is named for its
parameter and its literal (`FormatJwk` beside `KvFormat`, `TypeText`
beside `TypeJson`).

The methods here are those of an `interface KV`, whose name goes
before [its parameters'](#declared-and-named), as the part
[`Kv`](#synthesized-names).

A literal a dictionary argument's type fixes is still a constant, a field
the call fills on a copy of the options
([IR.md §7](IR.md#extended-call-shape)): `get(key, options?:
GetOptions<"text">)` over `interface GetOptions<Type> { type: Type }` is
`@js(name = "get", args = (key, options? { type = "text" })) getText(key:
str, options: GetOptions<Any>?)`, and a dictionary whose every field is
such a constant leaves no parameter.

## Cancellation

A callable that returns a `Promise` and takes a dictionary with an
`AbortSignal` as `signal` is cancellable
([IR.md §16](IR.md#cancellation-guest-only)): its call has a controller
of its own, which the language aborts when it drops the future. The
controller's signal is joined with the signal the call follows, through
`AbortSignal.any`, and never replaces it. What gives the call that
signal decides its shape, one of three.

**The dictionary alone gives it.** The call is passed a copy of the
dictionary whose `signal` joins the caller's with the controller's, and
an overload without the parameter a dictionary the bridge makes:

```ts
interface WaitOptions { signal?: AbortSignal; label?: string }
declare function wait(ms: number, options?: WaitOptions): Promise<string>;
```

```
@js(args = (ms, options? { signal = ctl.signal }), let options = WaitOptions.new(), let ctl = AbortController.new(), cancel = ctl.abort)
wait(ms: f64): future<str>;
@js(args = (ms, options? { signal = AbortSignal.any([options.signal, ctl.signal]) }), let ctl = AbortController.new(), cancel = ctl.abort)
wait(ms: f64, options: WaitOptions?): future<str>;
```

* The parameter is nullable, as a fill makes the object when it's absent.
* The bridge makes a dictionary that requires nothing (`@js(object)
  new()`). An overload without one that has a required property is as
  declared, with no `cancel`.

**Another parameter can carry a signal, and its class is made of the
two.** `fetch(input, init)` follows `init.signal`, else the signal of a
`Request` it is given as `input`, which a fill of `init.signal` would
replace. It is `fetch(new Request(input, init))`, so the call is passed
the object the class makes of the two, which has the signal the call
follows, and a new dictionary whose `signal` joins that object's with
the controller's:

```ts
interface JobInit { signal?: AbortSignal | null; name?: string }
declare class Job {
  constructor(input: Job | string, init?: JobInit);
  readonly signal: AbortSignal;
}
declare function run(input: Job | string, init?: JobInit): Promise<string>;
```

```
@js(args = (job, { signal = AbortSignal.any([job.signal, ctl.signal]) }), let job = Job.new(input), let ctl = AbortController.new(), cancel = ctl.abort)
run(input: RunInput): future<str>;
@js(args = (job, { signal = AbortSignal.any([job.signal, ctl.signal]) }), let job = Job.new(input, init), let ctl = AbortController.new(), cancel = ctl.abort)
run(input: RunInput, init: JobInit): future<str>;
```

* A parameter carries a signal when its type is, or includes through
  aliases and a union's arms, a class or interface with a `signal` that
  is an `AbortSignal`: `Job | string` here, and `RequestInfo | URL`
  through `type RequestInfo = Request | string`.
* The shape is for one such parameter, the one before the dictionary,
  whose class has a constructor of the two. Its first parameter is
  written as the carrier's type is, `null`, `undefined` and the type
  arguments of the input's declarations aside (`RequestInfo<CfProperties>
  | URL` for `RequestInfo | URL`). Its second is the same dictionary,
  whatever its type arguments (`RequestInit<Cf>` for
  `RequestInit<RequestInitCfProperties>`), optional or left out by
  another constructor.
* The dictionary is as declared, and not nullable: it is the
  constructor's argument, and nothing fills it.
* The object is a `let` named for its class (`job`, `request`), kept
  apart from the overload's parameters (`job2`) as `ctl` is.
* An overload that doesn't pass the two as they are is as declared: one
  that leaves the carrier out, or whose dictionary
  [the call fills](#literal-parameters).

**Another parameter carries a signal, and nothing is made of the two.**
The call is as declared, and not cancellable, since no shape joins a
signal the call may follow:

```ts
declare class Message { constructor(text: string); readonly signal: AbortSignal }
declare function send(message: Message, options?: WaitOptions): Promise<string>;
```

```
send(message: Message): future<str>;
send(message: Message, options: WaitOptions): future<str>;
```

A cancel is made of what the input declares: `AbortController`, with
its constructor, `signal` and `abort`, and `AbortSignal.any`. Without
the controller nothing is cancellable, and without `AbortSignal.any`
nothing is either, with one warning. `--no-cancel` leaves every call as
declared.

## `Iterable<T>` returns

`Iterable<T>` is the **protocol** — an object exposing
`[Symbol.iterator](): Iterator<T>`, distinct from the iterator
itself, which is the interface the lib declares (`Iterator<T>`,
`IterableIterator<T>` and their `Async` forms). Top-level occurrences in
return position are hoisted into a synthesized interface:

```ts
interface SyncKvStorage {
  list<T>(): Iterable<[string, T]>;
}
```

```
interface SyncKvStorage {
  list<T>(): SyncKvStorageList<T> throws;
}
interface SyncKvStorageList<T> {
  @js(symbol = iterator)
  iterator(): Iterator<Tuple<str, T>> throws;
}
```

The wrapper's name follows the `<Parent><Member>` convention (with dedup
on collision), mirroring anonymous-interface parameter synthesis, and
type parameters mentioned by the iteration item become the wrapper's
own. `AsyncIterable<T>` synthesizes the analogous wrapper keyed on
`[Symbol.asyncIterator]`. Nested occurrences (inside unions, arrays,
etc.) and parameters are not synthesized: they keep the reference
(`arr<Iterable<Str>>`). A declared `[Symbol.iterator]()` is the same
member ([IR.md §6](IR.md#member-forms)).

## Type parameters

A declaration's type parameters, with their bounds and defaults, are
the IR's ([IR.md §13](IR.md#13-boxes-reference-wire-types-and-generics)):
`put<T>(key: str, value: T)`, `get<T = Any>(key: str): T?`,
`pick<T: Cursor>(): T`, `class Chained<A = Str, B = A, C = F64>`. A
parameter bounded by `keyof` a map that an indexed access reads is a
[key](IR.md#keys): `addEventListener<Type in keyof EventMap>(type: Type,
handler: fn(EventMap[Type] = Event))`. A map that nothing names but
a `keyof` and an index is a [`type interface`](#reach).

### What a lookup reads as with its key erased

An indexed access by a key parameter states the type of the value it
reads where the key is erased, `M[K] = T`, from the properties it reads:

| the properties are | `T` | as in |
|---|---|---|
| one type | that type | `Sizes[K] = f64` |
| classes with a class in common, narrower than `Object` | the nearest one | `HTMLElementTagNameMap[K] = HTMLElement` |
| anything else | an enum of them | `SignalMap[K] = SignalMapKind` |
| any value among them, or none | `Any` | `Open[K] = Any` |

```ts
interface SignalMap { abort: Signal; halt: Halt; later?: Signal }
declare function on<K extends keyof SignalMap>(k: K): SignalMap[K];
```

```ts
on<K in keyof SignalMap>(k: K): SignalMap[K] = SignalMapKind? throws;

enum SignalMapKind {
  Signal(Signal);
  Halt(Halt);
}
```

* The enum is named for the map and, in PascalCase, the properties a
  chain reads, with `Kind`: `AiModelList[Name]["inputs"]` is
  `AiModelListInputsKind`. The one [union alias](#unions) in the map's
  container with exactly those arms names it in its place, an enum of
  that name with those arms is it, and a name otherwise taken is
  numbered.
* It is declared once, beside the map, and every lookup of that shape
  names it. A lib's map has one in each container that looks it up.
* Each property is read as it is erased: a nested lookup as what it
  states, a type parameter of the map as any value, and a union as its
  arms. An empty any property has is on `T`, not an arm, and `T` has
  each one a property has: over `{ a: A | null; b?: A }`, where `a` is
  an `A!` and `b` an `A?`, `T` is `A?!`.
* A generic class is no type without its arguments, which the
  properties may not share, so the class in common is the nearest that
  takes none: `Map<string, A>` and `Map<string, B>` have none, and are
  the two arms of an enum.
* An open map (`Record<string, V>`) reads its value's type, and a type
  parameter as the class that bounds it.
* Properties no enum can be declared of warn, and the lookup states
  `Any`. An enum whose arms a read can't tell apart warns as a
  [union](#unions) read does.
* A lookup is stated only where its key is one: a literal, or a `keyof`
  parameter in scope where it is written. Anywhere else it reads as
  `Any`, with a warning. That is the lookup of a generic alias whose
  key is its own parameter, which [erases](#primitive-constrained-parameters-erase)
  (`type Listener<K extends keyof M> = (e: M[K]) => void` is `fn(Any)`,
  at each use too), and an arm of a union, where a type parameter is
  any value (`M[K] | string` is an enum of `str` and `Any`).

### Primitive-constrained parameters erase

A type parameter whose constraint is a primitive — `string`, `number`,
`boolean`, `bigint`, `keyof X` (a union of property names, read as
`string`) or, on a class, a method or a function, a union of literals of
one of those — can only be instantiated with subtypes that share the primitive's ABI, so a
generic would only ever be the primitive under another name. The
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

```
interface KVNamespace {
  get(key: str): future<str!>;
  list<Metadata = Any>(): future<KVNamespaceListResult<Metadata>>;
}
interface Env {
  get TYPED(): KVNamespace;
  …
}
```

Method-level parameters follow the same rule
(`tag<Level extends "info" | "warn">(level: Level)` → `tag(level: str)`).
An interface's parameter bounded by a union of literals is kept, as a
[key](IR.md#keys) over them: `interface B<K extends "a" | "b"> { k: K }`
is `interface B<K in (AOrB, A)>`, where the bound is `enum AOrB {
@js("a") A; @js("b") B; }` and `B<"a">` is `B<A>` over
`enum A { @js("a") A; }`. A `B<"a">` written before `interface B` reads
the same: what a reference lowers to doesn't follow the order
declarations are written in. Only the order of the list does, which has
the sets after the bound in the order their first uses are written:
`B<K in (AOrB, B, A)>` where a `B<"b">` comes before any `B<"a">`.

The arguments are dropped once every input is parsed, before
[type-level evaluation](#type-level-evaluation), wherever the
reference sits: inside `keyof`, an indexed access, a mapped type or an
inline object literal too, so `Slot<"a", number>["value"]` against
`interface Slot<K extends string, V>` reads `V` as `number`, not `"a"`.
Everything downstream sees `KVNamespaceListResult<Metadata>`.

A type alias's parameters don't erase, even primitive-constrained ones:
evaluation instantiates the alias at its arguments, which reading `K` as
`string` would lose. `Flags<"x" | "y">` against `type Flags<K extends
string> = { [P in K]: boolean }` is a dictionary with `x` and `y`
(`FlagsXOrY`). An alias that evaluation leaves alone keeps its
parameters: `type Params<P extends string = any> = Record<P, string |
string[]>` is `type Params<P = Any> = Record<ParamsKind>;` over `enum
ParamsKind { Str(str); StrArray(arr<str>); }`. An
object-type alias promoted to an interface (`type Shape<K extends
string> = { key: K }`) is an interface, and erases like one.

## Doc comments

A declaration's or member's JSDoc is its `///` doc in the IR, rendered
to Markdown. Description lines stay as written; block tags become
sections, in this order after the description:

| JSDoc | Rendered |
|---|---|
| `@default "x"`, `@defaultValue "x"` | ``Defaults to `"x"`.`` |
| `@deprecated Use y.` | not in the doc: the IR's `@deprecated("Use y.")` (see [Deprecation](#deprecation)), its note's links rendered as the doc's are |
| `@param name - text` | bullet `` * `name` - text `` |
| `@returns text` | `Returns: text` |
| `@throws {T} text` | `## Errors` bullets (see [`@throws` JSDoc](#throws-jsdoc)) |
| `@example` and lines | `## Example`: a ` ```js ` block, or the example's own fences, a bare one labelled ` ```js ` |
| `@example "GB"` (on its line) | `## Example` and `` `"GB"` `` |
| `@see https://…` | `## See also` bullets, a URL as `<https://…>` |

Inline `{@link X}` (and `@linkcode`, `@linkplain`) is `` `X` ``, its
text where it has some, and a link where `X` is a URL: a JavaScript
name rarely resolves in a generator's language, so none is linked.
A fence that opens with no language, anywhere in a doc, is labelled
`js`: rustdoc would test it as Rust. `** @tag` reads as `* @tag`. Tags the producer consumes (`@tw-abi`,
`@tw-nullish`, `{@slice}`) are not rendered; any other tag stays as
written.

A property is a getter and a setter (or a getter alone, when
`readonly`), and both carry the property's doc, whichever way the
property is declared: a property, an optional method read as one, a
class accessor pair, a mapped or evaluated property, or a field of an
inline object type at any depth (`retrieval?: { /** … */ limit?:
number }`). A field of an inline object type read as a named
declaration of the same shape has that declaration's doc instead, and
one of an object type that reads as `Object` (properties beside an
index signature) has no getter to carry it.

A declaration the producer makes up says where its type is written:
an [anonymous interface](#anonymous-interface-synthesis) is ``The type
of the `options` argument of `R2Bucket.get`.``, ``What
`SqlStorageCursor.next` returns.``, or ``The type of `border` in
`BasicImageTransformations.trim`.``; a union's enum is ``The `raw`
argument of `new EmailMessage`.``, ``A value of `Log.level`.`` or
``What `FormData.get` returns.``; an evaluated set of literals is ``The
values of …``. Whatever is a result says ``What `f` returns.``, and an
argument of a constructor is one of `new Owner`, but a parameter of the
object constructor made up for a dictionary is the field it fills, as
no one wrote that constructor. Names are the JS names. An enum several
uses share says the first.

## `@throws` JSDoc

What a callable fails with is its `throws` clause, or its future's
error ([IR.md §15](IR.md#15-exceptions), [§16](IR.md#16-async)).
Untagged, a function, method or constructor is `throws`, the built-in
`err`, a future rejects with `err`, and a getter or setter doesn't
throw. A `@throws` tag names the classes, as an enum of them:

```ts
/**
 * @throws {ImagesError} if upload fails
 */
upload(file: File): Promise<ImageMetadata>;
/** @throws {TypeError | RangeError} when bar */
check(): void;
```

```
/// ## Errors
///
/// * `ImagesError` — if upload fails
upload(file: File): future<ImageMetadata, ImagesErr>;
/// ## Errors
///
/// * `TypeError | RangeError` — when bar
check() throws TypeOrRangeErr;

enum ImagesErr extends err {
  @js(instance = ImagesError) ImagesError(Str);
}
enum TypeOrRangeErr {
  @js(instance = TypeError) TypeError(Str);
  @js(instance = RangeError) RangeError(Str);
  @fallback Error(Str);
}
```

Recognised forms:

* `@throws {TypeError} when foo` — single type
* `@throws {TypeError | RangeError} when bar` — inline union
* `@throws {@link ImagesError} if foo` — `{@link X}` collapses to `X`
* `@throws {never}` — declares the callable never throws (see below)
* Multiple `@throws` lines aggregate into one effective union
* `@throws Sentence describing condition.` — pure prose, no structured
  type extracted

The original prose surfaces in the doc as an `## Errors` section.

On a callable returning a `Promise`, `@throws` names what the promise
rejects with, a synchronous throw included: a function whose result is a
promise fails by rejecting it ([IR.md §16](IR.md#16-async)). The IR is
`future<T>` without the tag, `future<T, E>` for `@throws {E}` and
`future<T, never>` for `@throws {never}`. `@tw-rejects`, which named the
rejection apart from the throw, is gone: a line of it is dropped from
the doc with a warning.

* **A getter or setter** doesn't throw, and a getter the input annotates
  `@throws {X}` does: `get consumedText(): str throws RangeErr;`. So
  does the read of a [variable](#variables) annotated so. The same tag
  from a [side file](#--annotate-side-files) or `--attr` adds its doc
  alone.
* **`@throws {never}`** is the explicit "this never throws" annotation:
  the member has no `throws` (`safeOp(x: f64): str;`, a constructor's
  `new();`), and its future never rejects (`loaded(): future<Loaded,
  never>`). A `never` return contradicts the annotation and wins:
  `valueOf(): never throws;`.
* **Mixed annotations** like `@throws {never | TypeError}` collapse to
  `@throws {TypeError}` (since `T | never` is just `T` in TS): the
  `never` arm is absorbed.
* **The doc**: `@throws {never}` lines do *not* contribute to
  the `## Errors` section. By definition there are no errors to
  document.

## `@tw-abi` JSDoc

TS `number` lowers to `f64`, which is wrong-shaped for most of the
numbers a platform API actually carries (`status: number` is a `u16`,
`port: number` a `u16`, `limit: number` a `u32`). A `@tw-abi` tag states
the scalar ([IR.md §10](IR.md#10-primitives-and-validation)):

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

```
get status(): u16;
withStatus(status: u16): u32 throws;
withStatus(status: u16, reason: str): u32 throws;
count(): future<u32>;
```

* `@tw-abi <type>` applies to the member's own type: a property (getter,
  setter and builder method alike), a property of a `declare var`'s
  static side, a variable, or a callable's return.
* `@tw-abi <param>: <type>` applies to the named parameter of a method,
  constructor or function; several tags may be stacked.
* The scalar replaces the leaf through `| null` / `| undefined` and an
  optional declaration (`u16?`), `T[]` (`arr<u8>`) and a promise
  return's `Promise<…>` (`future<u32>`, `future<u32?>`).
* Accepted scalars: `u8 u16 u32 u53 u64 i8 i16 i32 i53 i64 f16 f32
  f64`. On a `bigint` leaf only `u64`/`i64` apply. On a `number` leaf a
  `u64`/`i64` is the `u53`/`i53` a JS number holds exactly. An unknown
  scalar, an incompatible leaf, or a parameter name that does not exist
  is an error diagnostic and the tag is ignored.
* A numeric literal takes what a `number` does, where the scalar holds
  its value exactly (`u16` on `7`, not on `-1` or `0.5`, which is an
  error). It is the type of the [constant](#its-type) the literal lowers
  to, and of nothing else: where the literal is no constant (a getter, a
  setter, a parameter, a result) the tag is an error diagnostic, and the
  literal reads as it does untagged. A union of literals takes no scalar,
  as before.

Why a JSDoc tag rather than a branded alias (`type u16 = number`): the
alias form needs the upstream declaration to *use* the alias, which an
upstream file never does, so annotations would still have to be
layered on — and a tag reads as what it is, an ABI refinement,
while a `u16` alias in `.d.ts` suggests a TS-level distinction that
does not exist.

## Deprecation

A JSDoc `@deprecated` tag is `@deprecated` in the IR
([IR.md §4](IR.md#features-and-deprecation)), with the tag's text as its
note:

```ts
/**
 * A connection to a socket.
 * @deprecated Use `Channel` instead.
 */
declare class Socket {
  /** @deprecated */
  close(): void;
  /**
   * Sends text.
   * @deprecated Send bytes: text is encoded
   *   as UTF-8 either way.
   */
  send(data: string): void;
  send(data: Uint8Array): void;
  /** @deprecated It is negotiated. */
  protocol: string;
}
declare enum ReadyState { Open = 1, /** @deprecated */ Closing = 2 }
declare function connect(url: string): Socket;
```

```
/// A connection to a socket.
@deprecated("Use `Channel` instead.")
class Socket {
  @deprecated
  close() throws;
  /// Sends text.
  @deprecated("Send bytes: text is encoded as UTF-8 either way.")
  send(data: str) throws;
  send(data: Uint8Array) throws;
  @deprecated("It is negotiated.")
  get protocol(): str;
  @deprecated("It is negotiated.")
  set protocol(value: str);
}
enum ReadyState: i32 {
  Open = 1;
  @deprecated Closing = 2;
}
connect(url: str): Socket throws;
```

* **Where.** On what the tag is written on, and nothing else: a class,
  an interface, an enum, a namespace, a `declare module` block, a type
  alias, a function or a variable; a method, a constructor, a static or
  a property; an enum member, which is its arm. A deprecated class's
  members aren't deprecated, nor is a function that names it or a class
  that extends it.
* **A property**'s tag is on its getter and on its setter, and a
  writable variable's likewise, and on the
  [constant](#what-it-states) of one that lowers to it. An accessor's (`get x()`) is its own,
  and a `set x(v)` with no doc states what its getter does: `/**
  @deprecated */ get x()` beside a bare `set x(v)` deprecates both. A
  setter with a doc of its own, tagged or not, states that doc's alone.
* **An overload** is a member of its own, so the tag on one signature
  deprecates that one alone, in each of the members its optional
  parameters expand it to.
* **The note** is the tag's text, up to the next tag or the end of its
  paragraph, its lines joined by a space. A tag with no text has no
  note. Only the first `@deprecated` of a doc is read: a later one is
  dropped with its text, and adds nothing to the note. An inline tag in
  the text (`{@link Channel}`, `{@link Channel | the channel}`,
  `{@linkcode Channel}`) stays as written, as it does in a doc.
* **The doc** loses the tag and its note, and is otherwise as it was. A
  tag starts a line, as every JSDoc tag does: `@deprecated` within one
  is prose.
* **A declaration of several blocks** is deprecated when each of its
  blocks is, as a TypeScript symbol is when every declaration of it is,
  with the first note there is: the blocks of an interface, a namespace,
  an enum or a module, a class and the interface merged with it, and an
  interface and the `var` that constructs it. A class and the namespace
  of its name are two declarations in the IR, each deprecated by its own
  blocks, and a namespace [merged into its
  class](#a-namespace-merged-with-a-declaration) deprecates none of the
  statics it leaves there.
* **An evaluated type** (`Pick<T, K>`, `Partial<T>`) has each property
  with the tag of the one it reads.
* **No place.** A parameter, a type parameter and an index signature
  have no doc the producer reads, so a tag on one is left out, as it is
  with a declaration the IR leaves out: an index signature's `@js(index)`
  members are never deprecated. Nor is the doc of an inline object
  type's member read, tag and text, but in the three positions that
  [name the type for its declaration](#anonymous-interface-synthesis):
  `/** @deprecated */ a` is deprecated in `m(o: { a: string })` of a
  class or an interface, in a method's `{ a: string }` return and in
  `type T = { a: string }`, and not in a function's parameter or return,
  a property's or a variable's type, or an array's element. A
  [side file](#--annotate-side-files) states no deprecation.

## Features

A feature is a group of API a binding can be built without,
`@feature("name")` in the IR
([IR.md §4](IR.md#features-and-deprecation)). The producer infers none,
from a module's name or a name's prefix: a declaration of the source
has the features its `@tw-feature <name>` tags state, in the input, in a
[side file](#--annotate-side-files) or as
[`--attr Name=feature(name)`](#--attr-annotations), and one the producer
makes up those of [what names it](#a-declaration-the-producer-makes-up).

```ts
/** @tw-feature r2 */
interface R2Object { key: string; }

/**
 * A queued message.
 * @tw-feature queues
 */
declare class Message {
  body(): R2Object;
  /** @tw-feature retries */
  retry(delay: number): void;
}

/** @tw-feature d1 */
declare namespace D1 {
  interface Db { run(sql: string): void; }
  function open(): Db;
}
interface Env { message: Message; }
```

```
@feature("r2")
interface R2Object {
  @js(object = { key = key })
  new(key: str);
  get key(): str;
  set key(value: str);
}
/// A queued message.
@feature("queues")
class Message {
  body(): R2Object throws;
  @feature("retries")
  retry(delay: f64) throws;
}
@feature("d1")
namespace D1 {
  interface Db {
    run(sql: str) throws;
  }
  open(): Db throws;
}
interface Env {
  @js(object = { message = message })
  new(message: Message);
  get message(): Message;
  set message(value: Message);
}
```

* **The tag** names one feature, its first word, and is repeated for
  several. It starts a line and leaves the doc, as `@tw-abi` does. A
  name stated twice is stated once. What follows the name isn't read,
  and a tag with no name states none: each is warned of where it is
  written, in the input or a side file, so `@tw-feature kv cache` states
  `kv` and warns of `cache`.
* **Where.** On the declaration or member the tag is written on, as
  [`@deprecated`](#deprecation) is: a property's on its getter and its
  setter or on its [constant](#what-it-states), one overload's on that
  overload. The tag of a namespace or a
  `declare module` block is on that declaration alone, which covers what
  it declares.
* **Nothing follows a name.** `Message.body` above names a type of
  `r2` and `Env` one of `queues`, and neither has a feature for it; nor
  has a class for its parent's, an alias for its target's, or the enum
  of a union for its arms'. A generator says what it leaves out with a
  feature (CONVENTIONS.md, "Features").
* **A declaration of several blocks** has the features of each, in
  source order and each once: `/** @tw-feature kv */ interface N {}`
  with `/** @tw-feature cache */ interface N {}` is `@feature("kv",
  "cache") interface N`. The functions and variables of a namespace
  [merged into its class](#a-namespace-merged-with-a-declaration) keep
  the namespace's features as that class's statics.
* **An enum member** has no feature of its own in the IR, so a tag on
  one is warned of and dropped: its enum has the feature. So is a tag on
  an index signature, whose doc isn't read: its `@js(index)` members
  have the features of their class or interface alone. A tag on a
  parameter, a type parameter or a member of an inline object type
  outside the three positions is left out, as
  [`@deprecated`](#deprecation) is.

### A declaration the producer makes up

A declaration the source doesn't write is part of what it is written in,
and no tag reaches it: the interface hoisted from an object type
([Anonymous interface synthesis](#anonymous-interface-synthesis)) and the
wrapper of an [`Iterable` return](#iterablet-returns), the dictionary or
the enum a utility type evaluates to
([Type-level evaluation](#type-level-evaluation)), the enum of a union
or of literals that no alias names ([Unions](#unions)) and of
[a lookup's values](#what-a-lookup-reads-as-with-its-key-erased), the
enum of what a member [throws](#throws-jsdoc), the stub of a lib type.

> A declaration the producer makes up has the features that everything
> naming it is under.

```ts
/** @tw-feature queues */
declare class Message {
  /** @tw-feature retries */
  retry(options: { delay: number; backoff: "linear" | "exponential" }): void;
  peek(): Partial<Limits>;
}
interface Limits { size: number; }
/** @tw-feature kv */
declare function limits(): Partial<Limits>;
```

```
@feature("queues")
class Message {
  @feature("retries")
  retry(options: MessageOptions) throws;
  peek(): PartialLimits throws;
}

@js(instance = [backoff = "linear"] | [backoff = "exponential"])
@feature("queues", "retries")
interface MessageOptions {
  @js(object = { delay = delay, backoff = backoff })
  new(delay: f64, backoff: MessageOptionsBackoff);
  get delay(): f64;
  set delay(value: f64);
  get backoff(): MessageOptionsBackoff;
  set backoff(value: MessageOptionsBackoff);
}

interface Limits {
  @js(object = { size = size })
  new(size: f64);
  get size(): f64;
  set size(value: f64);
}

@feature("kv")
limits(): PartialLimits throws;

interface PartialLimits {
  @js(object)
  new();
  get size(): f64?;
  set size(value: f64);
}

@feature("queues", "retries")
enum MessageOptionsBackoff {
  @js("linear") Linear;
  @js("exponential") Exponential;
}
```

* **A use is under** the features of what it is in: each namespace or
  `declare module` block around it, its declaration, its member. Where
  a type is named counts as a use, whatever names it: a parameter, a
  result or a `throws`, a parent or its argument, a type parameter's
  bound or default, an alias's target, an arm.
* **Of several uses** it has the features all of them are under, so one
  with none leaves it in every binding: `PartialLimits` above is named
  under `queues` and under `kv`, and has neither. No use is left with a
  feature it didn't have.
* **A use in another made-up declaration** is under what that one has:
  `MessageOptionsBackoff` above is `MessageOptions`'s, and an object in
  an object in a property follows its interface. Two that name each
  other have what the uses outside them give, and ones that only each
  other name have none.
* **An object's constructor** takes every property, under the
  interface's features alone, so what a property's type makes up hasn't
  the property's own: under `/** @tw-feature range */ range: { offset:
  number }` of an `r2` interface `Options`, `OptionsRange` is `r2`'s.
* **It states what it adds**: not the features of the namespace or the
  `module` block it is declared in itself, which cover it, and the rest
  in the order the IR states them first.
* **One a tag does reach** keeps what it states, and takes none from
  its uses: `--attr MessageOptions=feature(delays)`, which names it as
  the IR does.
* **A declaration of the source is never given one.** An `interface
  Limits` that only featured declarations name has none, as
  [nothing follows a name](#features).

## `--annotate` side files

Upstream declaration files (`@cloudflare/workers-types`,
`lib.dom.d.ts`) carry no `@tw-abi`, `@throws`, `{@slice}` or
`@tw-feature` tags, and editing a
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
* `@throws` replaces the input member's failure mode. On a property it
  contributes only its doc: the getter stays without a `throws`, where
  the tag written in the input [gives it one](#throws-jsdoc).
* A side member applies to every overload of the input method or
  function, and the `## Errors` section its `@throws` renders is
  appended to the input's doc once. The rest of the side doc is not
  carried over, so a member copied from upstream with its description
  does not repeat it. Overloads may differ in return
  type (`delete(key): Promise<boolean>`, `delete(keys: string[]):
  Promise<number>`), so a return `@tw-abi` applies to the overloads that
  can carry it.
* `@tw-feature` adds its [feature](#features) to those of what the side
  declaration or member names. On a declaration it needs no member, and
  an `interface` names a type of any kind, so `/** @tw-feature kv */
  interface Consistency {}` tags the enum or the alias `Consistency`. A
  side `declare namespace D1 {}`, `declare const version: unknown;` and
  `declare module "cloudflare:email" {}` tag the namespace, the variable
  and the module block of that name, and a function's tag every
  overload of it.
* A declaration, member or parameter named in the side file that does
  not exist in the input fails the run, so a typo cannot silently miss
  a binding; so does an invalid `@tw-abi` tag, one whose scalar the
  input's type cannot carry, or one on a numeric literal that lowers to
  no [constant](#its-type). Side members without tags are ignored,
  whatever their description.
* A member keyed by a symbol (`[Symbol.iterator]()`) is out of a side
  file's reach, and one it tags fails the run.
* Only classes, interfaces and functions can be annotated beyond a
  `@tw-feature` of their own: a `declare namespace` that declares
  anything, and a namespace, variable, enum or alias with neither that
  tag nor a type-parameter default (see below) in the side file fails
  the run rather than being skipped. What a namespace
  declares is no match for a name: a side file annotates no class
  inside one, and tags the namespace for a feature that covers it.
* A side declaration names the input's declaration TypeScript would
  merge it with: a top-level one a global, and one in a `declare module
  "m"` block that module's. workers-types declares `DurableObject` as a
  global interface and again for `cloudflare:workers`, and a top-level
  `/** @tw-feature durable-objects */ interface DurableObject {}` tags
  the global alone. A name its own module doesn't declare is the one
  declaration of that name in any other, so a side file needn't write a
  module block for what one module alone declares; a name several
  others declare fails the run.
* A side declaration's type-parameter defaults replace the input's, by
  parameter name; a default for a parameter the input lacks fails the
  run. The IR changes wherever a default is read: a class or
  interface default becomes the declaration's, and an alias's
  expansion takes it. The `annotate` fixture, modelled on
  workers-types, declares `Request<Meta = unknown, Cf = CfProperties>`
  and `RequestInfo<Meta = unknown, Cf = CfProperties> = Request<Meta,
  Cf> | string`, where `Cf` defaults to a union of the incoming and
  outgoing shapes (`CfProperties = Incoming | Outgoing`), which erases.
  The side file's `interface Request<Meta = unknown, Cf = Incoming>`
  makes the declaration `interface Request<Meta = Any, Cf = Incoming>`,
  so a bare `Request` reads `cf` as `Incoming`. Its `type
  RequestInfo<Meta = unknown, Cf = Incoming> = …` (whose target is
  ignored) makes a bare `RequestInfo` the `enum RequestInfo {
  Request(.Request<Any, .Incoming>); Str(str); }`, `Request` at its
  defaults.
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
| `Name=feature(d1)`, `Owner.member=feature(d1)` | `/** @tw-feature d1 */` on the declaration, or the member |
| `Name=feature(d1, sql)` | `/** @tw-feature d1 */` and `/** @tw-feature sql */` |

* A path is `Owner.member`, `Owner.member.param`, `function` or
  `function.param`, in JS names; `Owner.constructor` names the
  constructor. `Owner` alone takes `feature` alone, where it is any
  declaration's name but a module's: a class, an interface, an enum, an
  alias, a variable or a namespace, and each of them where one name
  declares several (a class and its namespace). A name is the global's
  where there is one, as a top-level side declaration's is. No path
  names what a namespace declares (`NS.Class`), as no side file does.
* `feature` takes a list of names, each one word, separated by commas:
  `Name=feature(d1, sql)` is `Name=feature(d1),Name=feature(sql)`, the
  IR's `@feature("d1", "sql")`.
* A name that is both an instance and a static member (an interface's
  `json()` and its `declare var`'s static `json()`) is an error, since the
  path can't say which: a side file's `static` can.
* Several attributes on one path repeat the path. A property that isn't
  `readonly` stays writable, unlike a side property declared without a
  setter.
* `once` marks a callback parameter called at most once, `@once` in the
  IR ([IR.md §14](IR.md#14-handles)).
* An unknown target, an attribute its target can't take (`readonly` on a
  method, `slice` on a member, `throws` or `feature` on a parameter), an
  unknown attribute name or a malformed value (`abi(u33)`, a `feature`
  list with an empty name, `feature(d1,)`) fails the run.

## Module declarations and namespaces

A `declare module "<spec>" { ... }` block lowers to a `module "<spec>"
{ … }` block, whose export list names what the module exports and under
which names ([IR.md §5](IR.md#5-modules-and-import-modules)), and a
`namespace` to a `namespace` ([IR.md §4](IR.md#namespaces)). Global
declarations are the IR's top level.

```ts
declare module "util" {
  export function inspect(object: any): string;
  export namespace inspect {
    let defaultOptions: InspectOptions;
  }
  interface InspectOptions { depth?: number }
}
```

```
module "util" {
  inspect(object: Any): str throws;
  namespace inspect {
    get defaultOptions(): InspectOptions;
    set defaultOptions(value: InspectOptions);
  }
  interface InspectOptions {
    @js(object)
    new();
    get depth(): f64?;
    set depth(value: f64);
  }
  export { inspect, InspectOptions };
}
```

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
file, and the rest is its own. A dotted `namespace A.B { … }` is
`namespace A { export namespace B { … } }`.

A name in a merged declaration resolves from the declaration it is
written in, as in TypeScript: each method, property, construct
signature and `extends` clause from its own interface or class body,
and each namespace member from its own `namespace` block. Two files'
`declare module "x"` blocks importing different `T`s each keep theirs
in one merged interface, and with `import { T as Ev } from "ia"; declare
global { interface Win { b: Ev } }` in a module file, `b` is `ia`'s `T`
while a script's `interface Win { a: Ev }` keeps the global `Ev` for
`a`.

A file with any top-level `import` or `export` is a module, and with
`--lib-name` every top-level declaration in it is in `module "<lib>"`,
with or without an `export` prefix. An unexported `interface Options`
or `declare var _Foo` is still exported by name through
`export { _Foo as Foo }`, or referred to by the exported declarations,
and either way it merges and resolves with them rather than being a
global the output never emits. As in TypeScript, `import x =
require("m")` is such an import, but `import x = N.M`, which aliases an
entity, makes a file a module only as `export import x = N.M`.
Without `--lib-name` a file is read as a script, whose top-level
declarations are globals.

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
`_Foo`, which the IR declares under that
name and lists as `_Foo as Foo`.

`export { Local as Public };` (sourceless) exports what the binding
`Local` declares in the exporting block under the public name. A
declaration of the block named `Public` is a different binding and is
not that export. `export { X as Y } from "...";` (with source) is
registered as an import from the named module.

`import N = A.B;` binds `N` in its block to what `A.B` names there: the
declaration, the namespace, or both where they merge. A reference to `N`
or to `N.Member` is one to what it aliases, wherever in the input that is
declared, and `export import N = A.B;` makes `N` a name the block exports
too, so `NS.N` and `import { N }` reach it. The IR declares nothing under
the alias's name.

```ts
interface M { a: string }
declare namespace NS { export import N = M; }
declare function v(x: NS.N): void;   // v(x: M) throws;
```

A `module` block's export list carries its renames. A namespace has no
list, and JS has what it exports by the exported name alone, so a
function or variable is declared by each name the namespace exports it
under: its own first, where it has an `export` of its own or the list
names it so, then each the list renames it to. One its block doesn't
export is the block's own, and is not declared. A class or a nested
namespace keeps its name for the paths that reach it and states its JS
name, the first of those names, which a function merged with the
namespace is declared by too. One the block doesn't export is still
declared, under its own name, and an enum merged with a namespace keeps
its own name where the list renames it:

```ts
declare namespace ns {
  function foo(): void;
  export function own(): void;
  function unlisted(): void;
  class Local {}
  namespace Inner { function run(): void; }
  export { foo as bar, own as too, Local as Public, Inner as Outer };
}
```

```
namespace ns {
  bar() throws;
  own() throws;
  too() throws;
  @js(name = "Public")
  class Local {}
  @js(name = "Outer")
  namespace Inner {
    run() throws;
  }
  type Public = Local;
}
```

`export default class C`, `export default function f` and `export
default x` (naming a declaration in the module) list the declaration as
the module's `default` export. As in TypeScript, `export default x`
exports every meaning of `x`, so a namespace alone is the default too.
`export default x` of a name the module doesn't declare is skipped with
a diagnostic. Outside a module there is no export to list: `export
default class C` and `function f` are plain globals, and `export
default x` is skipped.

```ts
declare module "processor" {
  export default class Processor { constructor(name: string); }
}
declare module "version" {
  const version: string;
  export default version;
}
```

```
module "processor" {
  class Processor {
    new(name: str) throws;
  }
  export { Processor as default };
}
module "version" {
  get version(): str;
  export { version as default };
}
```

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
ts-gen declares the name as a class of no members and warns of it:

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

```
module "lib" {
  interface Shared {
    fromA() throws;
  }
  a() throws;
  useShared(s: .Shared) throws;
  export { a, useShared };
}

class Shared {}
```

So a second file's `interface Shared` doesn't make the reference depend
on which file comes first.

A file is looked for from the directory of the file the import is
written in, also for an import in a `declare module` block, so the
output does not depend on where ts-gen runs: `import { P } from "pkg"`
in a block finds the `pkg` in the `node_modules` beside its file. The
file found may be one of the inputs, whose export the import then names,
under whatever local name: `import { M as N } from "./a"` beside an input
`a.d.ts` reads `N` as the `M` that file exports. As in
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

```
interface Win {
  a() throws;
  b() throws;
}
```

That includes the split TypeScript's own libs use, an interface in one
file and its constructor `var` in another (`declare var X: { new(): X;
… }` or `declare var X: XConstructor`): in either order they are one
class, as within a file. Every file's `interface XConstructor` blocks
are the static side of that class and are not declared as a type, so
`from` and `of`, which lib.es2015.core adds to `ArrayConstructor`, are
statics of `Array`. Its construct signatures, from every file in file
order, are the class's constructor overloads. A value never takes a type's
name, so `interface F` and `declare function F(): F` in different files
keep `F` the interface.

### `export =` assigns the module

A namespace the module assigns with `export =` is the module itself, so
its members are the module's exports, declared in the block and not
under a `namespace`. In `node:assert` (`function assert` + `namespace
assert` + `export = assert`), `strictEqual` binds as `import {
strictEqual }`, since the module has no `assert` export to reach it
through. The assigned binding itself, a function, class or variable, is
the default export of the module's ESM shape:

```ts
declare module "node:assert" {
  function assert(value: unknown): void;
  namespace assert { function strictEqual(a: any, b: any): void; }
  export = assert;
}
```

```
module "node:assert" {
  assert(value: Any) throws;
  strictEqual(a: Any, b: Any) throws;
  export { assert as default, strictEqual };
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
It is then the module's rather than a global, so its members are declared
in the `module "cloudflare:workers"` block, imports from the module
resolve to them, and so do global references such as
`CloudflareWorkersModule.WorkerEntrypoint`.

This needs the namespace to be the global the name binds as a value, and
first declared in the module's file; a later file reopening it adds to
the module. A binding of the module's own with that name is what it
assigns instead. A global function or class merged with the namespace,
a namespace an earlier file declares, a second module assigning the same
namespace, and any other `export =` of a global are skipped with a
diagnostic.

### A namespace merged with a declaration

A namespace merged with a same-named class, function or interface
(`class Foo {}` + `namespace Foo { interface Options {} }`) leaves
that declaration as the type `Foo`, while `Foo.Options` resolves
through the namespace, in either declaration order. The functions and
variables of a namespace merged with a class or an enum are its statics
([IR.md §4](IR.md#namespaces)), as they are in JS:

```ts
declare class Foo {}
declare namespace Foo {
  interface Options { o?: number }
  function helper(): void;
}
```

```
class Foo {
  static helper() throws;
}
namespace Foo {
  interface Options {
    @js(object)
    new();
    get o(): f64?;
    set o(value: f64);
  }
}
```

## Type aliases

The IR declares every alias where it is written, with its parameters
and their defaults, and a union alias as [its enum](#declared-and-named).
A use names a function alias or a union alias's enum, and reads through
any other, writing the alias's type with the arguments in
place ([IR.md §3](IR.md#type-aliases), which also lists the aliases
that are left out). An alias inside a namespace is declared in the
namespace.

```ts
declare namespace Events {
  type Name = string;
  type Listener<E> = (event: E) => void;
}
declare function onEvent(name: Events.Name, listener: Events.Listener<string>): void;
```

```
namespace Events {
  type Listener<E> = fn(E);
  type Name = str;
}
onEvent(name: str, listener: Events.Listener<str>) throws;
```

* A generic alias instantiation `Foo<A, B>` reads through to the target
  with the parameters substituted, and one of a union alias is the enum
  of its arguments, which the use names: `type Info<M> = Request<M> |
  string` used as `send(input: Info<Meta>)` is `send(input: union
  SendInput)` over `enum SendInput { Request(.Request<Meta>); Str(str);
  }`. A bare `Info` substitutes the parameter defaults (`any` when none
  is declared), in order, so a default can name an earlier parameter,
  and is named as the alias: `enum Info { Request(.Request<Any>);
  Str(str); }`. A
  qualified instantiation (`Events.Result<number>` for `type Result<T> =
  Pair<T, string>` in `Events`) lowers where it is written, so the
  arguments keep their meaning. Each name in the target, or in a default
  standing in for an omitted argument, that would bind differently there
  is qualified through the path's namespaces: `Events.Pair`, or
  `Events.X` for an `X` that an alias in `Events.Inner` takes from
  `Events` while a global `X` exists. Each namespace's export map is
  read forward, so a name exported under several public names is reached
  by any of them, its own first. A target naming something no such path
  reaches is not chased; the reference then names the alias.

* An alias's target, defaults included, resolves where the alias is
  declared, through every link of an alias chain, and is qualified from
  where it is used. A namespace that shadows one of its names still gets
  the alias's meaning, and a bundler's re-export of a renamed declaration
  under its original name (`export { ns_Position as Position }` inside
  `ns`) reaches the declaration instead of naming itself again. A union
  alias names its enum, declared where the alias is, so its arms keep the
  alias's meaning wherever it is used, bare or qualified (`Ns.Alias`):

  ```ts
  interface Inner { top: string; }
  type TopX = Pair<Inner, Inner>;
  type InnerOrName = Inner | string;
  declare namespace Shadow {
    interface Inner { shadow: boolean; }
    function use(a: TopX, b: InnerOrName): void;
  }
  ```

  ```
  // in `namespace Shadow`
  use(a: Pair<.Inner, .Inner>, b: InnerOrName) throws;
  // at the top level
  enum InnerOrName { Inner(Inner); Str(str); }
  ```
* An alias that reaches itself, through its own target or a parameter
  default, directly or through other aliases, is never chased: expanding
  it would not end. Its references name the alias
  ([IR.md §3](IR.md#type-aliases), a back-edge): with `type Next<T> =
  (next: Next<T>) => void`, `step(next: Next<string>)` is `step(next:
  Next<str>)` beside `type Next<T> = fn(Next<T>);`.

## Enums

A TypeScript `enum` lowers to an `enum` declaration, of string literals
or over a numeric carrier ([IR.md §8](IR.md#8-enums)), and is the one
source of a carrier enum. A type alias over literals is the enum of
them, as any [union](#unions) an alias names is, an index enum of
numbers too, and an alias of one literal the enum of it. A TypeScript
`enum` of one member is its enum too.

```ts
enum Color { Red = "red", Green = "green" }
type Kind = "text" | "bytes";
type KeepAlive = 0 | 1;
```

```
enum Color {
  @js("red") Red;
  @js("green") Green;
}
enum Kind {
  @js("text") Text;
  @js("bytes") Bytes;
}
enum KeepAlive { 0; 1; }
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

```
// `Computed` has no declaration, and is `f64` where it is used
enum Mixed: i32 { A = 1; C = 4; }
enum Numbered: i32 { A = 0; B = 1; C = 10; D = 11; }
```

The declarations of a merged enum, those of one name in the same namespace
path of one scope, are evaluated in order as one enum, whose members can
reference each other's, and declared once, at the first. The scope is the
global scope of every file (script files and `declare global` blocks), the
`declare module` blocks of one module, or a module file's top level, so a
same-named enum in an imported module file stays a separate enum:

```ts
declare enum Base { Default = 2 }
declare const enum Mode { A = Base.Default, B, C = A | 8 }
declare enum Merged { A = 1 }
declare enum Merged { B = A + 1 }
```

```
enum Base: i32 { Default = 2; }
enum Mode: i32 { A = 2; B = 3; C = 10; }
enum Merged: i32 { A = 1; B = 2; }
```

A member whose value can't be evaluated, such as `B = Undeclared.X`, one
in a reference cycle, a member without an initialiser of a non-`const`
enum, or a `const enum` member continuing from one of these, is skipped
with a diagnostic. Its value is only known at runtime, and a guessed
discriminant could repeat a real member's value and turn that member into
an alias of it. An
enum left with no member is erased with a diagnostic: the IR doesn't declare
it ([IR lowering warnings](#ir-lowering-warnings)), and each use reads
what it is erased to. When no member has an
initialiser it's erased to `number`, like `type Computed = number`, so it
is `f64`: TypeScript requires a computed member to be a number and
accepts any number where the enum is expected. Otherwise it's erased to
`Any`, since an initialiser that didn't evaluate, like `Undeclared.X`,
could be a string.

A member whose value repeats an earlier member's is an alias arm, not a
second arm ([IR.md §8](IR.md#arms)): the first member with a value is
the arm, and later ones name it.

```ts
declare enum Version { V1 = 1, V2 = 2, Latest = 2, Current = V2 }
declare enum Flags { Read = 1 << 0, Write = 1 << 1, ReadWrite = Read | Write }
declare enum Kind { Text = "text", Bytes = "bytes", Default = "text" }
```

```
enum Version: i32 { V1 = 1; V2 = 2; Latest = .V2; Current = .V2; }
enum Flags: i32 { Read = 1; Write = 2; ReadWrite = 3; }
enum Kind { @js("text") Text; @js("bytes") Bytes; Default = .Text; }
```

## Type-level evaluation

`keyof`, indexed access, mapped types and the object and union utilities
describe a type in terms of others, so they have no IR form of their own.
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

lowers to:

```
roundTo(unit: RoundToUnit) throws;
configure(partial: PartialOptions, picked: PickOptionsName) throws;
enum OptionKey { @js("name") Name; @js("size") Size; @js("fixed") Fixed; }
enum RoundToUnit { @js("minute") Minute; @js("second") Second; }

// All-optional dictionaries:
interface PartialOptions { … }   // name?, size?, fixed? (readonly)
interface PickOptionsName { … }  // name
interface Sized { … }            // size?

// `Named` has `label`, `name` and `fixed` as its own members and no parent.
```

* **An object result named by a reference takes the reference's
  spelling.** An object result named at a use site by a reference becomes
  a dictionary interface of that spelling, PascalCased with its
  arguments: `Partial<Options>` is `PartialOptions`. A literal result is
  a union like any other, the [enum of its use](#declared-and-named):
  `Exclude<Unit, "hour">` is the `RoundToUnit` of `roundTo`'s `unit`.
  An object utility names its dictionary wherever it is written, not only
  where it is the whole type: `Partial<Options>[]`,
  `Promise<Partial<Options>>` and `() => Partial<Options>` hold the
  `PartialOptions` a `Partial<Options>` parameter takes, so a function type
  written out and an alias of it are one type. Inside a generic alias it
  is named at the alias's arguments: `type Opt<T> = Partial<T>[]` at
  `Opt<Options>` is an array of `PartialOptions` too.
* **A spelling names by its words.** An argument with no spelling of
  its own, an inline object, function or tuple type, is the words of its
  text: `Promise<{ value: string; ms?: number }>` names its dictionary
  `PromiseValueStringMsNumber`. The name is an identifier however the
  reference is spelled, so inside a namespace or a `declare module` it
  names the declaration beside it.
* **An argument filling the alias's role replaces it.** A one-argument
  alias name is read as its first word, the head, then the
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
* **One spelling is one type.** Two evaluations spelled the same in the
  same scope share a declaration, whichever declarations write them:
  every `Pick<Options, "size">` is the one `PickOptionsSize`. A
  utility's dictionary is declared beside the innermost declaration its
  arguments or members name, where that is further out than its use, so
  a `Partial<Options>` written in `namespace Scoped` is the
  `PartialOptions` beside `Options` that one written outside it is, and
  adding either renames neither. It stays beside its use where a name of
  its members isn't in scope out there (one the use's block imports),
  and where that declaration is a lib's, another block's of a merged
  namespace or module, another file's, or none at all. A mapped type's
  is always beside its use. Two uses left in different scopes are two
  declarations, the later one numbered. An
  evaluation is a utility's or a mapped type's result. Nothing is shared
  for having the same members: `Omit<Options, "fixed">` in one function
  and `Pick<Options, "name" | "size">` in another are an
  `OmitOptionsFixed` and a `PickOptionsNameOrSize`, `Pick<Kv, "id">` and
  `Pick<Queue, "id">` a `PickKvId` and a `PickQueueId`, and none of them
  is the dictionary of an alias written the same, as `type Sized =
  Pick<Options, "size">` is `Sized` beside `PickOptionsSize`. So an
  evaluation is renamed only by what spells exactly its name. A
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
  is the dictionary `Sized`; `type OptionKey = keyof Options` is the enum
  of the literals. A utility over such an alias reads it evaluated, so
  `Exclude<Unit, Minute>` and `Pick<Options, Exclude<OptionKey, "fixed">>`
  work wherever the alias is declared.
* **A union utility filters the members of an alias.** `NonNullable`,
  `Exclude` and `Extract` read an alias of a union as its members, a
  generic one over the arguments it is given and the defaults of the
  rest: with `type Maybe<T> = T | undefined`,
  `NonNullable<Maybe<T> | null>` is `T`.
  One that removes nothing stays the alias.
* **`Exclude` and `Extract` test each member** for being one of the
  test's: the same type, a literal of its primitive, anything where the
  test has `unknown` or `any`, and for `object` a class, an interface, a
  list, a tuple, a function or an alias of one. With `interface M`,
  `Extract<M | string, object>` is `M` and `Exclude<M | string, object>`
  is `string`. Any other member is one of no test's, a type parameter
  and an intersection among them.
* **A dictionary capturing a type parameter is generic over it.** Inside
  `interface Holder<T> { partial: Partial<Box<T>> }` the field is
  `PartialBox<T>`, a dictionary declared with `T` as its own parameter;
  the parameter it stays generic over is left out of its name.
* **A utility in `extends` flattens.** A parent is a declaration, so
  `Omit<…>`, `Pick<…>`, `Partial<…>` and an instantiated generic alias in
  an interface's `extends` list become the interface's own members, after
  the members it declares itself. A property several parents carry
  (`Pick<V, "id">` and `Omit<V, "values">` both carry `id`) is a member
  once, typed by the first parent to name it, and one the interface
  declares itself keeps its own type. A plain parent, generic or not, stays
  a parent.
* **Generic aliases instantiate only when they must.** `Foo<Bar>` stays a
  reference to the generic alias unless `Foo`'s target contains one of
  these constructs, in which case each instantiation evaluates with its
  arguments. The alias's own declaration evaluates at its parameters'
  bounds, so `type Plural<T extends Unit> = T | { … }[T]` is the enum
  `Plural` of every unit, and an instantiation at the bound shares it.
* **An alias every use instantiates isn't declared.** A use of a generic
  alias like `type PartialLike<T> = { [P in keyof T]?: T[P] }` is
  replaced by its instantiation, so nothing in the IR names the alias.
  Its own type has no IR form, so the IR doesn't declare it
  ([IR lowering warnings](#ir-lowering-warnings)): a use that couldn't
  be evaluated reads `Any`. An alias promoted to its own enum, like
  `Plural` above, is a type of its own and stays.
* **A type parameter bounded by literals keeps the relation.** Inside
  `interface Rounding<U extends Unit> { smallestUnit?: Plural<U> }` the
  field is an associated type of `U`
  ([IR.md §13](IR.md#associated-types)), whose row for the bound is
  every unit's, an enum of `Plural`'s arms named for the use
  (`RoundingPluralU`): the one type every instantiation is assignable to.
* **Mapped types** evaluate over a literal key set. Over `keyof T`
  (possibly through `Exclude`) they are homomorphic: a property keeps the
  optionality and `readonly` it has in `T` unless a `?` / `-?` /
  `readonly` modifier says otherwise, and keeps its type when the mapped
  type gives none. An `as` clause is not followed.
* **Indexed access on an optional property admits `undefined`.**
  `Options["size"]` is `number | undefined`, so a function returning it
  returns `f64?`. `-?` and `Required` remove the `undefined` again
  from a property they make required, as TypeScript does:
  `Required<Options>` has `size: f64`, while a `note: string | undefined`
  that was never optional keeps its `undefined`.
* **`never`** is dropped from a union, and alone is `never`
  ([Primitive types](CONVENTIONS.md#primitive-types)).
* **What can't be evaluated keeps its approximation**, with a warning: a
  utility is its first argument (`Partial<Widget>` over a class with
  methods is `Widget`, since a method has no property type), and `keyof`,
  indexed access and mapped types read as `Any`. An unconstrained
  type parameter is the usual cause.

## Reach

What an interface binds follows from how the declarations name it. A
class, a function and a variable are there to call; an interface is only
what a signature says of a value, and a map (`WebSocketEventMap`,
`HTMLElementTagNameMap`) is one that no value ever is. The producer
reads every reference the source writes, and states an interface that
is only ever keyed or indexed a [`type
interface`](IR.md#type-interfaces): its properties, for `keyof` and an
index to read, and nothing a value would need.

```ts
interface Event { readonly type: string }
interface CloseEvent extends Event { readonly code: number }
interface SocketEventMap {
  close: CloseEvent;
  open: Event;
}
interface ListenOptions { once?: boolean }

declare class Socket {
  addEventListener<K extends keyof SocketEventMap>(
    type: K,
    listener: (event: SocketEventMap[K]) => void,
    options?: ListenOptions,
  ): void;
}
```

```
type interface SocketEventMap {
  get close(): CloseEvent;
  get open(): Event;
}

interface ListenOptions {
  @js(object)
  new();
  get once(): bool?;
  set once(value: bool);
}

class Socket {
  addEventListener<K in keyof SocketEventMap>(type: K, listener: fn(SocketEventMap[K] = Event)) throws;
  addEventListener<K in keyof SocketEventMap>(type: K, listener: fn(SocketEventMap[K] = Event), options: ListenOptions) throws;
}
```

The `options` parameter is a reference to `ListenOptions` where a value
is typed, so it is the dictionary it was, with its constructor and
setter. `SocketEventMap` is written twice, as the operand of a `keyof`
and as the object of an index, and has lost its `new` and its setters.
`CloseEvent` and `Event` are written as its properties' types, which is
where a value is typed: what an index reads is a value.

**A reference is a value's** wherever it is written, but for four
places:

| written as | | read as |
|---|---|---|
| the operand of a `keyof` | `K extends keyof M`, `key: keyof M` | a map |
| the object of an index | `M[K]`, `M["close"]` | a map |
| a parent of an interface | `interface TaskEventMap extends WireEventMap` | as the interface is: a map's parent is a map |
| a type argument of a class or an interface | `EventTarget<M>` | as that generic reads its parameter |

Every other reference is a value's, whatever the lowering makes of the
type it is written in: a parameter, a result, a property, a parent or an
`implements` of a class, the element of an array, a bound, a `this`
parameter, a type predicate, an arm of a conditional type, a call
signature, a member with a computed key, a type argument of the call a
class extends (`class C extends mixin<M>()`). So the IR that is written out
decides nothing of it, and a type the IR states less of than was written
(a conditional type as `Any`, a predicate as `bool`) names what it names
all the same.

* A `keyof` in a mapped type's keys is no such operand, wherever in
  them it is written: `{ [K in keyof M]: … }`, `[K in Extract<keyof M,
  string>]`, `[K in Exclude<keyof M, "close">]`, `[K in keyof M &
  string]`. The object is one of `M`'s keys, a value of it where the
  producer reads the mapped type as its source, through each of those.
* `this` is a reference to the interface or the class it is written in:
  `interface M { self: this }` is a value where its `self` is read.
* An `infer` name is bound in the true branch of its conditional type
  alone: the `M` of `T extends Promise<infer M> ? never : M` is the
  declaration `M`.
* A function type binds no type parameter of its own, as the parse reads
  it: the `M` of `cb: <M>(x: M) => void` is the declaration `M`, and the
  `T` of `map: <T>(x: T) => T` in a `class Store<T>` is the class's.
* A reference written in a type alias is the alias's own, wherever the
  alias is then written: `type Events = SocketEventMap` beside a `keyof
  Events` leaves `SocketEventMap` whole. An argument of a generic alias
  is a value's, as one of a lib's generic is and one of a name that
  takes no arguments.
* A property's type is a value's in a map too, so a map of maps
  (`interface Maps { socket: SocketEventMap }`) keeps the inner one
  whole.

**A type parameter** of a class or an interface is read the same way: it
is a map alone where every reference to it is one of the four, and its
arguments are then read as maps.

```ts
declare class EventTarget<M> {
  on<K extends keyof M>(type: K, listener: (e: M[K]) => void): void;
}
declare class WebSocket extends EventTarget<WebSocketEventMap> {}
```

`M` is written under a `keyof` and as the object of an index, so
`EventTarget<WebSocketEventMap>` reads `WebSocketEventMap` as a map. A
member that takes or returns `M` (`state(): M`, `set(next: M | (() =>
M))`, `is(x: unknown): x is M`) makes it a value, and with it every
argument it is given.

* The parameters and the interfaces are settled together, as the most
  that holds: each is a map until one reference to it is a value's, and
  a parameter that turns out a value makes each of its arguments one. A
  generic that passes its parameter on reads it as what takes it does,
  itself included: `interface Emitter<M> { on<K extends keyof M>(type:
  K): Emitter<M> }` reads `M` as a map. The answer is the same whatever
  order the input declares them in.
* A default is the argument where none is written: `class Store<T =
  Settings>` reads `Settings` as it reads `T`, written or not. A bound
  is a value's, so `T extends Base` keeps `Base` whole.
* A signature's own type parameter is a value, and so is what it
  extends: `pick<U extends M>(): U` returns an `M`.
* A declaration is every block of it: an interface's blocks, a class and
  the interface that merges into it, an interface and the `declare var`
  that constructs it. A construct signature's own type parameter that
  is an argument of its result (`new <T>(init: T): Slot<T>`) is that
  parameter of the result: `init: T` makes `T` a value of `Slot`. So it
  is however the signature and its result are written: in a `declare
  var`'s object type or an interface, as a constructor type (`new
  <T>(init: T) => Slot<T>`), with a qualified result (`lib.Slot<T>`), and
  through an alias (`type Made<T> = Slot<T>`), where every parameter of
  what the alias names is a value. Its default is the result's argument
  where none is written, as a declaration's is: `new <T = M>(): Em<T>`
  reads `M` as `Em` reads `T`.
* An interface that [adds to the lib's](#an-interface-the-lib-declares-too)
  is more than the input writes of it, so none of its parameters is a
  map alone: `interface Promise<T> { cancel(): void }` beside `load():
  Promise<M>` has `M` a value. One that is the type itself (a
  declaration with a JS value of its own, one of the web platform's
  that no lib declares) is all there is of it. The arguments of a name
  the parse reads by itself (`Awaited<M>`, `Array<M>`) are values
  whatever declares the name.

**What a name is** is the parse's to say, and the walk has no reading of
its own. Each reference is kept with the scope the parse populates its
statement in, and is resolved through the parse's registry once every
file is merged: a namespace, a `declare global` block, a `declare
module` and its augmentations, an import and a renamed import, a second
file's declaration are whatever the lowering resolves the same name to.
A name the registry doesn't resolve there is a value of every
declaration of that name in the input, and of each name it is imported
or exported as. Only a type parameter is bound by the walk, by where it
is written, which the syntax alone decides.

**States.** An interface is one of three:

| the source | it is | binds |
|---|---|---|
| writes a reference to it that is a value's | an `interface` | everything, as before |
| writes no such reference, and keys or indexes it from what is reached | a `type interface` | its property getters, for `keyof` and an index to read: no object constructor, no setter, no method, no `instance` test |
| does neither | an `interface` | everything, as before |

**Reached** is what exists at runtime and what its declarations write:

* a function, a variable and a constant, of the top level, of a
  namespace or of a `declare module`; a class; an interface or an enum
  that has a JS value of its own, a static or a constructor that calls
  one (an interface merged with a `declare var`, see [`var X: {
  new(...): T }` patterns](#var-x--new-t--patterns)). These are always
  whole;
* what [`--provides`](#--provides-results) states the module gives to
  JS: a provides file is read as an input's is;
* a declaration the user names one ([Naming a root](#naming-a-root)),
  whole too;
* every declaration one of these writes a reference to, of any kind, and
  what that one writes in turn.

A `keyof` or an index counts where it is written in what is reached: in
a function or a variable, or in a class, an interface or an alias that
is. A type argument counts where the parameter it is given at is keyed
so, and a parent where its heir is. So a map that only an unreached
interface keys is whole: `interface Document { createElement<K extends
keyof HTMLElementTagNameMap>(tagName: K): HTMLElementTagNameMap[K] }`
with no `declare var Document`, and nothing else that names `Document`,
keeps `HTMLElementTagNameMap` an `interface`. An interface nothing
writes at all is whole, and so is one that is only passed as an argument
nothing keys (`interface Box<T> {}`, `Box<Settings>`). An interface kept
whole so is a value where it is written as a parent: what extends it has
its properties to set.

Only an interface of the input changes. A class, an enum and an alias
are as they were, and so is an interface the producer makes up: of an
inline object type, of a utility type (`Partial<Settings>`), of a bound
(`Record<string, unknown>`).

* A lib's ([`--with`](IR.md#lib-irs)) declarations are read as its IR
  states them: an argument of a lib's generic is a value's, and a lib's
  `type interface` is a map wherever the input writes it. An interface
  of the input that extends a lib's `type interface`, with no reference
  that is a value's, is one too, and so is what extends it in turn: the
  lib binds nothing of its map for a value of the heir to have. One a
  value is typed is an error, which names the root the lib would keep
  its map whole by (`ts-gen --root Name`, where the lib is lowered).
* The IR's validator holds what is written out to the same from the
  other side: a `type interface` is named nowhere a value is typed
  ([IR.md](IR.md#type-interfaces)). It reads the IR alone, where the
  producer reads the source, so what it accepts is no less.

A `type interface` keeps its `@feature` and `@deprecated`, its type
parameters and its parents. It is its interface wherever a name is
resolved, so `keyof`, an index and what a lookup reads [with its key
erased](#what-a-lookup-reads-as-with-its-key-erased) are unchanged.

A map that had more than properties is [warned
of](#ir-lowering-warnings): `interface Api { fetch(url: string): void;
name: string }` that only `keyof Api` names is a `type interface`
without its `fetch`, and the warning names the member and the `--root`
that keeps it. What a dictionary loses, its constructor and its
setters, is not: no value of it is built or written. Nor does a map warn
of what it no longer states, a constructor that requires nothing or a
property whose union is read as one arm: the read is warned of where an
index reads it.

### Keeping an interface whole

Stating a `type interface` is a bet: an interface the declarations only
ever key or index is a map nobody constructs. The source is read for
what it names, so a value that crosses where it names no type is one no
walk enumerates: through `any`, `unknown` or `object`, through a bound
that names no interface (`<T>(value: T)`, `<T extends object>(value:
T)`), through a `typeof` query, which names a value and no type, or out
of JS the declarations don't describe. An interface that is keyed or
indexed somewhere and whose values cross only so is reduced wrongly:

```ts
interface Settings { depth: number; label: string }
declare function get<K extends keyof Settings>(key: K): Settings[K];
declare function all(): any; // a `Settings`
```

`Settings` is a `type interface` here, and a `Settings` read out of
`all()` has no getter to read `depth` with. An interface nothing indexes
or keys isn't affected: it is whole.

The bet is declined for one declaration or for all of them:

* [`--root Name`](#naming-a-root) keeps `Name` whole;
* [`--no-type-interfaces`](#stating-none) keeps every interface of the
  input whole.

### Naming a root

A declaration named as a root is whole, whatever reads it:

* `ts-gen --root Name`, an IR path (`Name`, `ns.Name`,
  `"module".Name`) or the JS name of a global. A name that is no class,
  interface, enum or alias of the input is an error;
* a declaration name given to the generator's `--export` (`--
  --export Name`): what a user asks to be exported is wanted whole.

```sh
ts-gen --input socket.d.ts --root SocketEventMap
```

keeps `SocketEventMap` the dictionary it was, and `--root Settings`
gives the `Settings` above its getters back.

### Stating none

`ts-gen --no-type-interfaces` states no `type interface` of the input:
every interface is whole, as `--root` keeps one, and the IR is what the
declarations lower to with no reference read as a map's.

```sh
ts-gen --input socket.d.ts --no-type-interfaces
```

* No map is stated, so none is warned of for what it loses, and what
  an interface states whole is warned of as it was: a constructor that
  requires nothing, a property whose union is read as one arm.
* The flag is the lowering's of its input. A lib's `type interface` is
  the lib's statement ([`--with`](IR.md#lib-irs)) and stays one wherever
  the input writes it: the lib takes the flag where it is lowered.
* An interface of the input that extends a lib's `type interface` is one
  still, and so is what extends it in turn, whether or not the input
  keys it too. That follows from the lib's statement and not from what
  the input is read as: the lib binds nothing of its map for the heir to
  be whole over.
* A fixture takes it in its `//! @ts-gen` header, as any flag of
  `ts-gen`.

## Synthesized names

A name the producer makes up, the enum of a union, an arm, a hoisted
interface, the dictionary of a utility type, an overload's rename, is
spelled in JS style as the names the declarations give are
([IR.md §4](IR.md#4-names-and-containers)): a type's and an arm's in
upper camel case, a member's and a parameter's in lower camel case. It
joins parts: a name of the declarations (`Node`, `innerHTML`), a literal
(`"deflate-raw"`), a word of the producer's (`Or`, `Kind`, `With`). A
generator reads a name's words and nothing else of it, so the boundary
between two parts, and between two words of one, is one the name's words
have:

* **A part's words** are what its characters that are no letter or digit
  separate, each with a capital first: `deflate-raw` is `DeflateRaw`,
  `node:buffer` is `NodeBuffer`, `text/plain` is `TextPlain`.
* **An owner is a part**, spelled as any other wherever a name is made
  for what it holds: the `messages` of an `interface
  Ai_Cf_Model_Messages_1` are `AiCfModelMessages1Messages`, the element
  of a `type Ai_Cf_Model_Rows = { … }[]` is `AiCfModelRowsItem`, and
  `Ai_Cf_Model_Each<Row>` evaluates to `AiCfModelEachRow`. A name made
  up before is an owner as it is.
* **A word in capitals is in upper camel case**: `ELEMENT_NODE` is
  `ElementNode`, `UTF-8` is `Utf8`, `x-UA-compatible` is `XUaCompatible`.
  As written, its last capital would read as the first of the next word:
  `Node` and `ELEMENT_NODE` are `NodeElementNode`, where
  `NodeELEMENTNODE` is two words, and a parameter `x` of
  `"MAX_COMBINED_UNIFORM_BLOCKS"` is `XMaxCombinedUniformBlocks`.
* **So is a part of one word in capitals** that another part is joined
  to: `Node` and `MAX` are `NodeMax`, as `WebGL` and `MAX` are `WebGLMax`
  (`WebGLMAX` reads `Web`, `GLMAX`), `URL | Blob` is `UrlOrBlob`, and the
  `kind` of an `interface KV` is `KvKind`.
* **Any other word is a JS name's, joined as it is written**, with a
  capital first: `HTMLElement`, `URLSearchParams`, and `innerHTML` as
  `InnerHTML`. Its capitals are its own boundaries.
* **A name of one word alone is kept as it is written**, with no
  boundary beside it to keep: the arm of `"BGRA"` is `BGRA` and the arm
  of a class `URL` is `URL`, while the arm of `"NOT_FOUND"` is `NotFound`.
* **A name in lower camel case** has its first word in lowercase: the
  value beside a type `URLPattern` is `urlPattern`, and the parameter of
  a property `"content-type"` is `contentType`.

```ts
interface Node {
  readonly ELEMENT_NODE: 1;
  readonly MAX: 2 | 3;
  innerHTML: "x" | number;
  readonly code: "NOT_FOUND" | "BGRA" | "UTF-8" | "deflate-raw" | "";
  bind(target: "TEXTURE_2D"): void;
  bind(target: "MAX_COMBINED_UNIFORM_BLOCKS", index: number): void;
}
```

```
@js(instance = [ELEMENT_NODE = 1])
interface Node {
  get ELEMENT_NODE(): NodeElementNode;
  get MAX(): NodeMax;
  get innerHTML(): NodeInnerHTML;
  set innerHTML(value: NodeInnerHTML);
  get code(): NodeCode;
  bind(target: TargetTexture2d) throws;
  bind(target: TargetMaxCombinedUniformBlocks, index: f64) throws;
}

enum NodeElementNode { 1; }
enum NodeMax { 2; 3; }
enum NodeInnerHTML { @js("x") X; F64(f64); }
enum NodeCode {
  @js("NOT_FOUND") NotFound;
  @js("BGRA") BGRA;
  @js("UTF-8") Utf8;
  @js("deflate-raw") DeflateRaw;
  @js("") Empty;
}
enum TargetTexture2d { @js("TEXTURE_2D") Texture2d; }
enum TargetMaxCombinedUniformBlocks {
  @js("MAX_COMBINED_UNIFORM_BLOCKS") MaxCombinedUniformBlocks;
}
```

A name that binds JS is never respelled: `ELEMENT_NODE`, `innerHTML` and
the literals are as the source writes them, and only the names made of
them are spelled here. Nor does a name made of them take a declaration's:
beside an `interface AiCfModelMessages`, the `messages` of an `interface
Ai_Cf_Model` are `AiCfModelMessages2`, as they are beside the `messages`
of an `interface AiCfModel` with other members, and the declaration
keeps its name.

### Names of the same words

A generator that recases two names tells them apart by their words, so
a name is another's where its key is
([IR.md §4](IR.md#4-names-and-containers)): its words in lowercase,
joined. `GET` and `Get` are one name, as `TLSClientAuth` and
`TlsClientAuth` are.

* **A name made up has the key of no declaration**, which keeps its
  name, and takes the next it has, as beside one of its spelling: a
  union's enum `Kind` ([Declared and named](#declared-and-named)), and
  any other a number. Beside an `interface CfTLSClientAuth`, the
  `tlsClientAuth: A | B` of `Cf` is `CfTlsClientAuthKind`, the hoisted
  `tlsOptions: { … }` of a `Req` beside `ReqTLSOptions` is
  `ReqTlsOptions2`, `Partial<D>` beside `PARTIALD` is `PartialD2`, and
  the error enum of `@throws {TypeError}` beside `TYPE_ERR` is
  `TypeErr2`. A lib's names are declarations here as they are by their
  spelling: beside std's `DataView`, the `aView` of `Dat` is
  `DatAViewKind`.
* **Two names made up have other keys.** Of two properties `innerHTML`
  and `innerHtml` of `Hoist`, each an inline object, the second is
  `HoistInnerHtml2`. Where each is a union, the two are one enum of
  the arms they share, `HoistInnerHTML` as the first spells it, and
  with other arms each is named for its own (`AOrB`, `AOrStr`), since
  neither has the name.
* **The arms of one enum have other keys**, a later one numbered after
  its own spelling: `"GET" | "get" | "Get" | "g-e-t"` is `GET`, `Get2`,
  `Get3`, `GET4`, and `"utf8" | "UTF8" | "utf-8" | "UTF-8"` is `Utf8`,
  `UTF82`, `Utf83`, `Utf84`. The number is one no arm's key has yet, so
  `"get2" | "GET" | "get"` is `Get2`, `GET`, `Get3`. An arm of a number
  is that number, and is told from another as it is written: `404 |
  "404" | -1 | 1` is `404`, `N404`, `-1`, `1`. A TypeScript `enum`'s
  string arms, named for its members, and an error enum's are kept
  apart the same way.
* **A value made up has the key of no other value**: the getter of a
  `const URL` beside a `class URL` is `url2` beside a `const Url`, and
  the parameter of a property `"x-b3"` is `xb32` beside a property
  `xB3`.
* **Two declarations of one key keep their names**, as the source
  writes them: `class URL` beside `class Url`, `toJSON` beside `toJson`,
  the members `GET` and `Get` of an `enum` of numbers. A generator
  tells them apart.

```ts
interface Cf { tlsClientAuth: A | B }
interface CfTLSClientAuth { real: string }
type Method = "GET" | "get" | "Get" | "g-e-t";
```

```
interface Cf {
  @js(object = { tlsClientAuth = tlsClientAuth })
  new(tlsClientAuth: CfTlsClientAuthKind);
  get tlsClientAuth(): CfTlsClientAuthKind;
  set tlsClientAuth(value: CfTlsClientAuthKind);
}

interface CfTLSClientAuth {
  @js(object = { real = real })
  new(real: str);
  get real(): str;
  set real(value: str);
}

enum Method {
  @js("GET") GET;
  @js("get") Get2;
  @js("Get") Get3;
  @js("g-e-t") GET4;
}

enum CfTlsClientAuthKind { A(A); B(B); }
```

### Boundaries a name can't show

A boundary between two words shows where the first ends in a lowercase
letter, digits after it or not, and where the second starts with a
capital that a lowercase letter follows. Any other is lost, and the two
read as one word:

* **A word that starts with a digit** reads with the word before it:
  `TEXTURE_2D` is `Texture2d`, and `"is-2d"` is `Is2d`. A letter of no
  case is as a digit, and a word of such letters alone has no boundary
  after it either.
* **After a word that ends in a capital**, digits after it or not
  (`WebGL`, `WebGL2`, and any word of one letter, which is a capital in
  the name), a word whose first letter no lowercase letter follows:
  * **a word of one letter**: `x` of an `interface WebGL` is `WebGLX`,
    read `Web`, `GLX`, and `"a-b-c"` is `ABC`;
  * **a word that starts with two capitals**, as a JS name does:
    `CSSRule` of `WebGL` is `WebGLCSSRule`, read `Web`, `GLCSS`, `Rule`;
  * **a word that starts with a letter and a digit**: `"X-B3-TraceId"`
    is `XB3TraceId`, read `XB3`, `Trace`, `Id`, and the parameter of a
    property of that name is `xb3TraceId`.
* **A part's first word of one lowercase letter**, which is such a word
  once it has its capital: `sRGB` is `SRGB`, one word, as the arm of
  `"sRGB"` and as a part (`WebGLSRGB`, `TargetSRGB`), and `iOS` is
  `IOS`. Before a capital that a lowercase letter follows it keeps its
  boundary: `eTag` is `ETag`, read `E`, `Tag`.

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

```
interface Dup {
  @js(object = { a = a })
  new(a: f64);
  get a(): f64;
  set a(value: f64);
}
```

Everything else still merges: interfaces with interfaces and with a
class, enums with enums, a namespace with a class, function, enum or
alias, an alias with a constructor `var` (see [Constructor variables
named by a type alias](#constructor-variables-named-by-a-type-alias)),
an interface with a constructor `var`, and a function's overloads. Only
these four keywords are checked: a value TypeScript also rejects, such as
a `var` beside a `class` or an `enum`, merges as before.

## `--provides` results

`--provides` states what the module provides to JS, which the IR producer
(`src/lower`) lowers to exports ([IR.md §17](IR.md#17-exports)): a `.d.ts`
whose exports are the module's, or `Name[.member,...]`, an input interface
the default export implements.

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
  (`handler: () => T | Promise<T>` in `Counter` is a getter of
  `fn() -> CounterHandler`, an enum with a `Future` arm),
  where the same property of an exported object is a provided function and
  takes the rule. A parameter keeps its type too, being a value JS passes.
* It applies only to what `--provides` names. Everywhere else, in an
  import's result or a function type's, `T | Promise<T>` stays an enum
  with a `Future` arm, and `void | Promise<void>` a `future<unit>?`.

## IR lowering warnings

Whatever the IR producer (`src/lower`) reads less precisely than the
TypeScript says, by widening, dropping or merging, it reports as a
warning located at its use, so every known loss can be reviewed and
later improved on. The location is in the names the source writes:
`` `Owner.member` `` (`` `Owner.new` `` a constructor), a function, a
variable or an alias by its name alone, and a parameter or a type
parameter after what it is one of (`` `Owner.member.param` ``,
`` `function.param` ``, `` `Owner.T` ``), since its own name alone
declares nothing to look up. `ts-gen` prints each one
(`[ts-gen] ir: …`) whatever it goes on to emit: a generator is given the
IR, and repeats none of them. The head of `workers/workers.tw` lists
them for workers-types. The kinds are:

* **Widened**
  * A literal type beside a type that isn't a literal widens to its
    primitive: `true` in `Foo | true` to `bool`, and number literals
    beside another type (`1 | 2 | Blob`) to `f64`. So does a literal
    type argument whose parameter takes more than literals
    (`Box<"text">` over `Box<T>`). A literal anywhere else is an enum
    of it ([Unions](#unions)), and only as the argument of a type
    parameter that takes literals alone is an argument one:
    `Rounding<Hour>` over `Rounding<U extends "hour" | "minute">` names
    `enum Hour`, as `Rounding<"hour">` does.
  * `null` alone reads as an absent `Any`: `Any!`, or `Any?` inside
    another type.
  * A constructor's own type parameter, which the IR has no place for,
    reads as its default, its class or interface bound, or `Any`.
  * An arm of a union that is a type parameter, or names one, reads as
    `Any` there (`Cell<T>` as `Cell<Any>`), since an enum has no type
    parameters to carry it. Arms that then read the same are one, and a
    union left with one arm is that arm.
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
    string; seal: never }` has `set label` and no `new`.
  * An index signature keyed by neither string nor number.
  * Construct signatures returning anything but a class or interface:
    the value keeps its getter.
  * An unevaluated TS `enum`.
  * A parent of a class after [the class it
    extends](#a-classs-parents) that is a class too, and one that is an
    interface of a `with` lib.
  * A parent that is an alias of a union, which names an enum, or no
    declaration where it has type parameters: `type B<T> = A<T> & { x: T
    }` over `type A<T> = T | string` is an interface of `x` alone.
  * The methods, statics and constructors of an interface that nothing
    but a `keyof` or an index names, a [`type interface`](#reach):
    `` `Api`: nothing but a `keyof` or an index names it, so it is a
    `type interface` without its `fetch` and `close`; `--root Api`
    keeps it whole ``.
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
    declaration. Any other value named as an alias is renamed (below),
    as is this one where the alias has no declaration.

  A dropped member, property, index signature, construct signature or
  call signature has no declaration in the IR. An overload set of which only some were
  dropped keeps the rest.
* **Requiring nothing**
  * A dictionary whose constructors IR.md §7 leaves open keeps
    `@js(object) new()`, the empty object, and each required property
    stays a setter. The warning names the dictionary and the reason:
    * a required property keyed by a symbol (`[Symbol.iterator]`), which
      no field of a fill names. One named by a string that is no
      identifier (`"content-type"`) is a parameter
      ([IR.md §7](IR.md#object-constructors));
    * a required property whose setter writes what its getter doesn't
      read (`get style(): CSSStyleDeclaration` beside `set style(cssText:
      string)`);
    * a parent that isn't an interface of the input (a lib type, a
      union alias), or one given fewer type arguments than it takes. `Record<string, V>` and `Record<number, V>` are index
      signatures alone and no such parent; a `Record` over other keys
      (`Record<"a" | "b", V>`) is one;
    * a discriminated union with two discriminants, or two constructors
      that would share a key: branches of `kind: "a-b"` and `kind: "a b"`,
      both `new aB()`, or a property of two literals beside arms written
      apart (`v: A | B | "x" | 1`), each a constant of its own `new()`.
* **Declared nowhere**
  * A name nothing declares is an empty class, as a lib type no `with`
    lib declares is: `declare function open(s: Secret): void` with no
    `Secret` gives `class Secret {}`. Nothing declares it when it's
    neither in the input, nor in a `with` lib, nor one of the built-in
    lib types (the js-sys globals, the web platform defaults, the
    iteration interfaces), so a type of a package whose `.d.ts` isn't an
    input is one, and so is a lib type outside those (`WeakRef`).
    The warning names it once, not at each use, and only where the IR
    comes to declare the class: nothing in the IR tells it from one the
    input declares.
* **Renamed**
  * Overloads whose keys collide, and a parameter repeating an earlier
    one's name.
  * A value named as a type of its scope, without a warning, as its JS
    name is kept. TypeScript keeps types and values in separate
    namespaces, and the IR has one (IR.md §4), so `declare const
    Cloudflare: Cloudflare` beside `interface Cloudflare` is the getter
    `cloudflare`, `@js(name = "Cloudflare")`: the name in lower camel
    case (`URL` is `url`), numbered where a type or namespace of the
    scope has it, or a value [its words](#names-of-the-same-words)
    (`env2`). A `var`'s getter and setter take one name.
    A function the module provides (`--provides`) is renamed the same
    way, and is still exported to JS under its own name.
* **Read as another arm**
  * A payload enum with arms the bridge tests the same way, such as two
    interfaces (any object), two numbers, two arrays or two tuples of one
    length: reading one, the first of them in discrimination order takes
    every value of the others (IR.md §8). An interface that declares a
    required property of a literal type (`kind: "ok"`) is tested by it
    (`@js(instance = ...)`, IR.md §4), so two of them are only reported
    when they declare the same literals. An array ahead of a tuple is
    reported with it, as it takes the tuple too. So is a class with an
    interface that extends it and [adds no required
    property](#an-interface-told-from-what-it-extends), whose values are all
    instances of the class: `Solid | Shape`, with `interface Solid extends
    Shape {}`, reads each as `Shape`. The warning is located
    at each member that reads the enum, by its key
    (`` `RequestInit#get:body()` ``), and names the result or the
    parameter, the enum, the arms and the test they share. A JS value is
    read into an import's result, a getter's included, an export's
    parameter, the arguments of a callback JS calls and the result of one
    JS provides, also through `T?`, `arr<T>`, a tuple, `future<T>` and
    the payloads of an enum read there. A parameter or setter that only
    writes the enum isn't reported. Nor, yet, is an enum read as the type
    argument of a class or interface (`Map<Str, E>`).
  * A payload enum with an arm whose test has an alternative that an arm
    listed ahead of it takes: over `interface EasyInputMessage { role:
    "user" }` and `interface ResponseInputItemMessage { role: "user" |
    "assistant" }`, `EasyInputMessage` is the narrower and is listed
    first, so of the second's `[role = "user"] | [role = "assistant"]`
    only an assistant's message is read as it: ``the result reads
    `ResponseInputItemMessage | EasyInputMessage`, whose arm
    `ResponseInputItemMessage` reads as `EasyInputMessage` where its
    `role` is "user"``. It is reported where the arms above are, once
    for each such alternative, unless the earlier arm is [told from
    it](#an-arm-told-from-a-later-one) by the kind of a property, which
    here none is: both declare `role` alone. Both warnings are read off
    the enum as the IR declares it, its arms in the order and under the
    tests it has there, so an alternative is reported exactly where the
    arm ahead of it has no test that tells it. So is an interface's arm that is listed
    after a class or interface it extends, in a union of union aliases
    that no order lists it first in: each of its values is that one's,
    whatever its own test names. An arm whose own test doesn't describe
    the values an earlier arm takes isn't: an interface after one [told
    from it](#an-interface-told-from-what-it-extends), a class after an
    interface that extends it, `[x]` after `[x, y]`. Nor, yet, is an
    alternative of an arm of a union alias named in the union, which
    an arm of the union listed ahead of the alias takes: [the alias's
    arms are compared with each other alone](#an-arm-told-from-a-later-one).
  * A union of two union aliases that each hold an arm the other's would
    take, such as an interface in each beside a class in the other. A
    nested enum's arms are tested in its place (IR.md §8), so neither
    enum can go first: the union is listed as written, and the first
    enum's interface reads the second's class. The warning is located at
    the enum, and names the two arms.
