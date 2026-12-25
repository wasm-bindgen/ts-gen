# The ts-gen IR and the `tw` bridge ABI

The IR describes a JS API as a set of imports with Wasm-level types, so that
a language can bind it without knowing TypeScript. A separate pipeline, the
**bridge**, implements those imports on top of JS. This document specifies
the IR text format, the wire ABI between a language module and the bridge,
and the behaviour the bridge guarantees towards JS.

Deferred features are listed in [Future work](#22-future-work), and open
questions in [Open items](#open-items).

## Contents

1. [Framing](#1-framing)
2. [Lexical structure](#2-lexical-structure)
3. [Types](#3-types)
4. [Names and containers](#4-names-and-containers)
5. [Modules and import modules](#5-modules-and-import-modules)
6. [Members and keys](#6-members-and-keys)
7. [Overloads and the `@js` call DSL](#7-overloads-and-the-js-call-dsl)
8. [Enums](#8-enums)
9. [Nullability](#9-nullability)
10. [Primitives and validation](#10-primitives-and-validation)
11. [Sequences and memory](#11-sequences-and-memory)
12. [Profiles](#12-profiles)
13. [Boxes, reference wire types and generics](#13-boxes-reference-wire-types-and-generics)
14. [Handles](#14-handles)
15. [Exceptions](#15-exceptions)
16. [Async](#16-async)
17. [Exports](#17-exports)
18. [Callbacks](#18-callbacks)
19. [The `tw` protocol](#19-the-tw-protocol)
20. [End-to-end example](#20-end-to-end-example)
21. [Grammar](#21-grammar)
22. [Future work](#22-future-work)
23. [Open items](#open-items)

## 1. Framing

### Two ABIs

* The **bridge ABI** sits between the language module and the bridge (Wasm
  to Wasm). It's made of Wasm values: scalars, `(ptr, len)` descriptors, GC
  arrays and structs, `externref` and `anyref`. The IR's pure layer
  describes it.
* The **JS ABI** sits between the bridge and JS. It's defined by each type's
  JS representation plus `@js(...)` attributes.

The bridge converts between the two. What comes from JS is validated,
unless the profile trusts it (§10).

**Invariant:** remove every `@js(...)` and what's left is exactly the bridge
ABI. `@js` never changes an import name or a wire type. Semantic attributes
(`@fallback`, `@once`) stay, because they change bridge ABI behaviour.
Generators may read `@js` as facts about JS (Kotlin properties, Rust
nullable carriers), but they never need it to produce a correct call.
`@feature` and `@deprecated` ([§4](#features-and-deprecation)) state
neither ABI: a binding with them and one without make the same calls.

The bridge ABI is meant to stand on its own: a host without JS could
implement the same imports.

### Two tag levels

* **TypeScript → IR:** tags in `.d.ts` comments, or producer configuration,
  steer the producer. For example, `@tw-abi u16` on a `number`, `nullish`,
  `@throws`. They never appear in the IR.
* **The IR** has types and `@js(...)` only. There are no ABI attributes:
  `u16` is just a type.

### Producers, bridges and generators

* **The producer** (ts-gen) writes one canonical IR per `.d.ts`. It
  declares what the `.d.ts` declares, and the enum of each union the
  source writes ([§8](#unions)). A type it makes up, the empty class of a
  lib type no `with` lib declares, is declared only where the IR names
  it: by a member, or by a declaration that is itself there.
* **Language generators** read the IR and write bindings. A name of the
  IR is canonical, in JS style ([§4](#4-names-and-containers)), and a
  generator's one change to it is its language's spelling of it: its
  words recased, and escaping.
* **The bridge generator** reads the IR, a [profile](#12-profiles), and the
  compiled language module's imports and exports. It writes the bridge: a
  Wasm module, plus ESM JS glue for the JS ABI.

Example. The IR

```ts
ir 1;
class Request {
  get url(): str;
}
```

makes the language import `("tw:js/global", "Request#get:url()")`:

* linear profile: `(param externref) (result i32 i32)`;
* GC profile, `gc` string carrier: `(param externref) (result (ref $str))`.

In JS the bridge reads `request.url`, checks `typeof === "string"`, and
copies the string into the language's carrier.

## 2. Lexical structure

* The file is UTF-8 and starts with the header `ir 1;`. A reader rejects a
  missing header or any other version.
* `//` starts a comment that runs to the end of the line. `///` starts a doc
  line (`////` is an ordinary comment). Consecutive doc lines, each with
  `///` and one following space removed, are joined with `\n` and become the
  doc of the next declaration, member or enum arm.
* An identifier is a letter, `_` or `$`, followed by letters, digits, `_` or
  `$` (Unicode letters and digits included). A name that isn't an identifier
  is written as a string: `get "content-type"(): str;`.
* Strings are `"..."`, with the escapes `\"`, `\\`, `\n`, `\r`, `\t` and
  `\u{h+}`.
* Number literals are decimal, optionally negative. One with a fraction
  or an exponent (`0.5`, `-2.5e-7`, `1e21`) is a number that is no safe
  integer, and any other is an integer: `1.0` is an error, written `1`.
* Keywords are contextual: `ir lib with namespace class interface struct enum
  extends implements static get set new const export module throws mut fn as in`. A keyword is still a name
  where a name is expected: `get(name: str)` is a method named `get`.
* **Built-in type names** are reserved: `unit`, `never`, `bool`, `i8`, `u8`,
  `i16`, `u16`, `i32`, `u32`, `i53`, `u53`, `i64`, `u64`, `f16`, `f32`,
  `f64`, `bigint`, `str`, `buffer`, `arr`, `future`, `fn`, `Any`, `err`, the boxes
  (`Bool`, `I8` … `F64`, `BigInt`, `Str`, `Unit`, `Vec`, `Arr`, `Tuple`).
  * A user declaration with one of these names is written under an escaped
    name, with `@js(name = "...")` carrying the JS name: `@js(name = "List")
    class List_ {}`. The producer escapes keywords the same way.
* Attributes go before a declaration, member or arm, on the line before or
  inline (`@js("GET") Get;`). Several `@js(...)` on one node are one entry
  list:
  * `@js(...)` (see [§7](#7-overloads-and-the-js-call-dsl));
  * `@fallback` ([§8](#8-enums));
  * `@once` ([§14](#14-handles));
  * `@feature("...")` and `@deprecated`
    ([§4](#features-and-deprecation)).

## 3. Types

### Built-in types

Lowercase types are **unboxed**: the bridge converts them into the
language's own representation. The matching uppercase type is the **box**:
an opaque value the bridge hasn't converted
([§13](#13-boxes-reference-wire-types-and-generics)).

| type | box | JS value | notes |
|---|---|---|---|
| `unit` | `Unit` | `undefined` | no wire values; a result's "no result" |
| `never` | — | — | results only: the call never returns normally, or the future never resolves; as a future's `E`, the future never rejects |
| `bool` | `Bool` | boolean | |
| `i8` `u8` `i16` `u16` `i32` `u32` | `I8` … `U32` | number | |
| `i53` `u53` | `I53` `U53` | number (safe integer) | |
| `i64` `u64` | `I64` `U64` | bigint (number also accepted incoming) | |
| `bigint` | `BigInt` | bigint | arbitrary precision ([§11](#11-sequences-and-memory)); std's `BigInt` is its box |
| `f16` `f32` `f64` | `F16` `F32` `F64` | number | |
| `str` | `Str` | string | |
| `T[]` | `Vec<T>` | typed array | `T` is a typed-array element type |
| `arr<T>` | `Arr<T>` | Array | any element type |
| `buffer` | — | `ArrayBuffer` or any view of one | its bytes ([§11](#11-sequences-and-memory)) |
| `(A, B, …)` | `Tuple<A, B, …>` | fixed-length Array | `(A,)` is a one-tuple; `()` is invalid |
| `enum` path | itself, as a type argument | per arm | the box is the arm's host value ([§13](#13-boxes-reference-wire-types-and-generics)) |
| `A \| B \| …` | itself, as a type argument | per arm | a union: an enum without a declaration ([§8](#unions)) |
| class or interface path | itself | the object | always a reference |
| struct path | itself, as a type argument | plain object | its fields, by value ([§4](#structs)) |
| `Any` | — | any JS value, `null` and `undefined` included ([§9](#9-nullability)) | |
| std `Symbol` | itself | symbol | a class the bridge tests with `typeof === "symbol"`, not `instanceof` |
| `future<T>`, `future<T, E>`, `future<T, never>` | — | Promise | [§16](#16-async) |
| `fn(A, …) -> R throws E`, `fn(A, ...arr<T>)` | — | function | [§18](#18-callbacks) |
| `*T[]`, `*mut T[]`, `*buffer` | — | typed array | the language's storage lent for the call, to read or to write; import parameters only ([§11](#11-sequences-and-memory)) |
| type parameter `T` | — | per instantiation | [§13](#13-boxes-reference-wire-types-and-generics) |
| associated type | — | per instantiation | [§13](#13-boxes-reference-wire-types-and-generics) |

* A type other than `unit` and `never` takes the JS empties
  ([§9](#9-nullability)): `T?` is a `T`, or `null` or `undefined` as one
  absence; `T!` is a `T` or `null`; and `T?!` is a `T`, `null` or
  `undefined`, the two apart. Each is written once, `?` first, so `T??`,
  `T!!` and `T!?` are invalid.
* `unit` is allowed in any position (`Pair<unit, Str>`, `x: unit`), except
  as an array element (`arr<unit>` is invalid). It has no wire values. JS →
  Wasm a `unit` value is ignored, not checked, since a TS `() => void`
  callback may return anything. Wasm → JS it's `undefined`. Its box `Unit`
  is always `undefined`, so boxing gives `undefined` and unboxing ignores
  the value.
* `never` is a member's or a function type's result, or a `future`'s `T`,
  and a validation error anywhere else. Its wire has no results. If the JS
  call returns anyway, the bridge throws a `TypeError`, which a `throws`
  member reads as its enum's arm (§15). If a `future<never>` resolves, the
  bridge rejects it with a `TypeError` instead. Generators map it to their bottom type (Rust `!`, Kotlin
  `Nothing`), or to `unit` with the bridge's check standing in for it.
* `never` is also a `future`'s `E`, and no other error: `future<T, never>`
  never rejects, and `throws never` is a validation error. The bridge has
  no check for it, as a rejection is already an error to read: the future
  is a `future<T>` to the bridge ([§16](#16-async)), and one that rejects
  anyway is rejected, with `err` reading what it rejected with. A
  generator gives the language no error for it (Rust's `async fn f() -> T`,
  which panics if it rejects), or `err`'s, as for `future<T>`.
* Box names avoid the JS lib classes, so the lib's `String`, `Array`,
  `Number` and `Boolean` stay ordinary classes, with identity and methods.

### Postfix operators and precedence

* `?`, `!` and `[]` are postfix, and apply left to right:
  * `u8[]?` is a nullable typed array;
  * `str?!` is `(str?)!`;
  * `arr<str?>` is an array of nullable strings, and `arr<str>?` a
    nullable array.
* A function type's result extends as far right as it can, so `fn(Event) ->
  str?` returns `str?`. A nullable function type with a result needs
  parentheses: `(fn(Event) -> str)?`. `fn(Event)?` (with no arrow) is a
  nullable function.
* There is no union type. A value of one of several types is of the
  `enum` that declares them ([§8](#unions)), and a `|` in type position
  is a validation error.
* `(T)` groups. `(T,)` is a one-tuple.
* `*` and `*mut` are prefixes that apply only to a whole `T[]`, and to
  nothing else: `*u8[]` is a view, not an array of pointers, and `*u8` is a
  syntax error. `*buffer` is the one other view.

* A view takes one `?`: `*T[]?`, `*mut T[]?` and `*buffer?` use the `T[]?`
  encoding ([§11](#11-sequences-and-memory)), and an absent one has nothing
  to view or write back.

### Canonical spelling

Keys (§6) and protocol names (§19) print types in canonical form:

* no spaces, so that every key and protocol name is a Wasm name any
  toolchain can write (Go's `//go:wasmimport` takes no space, nor an empty
  name). A view writes `*mut:` for the text's `*mut `, a function type
  `|throws:E` for its ` throws E`, and a quoted name writes a space as
  `\u{20}`. The text format reads this spelling too;
* paths are dotted;
* type arguments are comma-separated;
* `->` is written without spaces;
* a type declared inside a `module` block is always qualified by its quoted
  module spec, `"spec".Name`. Global types stay bare. So
  `Buffer#concat("node:buffer".Buffer)` and `Buffer#concat(Buffer)` never
  collide;
* a type parameter or associated type keeps its name;
* empties are written `?` then `!`, as they apply through aliases
  ([§9](#9-nullability)): `M!` over `type M = Foo?` is `Foo?!`.

* the built-in error enum is explicit after `throws` (`|throws:err`), and
  implicit in `future` (`future<T, err>` is `future<T>`), where `never`
  is written (`future<T,never>`);
* a rest parameter is written `...arr<T>`, with no space after `...`
  (`fn(str,...arr<f64>)`);
* a function type omits a `unit` result unless it has `throws`
  (`fn(Event)`, `fn(Event)->unit|throws:err`);
* a function-typed operand of `?` or `[]` whose tail would absorb the
  operator is parenthesized (`(fn(Event)->str)?`), as is the element of
  `*` or `*mut` that isn't a primary type (`*(u8?)[]`);
* an enum is spelled by its path, as a class is (`send(Body)`).

Examples: `Map<Str,f64>`, `arr<(u32,str)>`, `fn(f64,u32)->Str`,
`*mut:u8[]`, `fn(Event)->unit|throws:KvError`, `get:"a\u{20}b"()`.

### Type aliases

`type Name<T, U = D> = type;` names a type, in any container (§4). A
reference gives the alias's arguments, or leaves trailing ones with
defaults out (`Next<f64>`), and resolves as any type path does.

```ts
class Event {}
type Handler = fn(Event);
type Next<T> = fn(Next<T>, T) -> T;
on(h: Handler);
next(n: Next<f64>);
```

Aliases are transparent: the canonical spelling of a reference is the
spelling of the alias's type with the arguments in place, so renaming an
alias never changes a key or a protocol name. The one exception is a
**back-edge**, a reference to an alias reached while spelling that same
alias's expansion. It spells as its path and canonical arguments, and its
expansion stops there:

* `on(h: Handler)` has the key `on(fn(Event))`;
* `next(n: Next<f64>)` has the key `next(fn(Next<f64>,f64)->f64)`, and the
  trampoline for `Next<f64>` is `tw:call:fn(Next<f64>,f64)->f64`.

Which references are back-edges depends on where the spelling starts, so
a type is spelled from its reference, never from an expansion. In
`fn(Next<f64>,f64)->f64` above, the parameter `Next<f64>` spelled on its
own is `fn(Next<f64>,f64)->f64` again. The bridge and the generators name
a nested function value by its own spelling that way, so a recursive
callback has one trampoline.

An alias's type is valid in any position: not `never` or a view.
Recursion passes through a type constructor, and every
recursive alias is a function type, since a back-edge lays out only as a
function value (§10). These are validation errors:

* `type A = A`, `type A = A?` and `type A = B; type B = A`, with no
  constructor between;
* `type Tree = arr<Tree>`, `type A = fn(A)?` and, in
  `type A = fn(B); type B = arr<A>`, `B`: recursive but not a function
  type;
* `Next<T>` outside an alias, with `T` a type parameter of the member or
  class: its back-edge has no canonical spelling to name a trampoline by.

A back-edge may give the alias other arguments than its reference did,
and the recursion is valid IR either way:

* it **cycles** when it comes back to arguments it has had:
  `type Flip<A, B> = fn(Flip<B, A>);` reaches `Flip<f64, str>` and
  `Flip<str, f64>`, and no others;
* it **grows** when it doesn't: `type Grow<T> = fn(Grow<arr<T>>);`
  reaches `Grow<arr<f64>>` from `Grow<f64>`, then `Grow<arr<arr<f64>>>`,
  each a function type of its own, without end.

The declarations say which. Take each reference, written in the type of
a recursive alias, to an alias of the same recursion: itself, or one it
reaches and is reached by. Expand the other aliases its arguments name.
A type parameter `P` of the alias the reference is written in **feeds**
the parameter `Q` of the alias it names when `P` appears in the argument
given for `Q`, or in the default that stands for it. It feeds it
**nested** when it appears there inside another type: an array, a tuple,
a function type or a type argument. An argument that is `P`
itself, under any empties, isn't nested. The recursion, every alias of
it, grows when a chain of feeds leads from a parameter back to itself,
and one of them is nested:

| aliases | feeds | |
|---|---|---|
| `type Flip<A, B> = fn(Flip<B, A>);` | `A` → `B`, `B` → `A` | cycles |
| `type Grow<T> = fn(Grow<arr<T>>);` | `T` → `T`, nested | grows |
| `type Id<X> = X; type Same<T> = fn(Same<Id<T>>);` | `T` → `T` | cycles |
| `type Swap<T, U> = fn(Swap<U, arr<T>>);` | `T` → `U`, nested; `U` → `T` | grows |
| `type Fix<T> = fn(Fix<arr<f64>>);` | none | cycles |

A key is finite in both: it spells a back-edge by its path and arguments
and stops there, so `grow(g: Grow<f64>)` is `grow(fn(Grow<arr<f64>>))`.
What has no end is the function types a value of a growing alias
reaches, each with operations of its own (§18). Each is finite, so only
listing them all is not: a layout stops at the back-edge, which stands
for one function type whatever its arguments
([§13](#recursion-that-grows)).

The producer declares every TypeScript alias where it's written, with its
parameters and their defaults: `type Id = string` is `type Id = str;`, and
`type Pair<A, B = string> = [A, B]` is `type Pair<A, B = str> = (A, B);`.
A use names a function alias (`on(h: Handler)`), and reads through any
other, writing the alias's type with the arguments in place, so
`list(): Id[]` stays `list(): arr<str>`. A recursive alias that isn't a
function type reads `Any` where it recurs: `type Tree = Tree[]` is
`type Tree = arr<Any>;`.

An alias of a union declares no alias: it is the union's enum, under the
alias's name ([§8](#unions)). `type Body = string | Blob` is
`enum Body { Str(str); Blob(Blob); }`, and a use names it
(`send(body: Body)`, with the key `send(Body)`). One that joins into a
type is an alias of that type
(`type Bytes = ArrayBuffer | ArrayBufferView` is `type Bytes = buffer;`).
The enum states the arms alone, and each use its empties:
`type Body = string | Blob | null` is the same `enum Body`, and a use of
it is `Body!`. An enum has no type parameters, so a union alias that has
them declares nothing of its name, and each use is the enum of its
arguments (LOWERING.md: Declared and named).

The declaration is all an alias adds to the IR, so the producer reports,
and leaves out, an alias:

* whose type has no IR form (a conditional type) or holds no value
  (`never`, `void`);
* whose type would add a lib type's stub that no use declares, or names
  an alias that is left out;
* whose name another declaration has.

An alias is a type alone: a `module` block's export list names it, and
a namespace of aliases alone, as a type export (§5). Where a declared
alias shadows a name (§4), a path to the outer declaration is written
qualified or rooted, as past any other declaration.

Outside a `module` block no list names the exports, so there the producer
declares a type exported under another name as an alias of that name,
with the type's parameters: at the root for a file read as a script, and
in the namespace for one a namespace exports. `export { Writable as
WritableStream }` beside `interface Writable` is `type WritableStream =
Writable;`, and `export { Box as Kiste }` is `type Kiste<T> = Box<T>;`.
It is left out as a written alias is. A name exported as itself and a
value declare none: a namespace's function or variable is declared by
the name it is exported under, and its class states that as its JS name
(`@js(name = "Public") class Local`).

TypeScript doesn't bring an export's name into scope, and the alias
does. So where a namespace's `export { IRange as Range }` is `type Range
= IRange;` beside a global `Range`, a member of the namespace that names
the global writes it rooted: `at(r: .Range): IRange;`.

## 4. Names and containers

* A name is canonical, in JS style. A name that binds JS is the JS name,
  verbatim. A name the producer synthesizes is spelled in the same style:
  a type's or an arm's in upper camel case, a value's in lower camel
  case.
* A generator recases a name by its words, which the name alone gives. A
  character that is no letter or digit separates two (`deflate-raw`,
  `ELEMENT_NODE`). A word ends after a lowercase letter that a capital
  follows (`foo|Bar`), and before the last capital of a run that a
  lowercase letter follows (`XML|Http|Request`). A digit is of the word
  it follows (`Float32|Array`, `x1|Y`, and `X1Y` is one word).
  * A synthesized name joins parts, and the boundary between two is one
    its words have: a part in capitals is joined as its words in upper
    camel case, so `Node` and `ELEMENT_NODE` are `NodeElementNode`, where
    `NodeELEMENTNODE` would read as two words. The owner of what is named
    is a part as any other: `Ai_Cf_Model` and `messages` are
    `AiCfModelMessages`
    ([LOWERING.md](LOWERING.md#synthesized-names)).
  * A boundary shows where the word before it ends in a lowercase
    letter, digits after it or not, and where the word after it starts
    with a capital that a lowercase letter follows. Any other a name
    can't show, and its two words read as one:
    * a word that starts with a digit, with the word before it:
      `TEXTURE_2D` is `Texture2d`. A letter of no case is as a digit,
      and a word of such letters alone has no boundary after it either;
    * after a word that ends in a capital, digits after it or not
      (`WebGL`, `WebGL2`, and a word of one letter, a capital in the
      name), a word whose first letter no lowercase letter follows:
      * a word of one letter: `WebGL` and `x` are `WebGLX`, read `Web`,
        `GLX`;
      * a word that starts with two capitals: `WebGL` and `CSSRule` are
        `WebGLCSSRule`, read `Web`, `GLCSS`, `Rule`;
      * a word that starts with a letter and a digit: `"X-B3-TraceId"`
        is `XB3TraceId`, read `XB3`, `Trace`, `Id`, and the parameter of
        a property of that name `xb3TraceId`;
    * a part's first word from its next, where the first is one
      lowercase letter and so one of these once it is a capital: `sRGB`
      is `SRGB`, one word, as an arm and as a part (`WebGLSRGB`), where
      `eTag` is `ETag`, read `E`, `Tag`.
* Two names whose words are the same letters and digits, whatever their
  case and however they are divided, are one name to a generator that
  recases them: `GET`, `Get` and `get`, `innerHTML` and `InnerHtml`,
  `Get_2` and `Get2`. A name's key is its words in lowercase, joined,
  which every casing of it keeps.
  * A name that binds JS is as the source writes it, so two of one key
    may stand in one scope (`class URL` beside `class Url`, a property
    `innerHTML` beside `innerHtml`), and are a generator's to tell apart.
  * A synthesized declaration has the key of no other declaration of
    its scope, and a synthesized arm of no other arm of its enum. An arm
    takes the next number its enum has free, by key too, after its own
    spelling: `"GET" | "get" | "Get" | "g-e-t"` is `GET`, `Get2`, `Get3`,
    `GET4`. An arm of a number is that number, which nothing recases:
    `404` beside `"404"` is `404`, `N404`. A declaration takes its next
    name ([LOWERING.md](LOWERING.md#synthesized-names)).
* `@js(name = "...")` renames a single segment: the IR name is the escaped
  or synthesized name, and the JS name is the string. Dots are never allowed.
  Paths come from nesting.
* Within one container, a name is a type declaration (a class, interface,
  enum or type alias) or a value member (a getter, setter, function or
  constant), never both: a container declaring both is a validation
  error. A namespace is neither, and may share a type's name (below).
  * TypeScript keeps types and values in separate namespaces, so there
    one name can be both. The producer renames a value named as a type of
    its container to that name in lower camel case, and keeps the JS name:
    `declare const Cloudflare: Cloudflare` beside `interface Cloudflare`
    is `@js(name = "Cloudflare") get cloudflare(): Cloudflare;`, keyed
    `get:cloudflare()`. `URL` becomes `url`.
  * Where a type or a namespace of the container has the new name,
    another value has its key, or it is the name itself, it is numbered:
    `env2`, `env3`.
  * A getter and setter of one value take one name.
  * A function the language exports is renamed the same way, and JS sees
    its JS name: `@js(name = "Reply") export reply(text: str): Reply;` has
    the Wasm export name `reply(str)`, and is the JS export `Reply`.
  * A value named as a type alias is left out instead where both are one
    class: the alias's type is the class `C`, without type arguments, and
    the value's is `typeof C`. `type SVGMatrix = DOMMatrix` beside
    `declare var SVGMatrix: typeof DOMMatrix` is `type SVGMatrix =
    DOMMatrix;` alone: the alias names the class, and the value is that
    class under another name. Where the alias has no declaration (§3),
    the value keeps its getter and setter.

### Namespaces

`namespace a { namespace b { ... } }` forms the JS path `a.b`. A namespace
may merge with a function of the same name:

```ts
foo(): unit;
namespace foo {
  baz(): unit;
}
```

gives the imports `foo()` and `foo.baz()`. A class or enum merged with a
namespace folds the namespace's members into its statics.

A namespace has no export list: a type it exports under another name is
an alias in it (§3).

### Paths

A type path resolves lexically, where it's written:

* A one-segment path names a type parameter or associated type in scope
  first.
* Otherwise each enclosing container is tried from the innermost outwards:
  the namespaces, then the top level, then, inside a `module` block, the
  globals. `A.B` names the declaration whose full path is the container's
  path followed by `A.B`, at the first container that has one. So a nearer
  `A` shadows an outer one.
* `"spec".A.B` names `A.B` at the top level of that `module` block, from
  anywhere. The spec is always quoted: an unquoted `spec.A.B` is a
  lexical path through a namespace `spec`.
* `.A.B` is rooted: it names the global `A.B`, past any nearer declaration,
  inside a `module` block too.
* A lexical path of more than one segment can't start with a built-in type
  name (`str.X` would read as `str`); it's a validation error, written
  rooted (`.str.X`) or module-based (`"spec".str.X`) instead.

The producer writes a path that resolves at the use to the declaration the
source named: the plain name when nothing shadows it, otherwise the
shortest qualified path that resolves to it, otherwise the path based at
its `module` block or rooted.

### Classes and interfaces

* `class` is **nominal**. Every class gets the bridge-derived check
  `("tw:instanceof", "<path>")`, of type `(externref) -> i32`, which runs
  `value instanceof <path>`; one that throws (a proxy, a
  `Symbol.hasInstance`) reads as 0. Downcasting is that check followed by an
  unchecked cast in the language.
* `interface` is **structural**. It never gets a check, and casts to it are
  free and unchecked, unless it has an `instance` (below).
* A class **extends** one parent at most, and it is a class: its
  prototype chain, which `instanceof` follows. More than one, or an
  interface, is a validation error.
* A class **implements** interfaces, an ordered list: each of its values
  is one of each. An interface has no prototype to inherit from, so the
  class declares their members itself, as JS has them on the class's
  prototype.
  * A member is the property it is in JS: an instance member's JS name,
    or its well-known symbol (§6). For each one an interface it
    implements has, its own or that of anything the interface extends,
    the class has a member of that property, which it declares or a
    class it extends does. A class that has none is a validation error.
    A static and a constructor are the interface's alone.
  * An **optional** property is none the class must have: a method
    under `@js(optional)` ([§6](#6-members-and-keys)), or a getter that
    reads `T?`, as a property that isn't there reads. It is optional
    where any declaration of it is, an overload or a parent's.
  * The class's member is its own, of any form and types: an interface
    states that the property is there. So `implements` adds no member
    to a class, and a generator binds what the class declares.
  * `implements I<T>` names the interface at its arguments, which the
    class's members are written at: `get value(): str;` for `Box<Str>`'s
    `get value(): T;`.
* An interface **extends** classes and interfaces, an ordered list. It
  implements nothing.
* A parent an alias names is the declaration the alias is of, for its
  kind and for its members.
* Upcasting along `extends` and `implements` is free.
* `:` is only ever a type annotation or a carrier. It never means
  inheritance.

```ts
interface Body {
  text(): future<str>;
}

class Response extends Message implements Body {
  new(body: str);
  get status(): u16;
  text(): future<str>;
}
```

`Response` values are `externref`. `("tw:instanceof", "Response")` checks
them. Passing a `Response` where a `Message` or a `Body` is expected
needs no conversion, and `text` is `Response`'s own.

```ts invalid
interface Body {
  text(): future<str>;
}

class Response implements Body {
  get status(): u16;
}
```

### Type interfaces

`type interface` declares an interface that no value is one of: a map,
which signatures read for its keys and for what its properties are typed
([§13](#keys)), and name nowhere a value crosses.

```ts
class Event {}
class MessageEvent extends Event {}
type interface SocketEventMap {
  get message(): MessageEvent;
  get close(): Event;
}
class Socket {
  on<Type in keyof SocketEventMap>(type: Type, handler: fn(SocketEventMap[Type] = Event));
}
```

* Its members are its properties: instance getters, and the `@js(index)`
  reader of an open map. A setter, a method, a constructor, a static, an
  associated type and an `instance` are validation errors, and so is
  `type` on a class.
* Nothing of it binds. Its getters have no key and no import
  ([§6](#6-members-and-keys)), and it has no test and no cast: a getter
  states a property's name and type, which `keyof` and an index read.
* It extends interfaces, whose properties are its own too, and only a
  `type interface` extends one.
* It is named as a map: the `M` of `K in keyof M` and of `M[K]`, and a
  parent of a `type interface`. A type argument is named as its
  parameter is, so `Socket<SocketEventMap>` names a map where `Socket<M>`
  only keys and indexes `M`, and an alias is named as the type it stands
  for. A declaration that passes its parameter on names it as what it
  is passed to does, and one whose parameter nothing names, round
  whatever declarations pass it to each other, says nothing of its
  argument: no value the IR states crosses as it. A parameter's bound
  and default are named as the parameter is, and those of a signature's
  own parameter as a value's besides: a value of what a call infers it
  to be crosses.
* Named where a value crosses, it is a validation error: a parameter, a
  result, a property, an element, a payload, a struct's field, a parent
  of a class or of an interface a value is one of, and the type an index
  states (`M[K] = T`), in a member of any declaration but a `type
  interface`. What an
  index reads are values, so the types of a `type interface`'s
  properties are held to this where an index names it.
* A lib's `type interface` is one to every IR that names it
  ([§5](#lib-irs)).
* `@feature` and `@deprecated` state what they do of any declaration
  ([Features and deprecation](#features-and-deprecation)).

A producer states it of an interface that its source names only as a
map ([LOWERING.md](LOWERING.md#reach)), and answers for what the source
names that the IR doesn't state: the IR is held to what it states. It
may state none ([`--no-type-interfaces`](LOWERING.md#stating-none)): an
`interface` is valid wherever a `type interface` is named. A
generator declares of it what its language needs to name the map: no
constructor, no property and no conversion.

```ts invalid
class Event {}
type interface SocketEventMap {
  get close(): Event;
}
class Socket {
  maps(): SocketEventMap;
}
```

### Structs

`struct Name { field: T; … }` declares a **record**: a plain JS object
that crosses by value, as a tuple does. A class or interface path is a
reference to the object, and a struct path is a copy of its fields, each
converted into the language's own representation.

```ts
struct Point {
  x: f64;
  y: f64;
  label: str?;
}
class Canvas {
  draw(p: Point): Point;
  path(): arr<Point>;
}
```

* **A field is a property, by its JS name**, quoted where that is no
  identifier (`"content-type": str;`). The fields are ordered, each name
  is declared once, and a struct has at least one.
* **On the wire a struct is the tuple of its fields' types**, in the order
  declared ([§11](#tuples-in-direct-positions)): `Point` is laid out as
  `(f64, f64, str?)` in every position and under every profile, so
  `draw` takes `(f64, f64, ptr, len)` in linear memory, `Point?` leads
  with an `i32 present`, and `arr<Point>` is strided as `arr<(f64, f64,
  str?)>` is. Only the JS value differs: an object of the fields, where a
  tuple's is an array of the elements.
* **Language → JS** the bridge makes a new plain object and sets each
  field, in order, as a property of its own. A field whose value is
  `undefined` isn't created, so an absent `label` leaves the property
  out, and an absent `T!` is the `null` its field holds
  ([§9](#9-nullability)). JS enumerates a property named by an integer
  before the others, whatever order they are set in.
* **JS → language** the value is an object, and each field is read once,
  in order (`v.x`, `v.y`, `v.label`), and converted as its type is.
  Validated (§10), a value that is no object, or `null`, is a
  `TypeError`, as is a field its type doesn't take. A property the
  struct doesn't declare isn't read.
  * A field is read as any property is, an inherited one too, so one
    named for a property of `Object.prototype` (`constructor`,
    `toString`) is never absent on a plain object.
  * Trusted (§10), nothing is tested: a value that is no object reads
    each field as `undefined`, and `null` or `undefined` throws as the
    read does.
* **Under the `host` array carrier an element's fields are JS values**,
  as a tuple's are ([§12](#12-profiles)): each element is a fresh object
  of the declared fields alone, and an empty stays the one it is, so a
  `label` read as `null` is `null` in the language's array, and where
  it's written back.
* **A struct has no identity.** Each crossing is a fresh copy, at every
  depth, so what the language writes to a field never reaches the JS
  object it was read from. A value read through a getter is read then,
  once.
* **It is nominal in the IR and structural in JS.** A key and a protocol
  name spell it by its path, as an enum's (`Canvas#draw(Point)`), and two
  structs of the same fields are two types. JS has no check for it: any
  object with the fields is one.
* **A field's type is any type a tuple's element is**: not `never`, a
  view or a literal type.
* **A struct doesn't reach itself.** A field's type that reaches the
  struct has no layout, and is a validation error, through whatever is
  laid out with it: an `arr<T>` or a tuple, their boxes `Arr<T>` and
  `Tuple<…>`, a `future`, a function type, an alias, an enum's payload
  or another struct. Only an argument of a class or interface, which is
  never laid out, names it freely: `struct Node { next: Box<Node>?; }`.
* **It is a type alone**, as an alias is: it has no type parameters, no
  parents, no members and no JS value, and a `module` block's export
  list names it as a type export (§5). It and each field take a doc
  comment, `@feature` and `@deprecated`
  ([§4](#features-and-deprecation)), and no `@js(...)`: a field's name
  is its JS property, and a struct has no JS name to state, so none is
  declared under a built-in type's name.
* **It is no map and has no test.** `K in keyof` it and an index of it
  (`Point["x"]`) are validation errors, itself or through an alias, and
  so is an `instance` test's path, or an error arm's `new`, that names
  one: it has no JS value to test or to construct.
* **As a type argument it is itself**, as an enum is: `Promise<Point>`,
  `Map<Str, Point>`. The box is the object, converted by
  `("tw:box", Point)` and `("tw:unbox", Point)`
  ([§13](#13-boxes-reference-wire-types-and-generics)).
* **As an arm's payload it is tested as an interface is** (§8): any
  object. It is read by value once the arm is taken.

### `instance`

`@js(instance = ...)` on a class or an interface is the test that a JS
value is one, in place of the test its kind gives it:

```ts
@js(instance = DOMException[name = "AbortError"])
interface AbortError extends DOMException {
  get name(): str;
}

@js(instance = [kind = "ok"])
interface Ok {
  get kind(): str;
}

@js(instance = [body, bodyUsed])
interface R2ObjectBody extends R2Object {
  get body(): ReadableStream;
  get bodyUsed(): bool;
}

@js(instance = [role = "user", content: arr])
interface Listed {
  get role(): str;
  get content(): arr<str>;
}
```

* The test is alternatives joined by `|`, and a value passes the first it
  passes. Each is a path, property predicates in brackets, or both:
  `value instanceof <path>`, then each predicate in order. A property with a
  literal is `value.<prop> === <literal>`, one with a kind
  (`<prop>: <kind>`) holds a value of that kind, and one with neither is
  `"<prop>" in value`: the property is there, on the value or its
  prototypes, whatever it holds. The three mix freely
  (`Shape[sides = 4, area, name: str]`). An alternative with no path takes
  any non-null object.
* A kind is one of the kinds of value an arm test tells
  ([§8](#8-enums)), and a property has one kind at most in an
  alternative, two there being a validation error:

  | kind | test of `value.<prop>` |
  |---|---|
  | `str` | `typeof === "string"` |
  | `f64` | `typeof === "number"`: any number, whatever scalar the property is declared as |
  | `bool` | `typeof === "boolean"` |
  | `bigint` | `typeof === "bigint"` |
  | `arr` | `Array.isArray`: an array or a tuple, of any elements and any length |
  | a path | `instanceof` the class |

  A kind's path names an IR class with no `instance`, or else a JS
  global. An interface, or a class with an `instance`, is a validation
  error there, as one test isn't nested in another; any other built-in
  word is a syntax error, and a class of a built-in's name is quoted
  (`at: "str"`). A property that is absent is `undefined`, of no kind, as
  `null` is, so a kind needs no test of presence beside it. A literal is
  of its kind, and a kind is there: a value that passes
  `[role = "user"]` passes `[role: str]`, and one that passes that
  passes `[role]`.
* A path names an IR class, tested by `instanceof` its JS value; a class or
  interface with an `instance`, tested by that, so a test is written in
  terms of another (`AbortError[code = 23]`); or else a JS global
  (`TypeError`, where no IR declares it). An interface with no `instance`
  has no JS value: named in a test it's a global too, and matches nothing.
  In its own `instance` a class names its JS value. Any other test written
  in terms of itself is a validation error.
* A class with no value at runtime ([§8](#8-enums)) heads a test as it is
  tested itself: a value check takes any object for it, and still reads
  the properties, and an arm test and `tw:instanceof` never match. A
  kind's class is the same: a value check takes any object as the
  property, and an arm test never matches.
* A property is read as written, by each alternative that reaches it,
  once for its literal or its kind: a read that throws (a proxy, a
  getter) throws from the conversion, except in an error arm's test, which then
  doesn't match ([§15](#15-exceptions)). A property that is only tested
  for being there isn't read, so no getter runs, and a proxy's `has` trap
  that throws is such a throw.
* It is the declaration's test wherever one is derived from the type: the
  `("tw:instanceof", "<path>")` check, which an interface with an `instance`
  has too; the value check of a result or argument
  ([§10](#10-primitives-and-validation)); and the arm test of an enum arm
  that holds it ([§8](#8-enums)), so an enum of interfaces is
  discriminated by their properties.
* An exported class ([§17](#17-exports)) has none: the language makes its
  instances.

The producer gives an `instance` to an interface that declares a required
property of a literal type (a string, a boolean or an integer), which is
what TypeScript narrows a union by. Its path is the first parent a value
can be tested as, a class or an interface that has an `instance`, and an
interface that only extends such an interface is tested as it. A property
of several literals makes an alternative of each, up to four in all, and
four such properties are read, a string before a boolean before a number
where there are more. A discriminated union of object types, which reads
as one interface, has an alternative of each branch, by the literal each
discriminator has there, up to four branches.

An interface with no such property that extends a class or an interface
is told from it by what it adds: its test is the presence of each
required property it declares that no class or interface it extends
does, up to four, in the order declared. A property is required when it
isn't optional and its type holds neither `null` nor `undefined`, which
`any`, `unknown`, a type parameter and a type the producer reads as `Any`
may; a method isn't one. So
`R2ObjectBody` above is `[body, bodyUsed]`, and `R2ObjectBody | R2Object`
reads a body as the interface and any other object as the `R2Object` it
extends, an interface with no `instance`. The test is the same over a
class: it names none, and the class's own arm, listed after it
([§8](#8-enums)), reads the class's other instances. It does name an
interface it extends that has an `instance`, the first of them, beside
a class or not: `interface Fatal extends Fail` adding `code` is
`Fail[code]`, as `interface Fatal extends Base, Fail` over a class
`Base` is. An interface that adds no required
property is tested as the interface it extends that has an `instance`,
or has none, and can't be told from what it extends ([§8](#8-enums)).
One that extends nothing has none either.

The producer writes a kind in no interface's test. It writes one on the
arm of an enum, where the arm's interface is told by it from a later
arm's ([§8](#8-enums)): what a property holds tells two types apart in
the union that reads them both, and says nothing of either alone.

### Features and deprecation

Two facts of a declaration that no generator can derive are stated on
it, on any declaration or member:

```ts
@feature("d1")
class D1Database {
  prepare(query: str): D1PreparedStatement;
  @deprecated("Use `prepare` and `run` instead.")
  exec(query: str): future<D1ExecResult>;
}

interface Env {}                 // no feature: part of every binding
```

* **`@feature("name")`** names a group of API the declaration is part
  of, which a binding can be built without: a set of bindings too large
  to compile whole is compiled as the features its user asks for.
  * A feature on a declaration covers everything in it: a class's
    members, a namespace's or a `module` block's declarations. One
    inside it adds to it, so `exec` under `@feature("exec")` above is
    part of `d1` and of `exec`, and is there when both are.
  * Several names are one list, as several `@js(...)` are:
    `@feature("a", "b")` is `@feature("a") @feature("b")`. A name is
    any string but the empty one, stated once on a declaration. What
    names a language takes for a feature is its generator's to say.
  * A declaration with no feature, in nothing that has one, is part of
    every binding.
  * The IR relates no two features, and doesn't require a declaration
    to have the features of what it names: a parent, an alias's target,
    a parameter's type. A generator that leaves a feature out leaves
    out what can't be stated without it, and says how
    (CONVENTIONS.md, "Features").
  * It goes on a declaration or a member: an enum's arm and an
    associated type are there with their enum and their class.
* **`@deprecated`**, or `@deprecated("note")`, says the declaration is
  one to stop using, with what to use instead. It goes on a declaration,
  a member or an enum's arm, once, and on one overload alone where the
  others aren't deprecated. A note is not empty. It covers nothing but
  what it is on: a deprecated class's members aren't deprecated, though
  a use of one names the class.

Neither changes a key, an import or a layout, and a generator may
ignore both. A feature of a lib IR's declaration is the lib's: the
bindings of an IR `with` it name the lib's own, which are built as
their crate, package or module is.

## 5. Modules and import modules

```ts
module "cloudflare:workers" {
  class DurableObject {
    new(ctx: DurableObjectState, env: Env);
    get ctx(): DurableObjectState;
  }
  export { DurableObject, DurableObject as default };
}
```

* A `module` block describes a JS module. Its export list names which
  declarations it exports, and under which names: its types as well as
  its values.
* An entry names what the block declares at its top level under that
  name, all of it:
  * the class, interface, enum, alias, struct or namespace of that IR name;
  * the members of that JS name: a function, the functions renamed apart
    from its overloads ([§6](#6-members-and-keys)), which that name names
    all of, and a value renamed beside a type of its name (§4);
  * the value a `@js(new = ...)` constructor runs (§6).

  So a type and the value of its name are one entry, as one export name
  is both in TypeScript: a class, a function merged with a namespace, or
  `interface Cloudflare` with `@js(name = "Cloudflare") get cloudflare()`,
  listed as `Cloudflare`. A declaration renamed (`@js(name = "H")
  interface H2`) is listed by its IR name: `H2 as H`.
* It's a validation error for an entry to name nothing, or for two
  entries to give one export name.
* Imports key on the **declaration**, never on an export name: an export
  name resolves to the declaration slot (ecma262 ResolveExport). The bridge
  reaches the slot through any export that names it.
* An entry exports the JS value of what it names, where that binds
  through one: a class, a function, a getter or setter, a namespace with
  such a member, and an interface or enum with a static or a constructor
  (other than `@js(object ...)` and `@js(new = ...)` ones). Anything else
  is a **type export**: an interface, an enum, an alias, a struct, or a
  namespace of those alone. A type export has no JS value, so
  it adds no key and no import, and the bridge never reads it. It says
  only that the module exports the type, and under which name.

  ```ts
  module "pc" {
    interface _Foo { get a(): f64; }
    interface Secret { get a(): f64; }
    enum Either { Foo(_Foo); Secret(Secret); }
    make(s: Secret): _Foo;
    export { _Foo as Foo, _Foo as Bar, Either, make };
  }
  ```

  * Several entries may name one declaration: it's declared once, and
    exported under each name. `default` is a name like another
    (`export { _Foo as default }`).
  * An interface whose constructor runs another value
    (`@js(new = Make) new(...)`) is a type export under its own name, and
    `Make` is the value's entry.
  * A namespace's entry exports everything in it, under the namespace's
    export name: `NS.Inner` is exported as a type by `NS`'s entry.
  * An entry gives its name to all it names, and each of them is exported
    as that name. A type exported under a name its value isn't exported
    under has no spelling: the producer leaves that type's name out.
* A declaration no entry names is **local** to the block (`Secret`). A
  path names it as it names any declaration: by its name inside the
  block, and `"pc".Secret` from outside, which the producer writes
  wherever a signature outside the block reaches it. A generator binding
  the module declares it without exporting it. A block without a list
  exports nothing.
* Only a `module` block has a list. A type the root or a namespace
  exports under another name is an alias there (§3).
* A local has no JS value, so it's reachable only through its instance
  members (`#`). It's a validation error for it to be a `class` (whose
  `("tw:instanceof", ...)` and result checks need the value), to have
  statics or constructors (other than `@js(object ...)` and
  `@js(new = ...)` ones), or to be a top-level member. The producer lowers
  such a type-only class as an `interface`.

### The import module field

A Wasm import is `(module, name)`. The name is the key ([§6](#6-members-and-keys)).
The module field is:

* the module specifier, for declarations inside a `module` block;
* `tw:js/global`, for ambient globals.

The IR's own identity never appears. Two `.d.ts` files declaring the global
`Request` describe the same JS object, so they produce the same import, and
the bridge dedups it.

Example:

| layer | import |
|---|---|
| language → bridge | `("cloudflare:workers", "DurableObject#get:ctx()")` |
| language → bridge | `("tw:js/global", "Request#get:url()")` |
| bridge → JS (ESM integration) | `("cloudflare:workers", "DurableObject")`, then a member get |
| bridge → JS (ESM integration) | `("tw:js/global", "Request")`, then a member get |

The module field is the same on both layers, unless the profile mangles
the language's ([§19](#mangled-names)). The bridge imports declaration
values using the Wasm ESM integration convention, and performs member gets
and receiver calls itself. Under ESM integration something must resolve
`tw:js/global`: either the bridge generator emits a shim
(`export const { Request, fetch } = globalThis`), or a host provides it
natively.

### Lib IRs

```ts
ir 1;
lib std;

class Date {
  getTime(): f64;
}
```

```ts
ir 1;
with std;

interface Event {
  get timeStamp(): Date;
}
```

* `lib name;` makes an IR a lib: declarations that other IRs share instead
  of each declaring their own. `std` is the JS standard library
  (`abi/std.tw`), produced from TypeScript's `lib.*.d.ts`.
* `with name;` resolves the IR's paths against the lib `name` too. The IR's
  own declarations come first, then each `with` lib's, in order. Tools are
  handed the lib IRs (`--with std.tw`). A `with` that no supplied lib
  satisfies is a validation error.
* A lib's declarations keep their own location, import module and keys. A
  reference to a lib type adds no imports to the referencing IR: the lib's
  own bindings provide its members (as js-sys does for Rust), and the same
  key from two IRs is one import.
* A lib's paths resolve in the lib's own scope, whichever IR reads it: its
  declarations first, then those of the libs its own `with` names. So an
  IR that declares a name its lib declares too shadows it for the IR's
  paths only. The lib's members, and what the lib's declarations are made
  of (an alias's type, an enum's arms and bases, a class's parents), name
  the lib's declaration, and lay out as they do without the IR's. A
  declaration's `@js(name = "...")` is likewise its own IR's.
* A lib's [`type interface`](#type-interfaces) is the lib's statement
  that none of its bindings has a value of it, and an IR that names it
  where a value crosses is invalid. A lib that is to give one out as a
  value declares it an `interface`.
* A generic lib declaration takes the type arguments its lib declares.
* A lib's enum is named by its path, as its classes are, and takes no
  type arguments. A union alias the lib's source writes over type
  parameters is so one enum, at their defaults
  ([§8](#unions)): std's `IteratorResult<T, TReturn = any>` is
  `enum IteratorResult { IteratorYieldResult(IteratorYieldResult<Any>);
  IteratorReturnResult(IteratorReturnResult<Any>); }`, and an IR against
  std writes `next(): IteratorResult`. A union the IR writes itself is
  the IR's own enum, whatever lib enum has its arms: only a path names a
  lib's.

## 6. Members and keys

### Member forms

| form | key | receiver |
|---|---|---|
| `f(...)` | `C#f(T,...)` | the instance |
| `static f(...)` | `C.f(T,...)` | none |
| `get p(): T` / `set p(v: T)` | `C#get:p()` / `C#set:p(T)` | the instance |
| `static get p()` / `static set p(v)` | `C.get:p()` / `C.set:p(T)` | none |
| `new(...)` | `C.new(T,...)` | none; the result is the enclosing type |
| `new name(...)` | `C.new:name(T,...)` | none |
| top-level `f(...)` | `f(T,...)`, `ns.f(T,...)` | none |
| top-level `get x(): T` / `set x(v)` | `get:x()`, `ns.set:x(T)` | none |
| `static const N: T = v` / top-level `const N: T = v` | none | none: it's no call |

* A key is the declaration's full path, then `#` (instance) or `.`
  (static), then the member name (with `get:`, `set:` or `new:` for those
  forms), then the canonical parameter types in parentheses. Each
  parameter type is spelled from its reference, with aliases expanded up
  to their back-edges ([§3](#type-aliases)). An enum is spelled by its
  path: `send(Body)`.
* Results and `throws` are not part of the key.
* A **rest parameter** is `...name: T`, the last parameter of a method, a
  function or a constructor, and a sequence (`arr<T>`, `Arr<T>` or `T[]`):
  JS takes its elements as the call's remaining arguments, and an export
  binds the remaining arguments into it (none binds an empty one). The wire
  is the sequence's. It's part of the key, spelled as a function type's
  rest parameter is ([§18](#18-callbacks)), so `log(...data: arr<Any>)` is
  `log(...arr<Any>)` and another member than `log(data: arr<Any>)`,
  `log(arr<Any>)`.
* `get`, `set` and `new` are mini-annotations: they tell generators what the
  member is, and generators may use or ignore them.
  * Kotlin folds a matching get/set pair into `var`, through the setter
    that takes what the getter reads.
* **A property is one field.** It has one getter and at most one
  setter, and the setter takes the getter's type, less the empties a
  setter doesn't take ([§9](#9-nullability)), so a value read is written
  back as it is. Setters don't overload: a second setter of one property,
  or one of another type than its getter's, is a validation error. A
  setter without parameters (a constant's, `@js(args = ...)`) writes no
  value of its own and is no field's: it may sit beside any getter, or
  beside a getter and setter method of its property.
* **A getter or setter method** reads or writes a property that isn't one
  field: `@js(getter) getClassList(): DOMTokenList;` and
  `@js(setter) setClassList(value: str);`, of the property
  `@js(name = "classList")` names, or else of the method's own name. A
  `getter` takes no parameters and a `setter` one, with no result. Each
  is a method, keyed as one (`Element#getClassList()`), static or not, or
  top-level. A producer writes an accessor pair as the two methods where
  the setter takes a value of another kind (`set classList(value: str)`
  beside `get classList(): DOMTokenList`), or without the `null` the
  getter reads; their names take the usual conflict numbering. A
  language may bind them as methods or as the property.
* `@js(optional) stop(): f64;`: an instance method an object needn't
  have, TypeScript's `stop?(): number`. It is a method as any other, and
  its call throws where the object has none; it says only that a class
  implementing its interface may be without it (§4). It's an import's
  method, of a class or an interface: a static, a constructor, an
  accessor, element access, an export and a top-level function are
  validation errors. A property needs no entry, as its type says the
  same: `get label(): str?`.
* `new name(...)` exists for constructors whose keys would otherwise collide
  (hidden constants, §7), and for the constructors of a discriminated
  union's branches ([§7](#object-constructors)).
* Top-level getters and setters are global values. Every read is live.
* **A constant member** is a value known when the bindings are generated,
  with its type stated: `static const ELEMENT_NODE: u16 = 1;`. It's never
  read: it has no key, no import and no bridge function, and a language
  binds it as a constant of its own.
  * Its type is a number scalar (`i8` … `u64`, `i53`, `u53`, `f16`, `f32`,
    `f64`), and its value a number ([§2](#2-lexical-structure)) that is
    exactly a value of that type: an integer in an integer type's range
    (the safe integers for `i53` and `u53`, and for `u64` those up to
    `2^63 - 1`, since an integer literal is an `i64`), and for a float any
    number it holds unrounded, so `0.5` is an `f32` and `0.1` isn't. Any
    other type or value is a validation error.
  * It's `static` in a class, an interface or an enum, and unmarked at the
    top level, in a namespace and in a `module` block, whose export list
    names it as any value (§5).
  * It takes no `@js(...)`, being no call, and no `export`, and an
    exported class or namespace holds none (§17): `export` marks what the
    language provides, and a constant is a value the IR states. Its IR
    name is its JS name, so a constant named as a type of its container
    (§4) has no form.
  * It states `@feature` and `@deprecated` as any member does
    ([§4](#features-and-deprecation)): `@feature("dom") @deprecated
    static const ELEMENT_NODE: u16 = 1;`.
  * It is the one property of its name: another constant, a getter or a
    setter of that JS name beside it, static as it is, is a validation
    error.

  ```ts
  class Node {
    static const ELEMENT_NODE: u16 = 1;
  }
  namespace GPUBufferUsage {
    const MAP_READ: f64 = 1;
  }
  const VERSION: f64 = 3;
  ```

  ```ts invalid
  const LIMIT: u8 = 256;
  ```
* `@js(object = { ... }) new(...)`: the bridge builds a plain object of
  those fields instead of calling `new C()`
  ([§7](#object-constructors)). It's how a dictionary interface is built,
  from the properties it requires. `@js(object) new()` is the empty
  object.
* `@js(new = a.b) new(...)`: the bridge runs `new a.b(...)`, constructing
  the JS value at that path instead of the class. The result is still the
  enclosing type. It's for constructor-shaped values
  (`declare const Wrap: { new <T>(value: T): Stub<T> }`), so it's allowed
  on an interface, and on a declaration a `module` block doesn't export
  (§5). The path is a JS value path, not an IR path: outside a `module`
  block its head is a global, and inside one its head is an export name.
  Construct signatures are overloads as usual. When a type is constructed
  through more than one value, the later ones are named
  (`@js(new = Wrap2) new wrap2(...)`).
* `@js(symbol = iterator) iterator()`: the member is the well-known symbol
  `Symbol.iterator`. It applies to methods, getters and setters, static or
  not (`@js(symbol = toStringTag) get toStringTag(): str;`). The IR name is
  the symbol's, renamed like any member when its key collides, and
  `symbol` excludes `name`. Only well-known symbols are supported.
* **Element access** is a method the producer names, with a key in
  place of a JS name: `@js(index) at(i: u32): T?` reads `o[i]`,
  `@js(index) setAt(i: u32, v: T)` writes `o[i] = v`, and
  `@js(delete) removeAt(i: u32)` is `delete o[i]`.
  * Which of the three a member is follows from its entry and its
    parameters: `index` with one parameter reads and with two writes,
    and `delete` has one parameter and no result. A read that returns
    nothing (`@js(index) touch(i: u32);`) is still a read, so a delete
    has an entry of its own. It never follows from the name, which is
    the producer's: a method of the access's parameters would share
    its key, so the producer names the access apart
    ([LOWERING.md](LOWERING.md#index-signatures)).
  * The key is the first parameter, of any type JS takes as a property
    key. A read of a key the object doesn't hold is `undefined`, so its
    result is nullable wherever that can happen.
  * Each is a method, keyed as one (`C#at(u32)`), and static where the
    access is of the class's own properties. Access by a number and by
    a string are overloads (`at(i: u32)`, `at(key: str)`), and a method
    of the name is another overload still (`at(index: i32)`).
  * The key stands where a JS name would and nothing is called, so
    `name`, `symbol`, `args` and `cancel` are excluded, and a write has
    no result, as a setter has none. It's an import's: an export, or an
    exported class's member, is a validation error.
  * Outside a class the object is the scope's: the globals, or a
    namespace's. A module's own scope is no object, so at the top of a
    `module` block it's a validation error.
  * `throws` is as on any method: a `Proxy`'s trap may throw, and in
    strict code `delete` throws where the property can't be deleted.
    Sloppy code leaves the property without a word.
  * No TypeScript declaration states a delete, so no `.d.ts` lowers to
    one: it is for a producer that knows of one, as of a WebIDL
    `deleter`.
* **Direct call** (`@js(call)`): an imported instance method on a class
  or interface that invokes its receiver directly as a JS function,
  `o(a, b)`, rather than looking up a named property (`o.call(a, b)`).
  * Used for TypeScript call signatures on hybrid callable interfaces
    (interfaces declaring call signatures alongside other members,
    `extends`, or multiple call signatures).
  * The IR name is the producer's (conventionally `call`), and `call`
    excludes `name`, `symbol`, `index`, `delete`, `getter` and `setter`.
  * `call` composes with `args` and `let`, since it only replaces the
    callee:
    `@js(call, args = (key, "text")) text(key: str): str throws;` and
    `@js(call, args = (options? { mode = "byob" }), let options = Opts.new()) byob(): f64 throws;`.
* A result of the enclosing type stands for TS `this` results.

### Generic members in keys

A mono-concretized variant prints its type arguments after the member name.
Parameters keep their declared spelling:

```
Map#get<Str,f64>(K)
```

When both the class and the member have type parameters, the class's
arguments come first, then the member's: `Array#map<f64,Str>(fn(T)->U)`.

Example:

```ts
class Headers {
  new();
  get(name: str): str?;
  set(name: str, value: str);
  static from(init: arr<(str, str)>): Headers;
}
```

| member | key |
|---|---|
| constructor | `Headers.new()` |
| `get` | `Headers#get(str)` |
| `set` | `Headers#set(str,str)` |
| `from` | `Headers.from(arr<(str,str)>)` |

## 7. Overloads and the `@js` call DSL

### Overloads

* Overloads are allowed. Each is keyed by its signature.
* A parameter of a union is one member taking the union's enum (below),
  not an overload per arm.
* Trailing optional parameters become **arity overloads**. So a parameter's
  `?` only ever means nullable (non-trailing `T | undefined`).
* Keys can still collide after hidden constants are moved out (below). The
  producer then renames, **only on conflict**, following the Rust
  constant-expansion convention (CONVENTIONS.md: Variant names, and the
  `_with_<type>` vocabulary), recased to camelCase: `getText`,
  `set signalWithNull`.
  * A renamed member keeps its JS name through `@js(name = ...)`.
  * One shared helper in ts-gen-abi implements the convention. Generators
    without overloading apply the same helper to their own conflicts.

### A parameter of an enum

A parameter of a payload enum `U` ([§8](#unions)) takes `U`, one value.
Every arm makes the same JS call, and only the argument conversion
differs, so a generator may bind one overload per arm instead. The IR
states neither: how the source spelt the union, an alias or its arms
written out, changes nothing a parameter says.

```
enum BodyInit { Str(str); U8Vec(u8[]); ReadableStream(ReadableStream); }
enum Reason { Str(str); DOMException(DOMException); }
enum TimeZoneLike { ZonedDateTime(ZonedDateTime); Str(str); }
class Response {
  new(body: BodyInit?);
  static error(reason: Reason): Response;
}
class Instant {
  toZonedDateTime(timeZone: TimeZoneLike): ZonedDateTime;
}
```

* A parameter has no flag: `x: union U`, which an earlier IR wrote for
  the parameters a generator may expand, is a parse error.
* The key spells the enum: the constructor above is
  `Response.new(BodyInit?)`.
* It says nothing of what the bridge can tell apart (§8). The language
  names the arm it writes, so two arms of one arm test, two numbers or
  two interfaces, are written as any others are.
* **Derived arm variants.** Each parameter of an import whose type names
  an `enum` with a value arm (a lone payload is its type, several a
  tuple), through its aliases and under its `?`s, can independently take
  one value arm's type in place of `U`, keeping its `?`s. Each such key
  is a valid import, `Response.new(str?)`, `Response.new(u8[]?)`,
  `Instant#toZonedDateTime(str)` and so on, generated only when a
  language imports it, as with mono instantiations (§13), at a generic
  member's type arguments too (`Box#take<u32>(str)`). A setter's
  value is such a parameter. A nested type, a result and an export's
  parameter derive none.
  * A literal arm derives none: it's written through `U`. So an enum of
    literals alone, and an open set of them, whose one value is its
    `@fallback`'s, derive none.
  * An enum two of whose arms would derive the same variant key derives
    none: two of one type as a key spells it (an alias as its type, the
    parameter's `?` once), or a `buffer` beside a class it's one of. A
    nested enum is the one type it is, whole. An enum's base arms and its
    `@fallback` count.
* **Derived buffer variants.** A `buffer` parameter, and a `buffer`
  payload an arm variant takes, can each take `ArrayBuffer` or
  `ArrayBufferView` in its place, keeping its `?`s: the object itself,
  which the bridge passes as it is ([§11](#11-sequences-and-memory)).
  `Kv#put(str,buffer)` is so also `Kv#put(str,ArrayBuffer)` and
  `Kv#put(str,ArrayBufferView)`, derived the same way.

Validation:

* A real overload whose key equals a derived variant key must be the same
  JS call (kind, name and `@js`, parameters matched by position). It then
  stands in for the variant.

### `@js(args = (...))`

Constants are never IR parameters. `@js(args = (...))` is the JS argument
list, written in terms of the IR parameter names. It describes **call
shape** only. Value shapes are types, never attributes.

| element | meaning |
|---|---|
| `a` | the parameter `a` |
| `"text"`, `1`, `true`, `null` | a constant |
| `undefined` | padding |
| `...rest` | spread the rest parameter |
| `<expr>` | any other expression (below) |
| order | the order of the JS arguments (reordering is allowed) |

The default is the parameters in order, the rest parameter
([§6](#member-forms)) spread. Each element is an expression (below), the
one a fill's field and a `let` take, or `...rest`, which is the last
element and spreads the rest parameter: a template says where the rest
parameter goes, not that there is one, so it spreads that parameter and no
other, and names it no other way. A bare name is
a parameter, a `let` or a declaration. Each parameter appears **at most
once**, which makes every template invertible, and each is read: one that
neither the template nor a `let` or `cancel` reads is a validation
error. A view parameter (`*T[]`) is a typed array, so `@js(args)` passes
it directly. A setter assigns one value, so its template is one element
that isn't a spread.

**One template serves both directions.** The direction comes from the
declaration's role:

* a member import is outgoing (Wasm calls JS);
* an `export` is incoming (JS calls Wasm);
* a callback type takes its direction from the use site.

| element | outgoing (construct) | incoming (match) |
|---|---|---|
| `a` | supply `a` | bind `a` |
| constant | supply it | match by `===`, or the arm doesn't apply |
| `undefined` | supply it | match an absent argument or `undefined` |
| `...rest` | spread | bind the remaining arguments into the sequence |
| `p? { f = <expr>, ... }` | pass a shallow copy of the object with the fields set, `{}` with them when it's absent; a field whose value is `undefined` isn't created | bind `p` to the argument, `null` when absent; each field matches its expression as a pattern on the object |
| `<expr>` | evaluate it | match its value by `===` |
| order | permute | permute back |

An incoming pattern is a parameter (which binds), a constant, or a constant
path through IR members (which match). Calls, array literals, new objects
and paths through parameters can't be inverted, so on an export they're
validation errors, and so is a `let`.

**Incoming dispatch.** When several arms share one JS entry point, the
bridge picks one at runtime. It tests, in order:

1. arity;
2. constant patterns;
3. type tests, in declaration order.

An export ignores arguments past its parameters, as a JS function does, so
arity only chooses between arms: the arm whose parameter count matches,
else the longest arm the arguments cover. Trailing `undefined`s don't
count as arguments here. An arm given fewer arguments than its parameters
doesn't match.

With a single arm, a pattern mismatch throws `TypeError` **in every
validation setting**: running the wrong arm would be incorrect, not merely
unvalidated. Outgoing calls never dispatch, since Wasm picks the overload
statically.

### Extended call shape

| entry | meaning |
|---|---|
| `this = p` | reserved: binding the JS receiver to a parameter is future work (§22), and validation rejects it |
| `super = (...)` | the `super(...)` arguments of an exported class constructor (§17); the default passes the constructor's arguments through |
| `let x = <expr>` | bind a value created by the bridge for this call |
| `{ field = <expr>, ... }` | a fill: a new object with the fields set, in the order written. A field is the JS property's name, the key it's set under, whatever the IR names its getter. A field whose value is `undefined` isn't created, since a dictionary reads its own keys, so an absent optional parameter leaves its field absent |
| `p? { field = <expr>, ... }` | the fill over a nullable object `p`: its fields are set on a shallow copy (`{...p}`, or `{}` when it's absent), so the caller's object is never changed. Outgoing, `p` may be a `let` instead: an object the bridge makes for the call, passed where the member has no parameter for it |
| `cancel = <path>` | the function to call when the language drops the returned future (§16) |
| `$result` | predefined: the call's JS result, usable in `cancel` |

**There is one expression.** An element of `args` or `super`, a fill's
field, a `let` and a `cancel` each take it, with one meaning: a
parameter, a `let` binding, a path through either or through IR members
(`AbortController.new()`, `c.signal`, `c.abort`), a constant,
`undefined`, an array literal of expressions (`[a, b]`), or a fill. So a
fill nests, and is an argument on its own: `args = ({ id = id, at = {
x = x } })` passes a new object. A field fill can take a parameter, so a
flattened overload builds its dictionary in one call:
`args = (m? { from = from, text = text })`. Expressions are type-checked
against IR members, and no JS API gets special treatment.

A dictionary field that can hold only one string literal is a constant
as well, and the producer fills it: a required field typed by the literal
(`mode: "byob"`), or by a type parameter the parameter's type gives one
(`options: GetOptions<"arrayBuffer">` over `type: Type`).

```
@js(name = "get", args = (key, options? { type = "arrayBuffer" }))
getArrayBuffer(key: str, options: GetOptions<Any>?): future<ArrayBuffer?>;
```

* The parameter is nullable, as a fill makes the object when it's absent.
* The type argument giving the literal is left open (`Any`), and the
  field it types is optional on the dictionary, so no caller writes it,
  and one that does is overridden.
* Overloads that differ only in the literal collide, and are renamed by
  it as for a positional constant (`getText`, `getArrayBuffer`).
* A type parameter bounded by literals keeps them, as their enum, instead.

A dictionary whose every field is such a constant leaves the caller
nothing to set. Its parameter is dropped, and the fill's object is a
`let` the bridge makes:

```
getReader(): ReadableStreamDefaultReader;
@js(name = "getReader", args = (options? { mode = "byob" }), let options = ReadableStreamGetReaderOptions.new())
getReaderByob(): ReadableStreamBYOBReader;
```

* It collides with the overload omitting the parameter, and is renamed
  by the literal.
* A dictionary with a field the caller can set, or a parent, keeps its
  parameter.

* A path through a nullable parameter reads it without supplying it, and
  is `undefined` when the parameter is absent: `init.signal` with no
  `init`.
* An array literal is a JS array of its elements, leaving out those that
  are `undefined` or `null`: `AbortSignal.any([init.signal, c.signal])`
  joins the caller's signal with the bridge's when there is one (§16), and
  a `signal: null` is none, as `fetch` reads it.

### Object constructors

`@js(object = { ... }) new(...)` builds a plain object: the bridge makes
`{}` and sets the fields, in the order written, instead of calling
`new C()`. The value is an expression (above) that is a fill of a new
object, `{ ... }`, the one an argument or a field's value writes; any
other expression is a validation error. `args` keeps meaning the
arguments of a JS call, and an object constructor makes none.

```ts
interface Keep {
  @js(object = { a = a, b = b })
  new(a: str, b: str?);
  get a(): str;
  set a(value: str);
  get b(): str?;
  set b(value: str);
  get c(): f64?;
  set c(value: f64);
}
interface Disc {
  @js(object = { kind = "a", id = id })
  new a(id: str);
  @js(object = { kind = "b" })
  new b();
  get kind(): Kind;
  set kind(value: Kind);
  get id(): str?;
  set id(value: str);
}
enum Kind { @js("a") A; @js("b") B; }
```

`Keep` is `interface Keep { a: string; b: string | undefined; c?: number }`,
and `Disc` is `type Disc = { kind: "a"; id: string } | { kind: "b" }`.

* **The parameters are the properties the dictionary requires**, in the
  order they're declared, a parent's before its own. A property the
  source marks optional stays a setter, called once the object is made.
  Every property keeps its getter, and its setter where it can be
  written. Nothing else in the IR marks a property required: what a
  dictionary needs is what its constructors take.
* `@js(object)` alone is `object = {}`: nothing is required, and `new()`
  is the empty object.
* **Each field is a property of the interface, by its JS name**: a
  getter of its own or of a parent ([§13](#keys)), under its
  `@js(name = ...)` where it has one. A field is the key the object is
  built with, so over `@js(name = "kebab-case") get kebabCase(): str;`
  the fill is `{ "kebab-case" = v }`, and `kebabCase` names no property.
  An interface with an `@js(index)` getter, its own or a parent's, holds
  any other field too, as that getter's value: a property beside the
  index is still what its own getter reads.
  A field is set once. Its value is one of:
  * a parameter, of a type the property holds: the property's type, that
    type less its empties, or arms of its enum, one or an enum of
    several, with those of an enum that is its arm. A typed array's
    class holds its copy too ([§11](#11-sequences-and-memory)), so
    a `get body(): Body` whose enum has a `Uint8Array` arm holds a
    `u8[]`, and a list of numbers
    holds a list of any number type, as an `Array` or as its copy:
    `get values(): arr<f64>` holds an `arr<u8>` and an `f64[]`. A
    producer fills a field by the property's type alone, but where a
    `{@slice}` hint says how;
  * a constant the property holds: `kind = "a"` under
    `get kind(): Kind`, `true` for a `bool`, `null` for a `T!`;
  * any other expression, a `let`, a path or a nested fill, checked as
    it is in `args`.
* **Each parameter appears at most once and is read**, by the rule
  `args` has: one that neither the fill nor a `let` reads is a
  validation error. A field whose value is `undefined` isn't created, so
  an absent `b` leaves `Keep`'s `b` out, and an absent `T!` is the `null`
  its field holds.
* **A property that can hold only one literal is a constant**, not a
  parameter, as in an argument's fill. A discriminant is one.
* **A required property that holds no value** (`never`) leaves the object
  unbuildable. The producer states no constructor for it, and an
  interface with none is one the language never makes.
* **A required property typed by a union** is a parameter of its enum:
  one constructor, whose derived arm variants are the combinations.
  `new(from: StrOrEmailAddress, to: StrOrStrArray, subject: str)` is also
  `Email.new(EmailAddress,arr<str>,str)`. Where the producer expands a
  union into overloads instead, each is a constructor, keyed by its
  signature and renamed only on conflict (above).
* **A discriminated union** is one interface of its branches' properties,
  with a constructor per branch: `new name(...)`
  ([§6](#member-forms)), named for the literal the branch's discriminant
  holds, whether or not the keys would collide. Each takes its own
  branch's required properties, and fills the discriminant. A branch that
  can't be built has none.
* **The fill is JS ABI only** (§1). Without `@js`, `new a(id: str)` is
  still the import `Disc.new:a(str)`, a `str` in and the object out, and
  `Keep`'s is `Keep.new(str,str?)`.
* `object` excludes `new = ...`, `args` and `super`, and may sit beside a
  `let`. It needs no JS value of the declaration, so it's valid on an
  interface, and on a declaration a `module` block doesn't export (§5).
* **An expression that calls one builds the same object**:
  `let d = Disc."new:a"(id)` is the fill of `new a`, its parameters the
  call's arguments.
* **The fill is read outgoing only**, so it's a validation error on an
  exported class's constructor. Read incoming, as the pattern an object
  matches, it would tell a discriminated union's branches apart on a
  read. That reading isn't part of this version (§22): a value read as
  the interface is read whole, each branch's properties optional on it.

The producer writes these from a dictionary's `.d.ts`:

* **A required property of several literals is a parameter of their
  enum**, like any other union: only a discriminated union's
  discriminant names a constructor. `interface AgentMemoryMessage {
  role: "system" | "user" | "assistant"; content: string; timestamp?:
  Date }` is

  ```
  @js(object = { role = role, content = content })
  new(role: AgentMemoryMessageRole, content: str);
  ```

  The enum is the parameter's type however many literals it has, written
  in place or named by an alias (`new(level: Level, name: str)`), and in
  a branch of a discriminated union too: `new a(level: LevelKind)`.
* **A required property is a parameter of what its setter takes**,
  what the getter reads (§6), so `mode: true | "x" | "y"`, read as an
  enum of the boolean and the two strings, is

  ```
  @js(object = { mode = mode })
  new(mode: IMode);
  ```

  and `payload: string | Uint8Array` is `new(payload: PPayload)`: a
  language that copies a typed array's elements derives that itself
  ([§11](#11-sequences-and-memory)). A required property of empties
  alone has no setter that takes a value, and is a constant:
  `cleared: null | undefined` is `cleared = null`.
* **A required `readonly` property is a parameter with no setter.**
  `readonly` forbids assigning the property once the object is made, not
  filling it in the object that makes it. `interface AlarmInvocationInfo
  { readonly isRetry: boolean; readonly retryCount: number }` is

  ```
  @js(object = { isRetry = isRetry, retryCount = retryCount })
  new(isRetry: bool, retryCount: f64);
  get isRetry(): bool;
  get retryCount(): f64;
  ```

  An optional `readonly` property is no parameter and has no setter, so
  nothing sets it.
* **A required property whose name is no identifier is a parameter
  named by its words**, in lower camel case, since a parameter is an
  identifier an expression reads. The fill's field is still the JS
  property. `interface Models { "@cf/a-b": string; plain: number }` is

  ```
  @js(object = { "@cf/a-b" = cfAB, plain = plain })
  new(cfAB: str, plain: f64);
  get "@cf/a-b"(): str;
  ```

  The name is numbered where a property of the dictionary has its key
  (`cfAB2` beside a property `cfAB` or `cf_ab`), is a lone digit's word (`"0"` is
  `zero`), starts with `n` where its words otherwise start with a digit
  (`"2d"` is `n2d`), and is `empty` where it has no word. A property named `null`, `true`, `false` or `undefined` is the
  parameter `null_`: the word alone would read as the literal. A
  required property keyed by a symbol has no name for a field, and
  leaves the dictionary open (below).
* **An index signature states nothing of what the object is built
  with.** The properties beside it are required as any dictionary's:
  `type Req = { messages: string[]; model?: string; [key: string]:
  unknown }` is

  ```
  @js(object = { messages = messages })
  new(messages: arr<str>);
  ```

  and what the index holds is set through `setAt` once the object is
  made. A parent with one is a dictionary still, its required
  properties first: `type Params = Req & { stream: true }` is
  `@js(object = { messages = messages, stream = true }) new(messages:
  arr<str>)`. A parent that is an index signature alone is the same: under
  `interface Base extends Record<string, unknown> { colo: string; asn?:
  number }`, `Base` is `new(colo: str)`. That is `Record` over every
  string or every number, written so. Over other keys (`Record<"a" |
  "b", V>`, `Record<K, V>`) it requires a property per key, which the
  IR's `Record<V>` doesn't list, so the dictionary is left open (below).
* **A dictionary these rules leave open keeps `@js(object) new()`**, the
  empty object, and its required properties are setters the language
  calls. The producer warns, saying which rule (LOWERING.md, IR
  lowering warnings).

### Other `@js` entries

* `name = "..."` renames, and only renames.
* `object` (above), and `new = ...`, `symbol = ...`, `index`, `delete`,
  `getter` and `setter` (§6). `getter` and `setter` exclude each other,
  `args`, `index`, `delete` and `this`. `index` and `delete` exclude each
  other, `name`, `symbol`, `args` and `cancel`.
* A literal on an enum arm ([§8](#8-enums)).
* `instance = ...` on a class, an interface or an enum arm: the test that a
  JS value is one ([§4](#instance)).
* `new = ...` and `args = (...)` on a `(Str)` enum arm: how its JS error is
  made ([§15](#15-exceptions)).

**Parameter attributes** are written inline before the parameter:
`@js(unshared)` (§11) and `@once` ([§14](#14-handles)). `@once` needs a
callback parameter, and applies only where the value flows to JS, so on an
export's own parameters it's a validation error.

Example:

```ts
class KVNamespace {
  @js(name = "get", args = (key, "text"))
  getText(key: str): future<str?>;
  @js(name = "get", args = (key, "json"))
  getJson(key: str): future<Any?>;
}
class RequestInit {
  @js(object) new();
  set signal(value: AbortSignal!);
}
```

`kv.getText("a")` calls `kv.get("a", "text")`. If an export had the same
template, an incoming `get("a", "text")` would select that arm by matching
`"text"` with `===`.

## 8. Enums

```ts
enum Method {
  @js("GET") Get;
  @js("POST") Post;
  Latest = .Post;
}
enum Flags: u32 {
  Read = 1;
  Write = 2;
  ReadWrite = 3;
}
enum Body {
  Text(str);
  Bytes(u8[]);
  Stream(ReadableStream);
}
```

An `enum` is a declaration: one the source declares (a TypeScript
`enum`), an error enum ([§15](#15-exceptions)), or the enum of one
string literal that a type parameter bounded by literals alone takes for
its argument or for its default: `Rounding<"hour">` over `Rounding<U in
(HourOrMinute, Hour)>` is `Rounding<Hour>`, with `enum Hour {
@js("hour") Hour; }`. That is the one place an enum of one arm stands
for a literal type; everywhere else the literal is written, or isn't a
type at all ([§13](#keys)). A **union** the source writes is an enum
too, declared and named by the producer ([Unions](#unions)).

### Arms

| form | meaning |
|---|---|
| `Name;` | unit arm |
| `Name(T);`, `Name(A, B);` | payload arm |
| `Name = 1;` | numeric value in a carrier enum, otherwise an explicit index |
| `Name = .Other;` | alias: not counted as an index; resolves through bases |
| `200;`, `-1;`, `0.5;` | a unit arm named by a number, which is its JS literal: `@js(200) "200";` |
| `@js("lit")`, `@js(true)`, `@js(0)`, `@js(0.5)` | the arm's JS literal: a string, a boolean or a number (JS ABI only) |
| `@fallback` | catches anything unmatched; must be last |

A `throws` enum ([§15](#15-exceptions)) lists its arms so that a subclass
comes before the class it extends, and an interface before the class its
`instance` tests: the arms are tested as they're listed.

### Unions

The IR has no union type. A value of one of several types is of an
`enum` whose arms are those types, and that is what a TypeScript union
lowers to (LOWERING.md: Unions), each member an arm:

| member | arm |
|---|---|
| a string literal type: `"auto"` | a unit arm whose JS literal is that string |
| a number literal type among literals alone or beside `number`: `0`, `0.5` | a unit arm whose JS literal is that number |
| a boolean literal type among literals alone of more than one kind, or alone: `true` | a unit arm whose JS literal is that boolean |
| `string`, beside string literals | the `@fallback`, `Other(Str)`: any other string |
| `number`, beside number literals | the `@fallback`, `Other(F64)`: any other number |
| a union alias, or an `enum` without a carrier, beside another type | a nested enum arm ([below](#flattened-payload-enums)) |
| any other type | a payload arm of that one type |

`string` and `number` each beside literals of their own are tested arms
instead, `Str(str)` and `F64(f64)` (below).

```ts
enum ZonedLike { Zoned(Zoned); ZonedFields(ZonedFields); Str(str); }
enum DayLike { Day(Day); Zoned(Zoned); DayFields(DayFields); Str(str); }
enum WhereKind { @js("start") Start; @js("end") End; }
enum SizeKind { F64(f64); @js("auto") Auto; ReadableStream(ReadableStream); }
enum OtherKind { ZonedLike(ZonedLike); DayLike(DayLike); }
align(where: WhereKind);
get size(): SizeKind;
until(other: OtherKind): Duration;
```

* **The enum is a declaration like any other.** It has an enum's
  indices, wire, arm tests and lowered form, and its path names it in
  every key and protocol name (§3). The producer alone decides which
  uses of a union share one enum and what it is named (LOWERING.md:
  Declared and named), so every generator and the bridge read the one
  declaration.
* **A `|` in type position is a validation error**, wherever a type is
  written: a member, an alias, a bound, a default, an arm's payload, a
  type argument. `@js(instance = A | B)` ([§15](#15-exceptions)) is no
  type.
* **Literals alone are each an arm.** `true | "x" | "y"` is
  `enum ModeKind { @js(true) True; @js("x") X; @js("y") Y; }`,
  `"auto" | 0 | 1` is
  `enum DigitsKind { @js("auto") Auto; 0; 1; }` and
  `200 | 404 | -1` is
  `enum Code { 200; 404; -1; }`: unit
  arms on an `i32` index, a closed set, read by `===` on each literal
  and written as the literal of the index, as an enum of string
  literals is. A number of any size is one more literal, and so is one
  that is no integer (`0.5;`). A boolean literal beside an
  arm that is no literal, and a number literal beside one that is no
  literal or `number`, is its primitive (below). A carrier enum is only
  one the source declares numeric.
* **A literal alone is the enum of it**: `"screen"` is
  `enum C1T { @js("screen") Screen; }`, `3` `enum C2N { 3; }`
  and `true` `enum C2B { @js(true) True; }`, in every position a value
  crosses, a parameter's included. A use of it reads and writes the one
  value, and one more literal is one more arm of the same enum, so a
  binding of it stays a binding of its arm. An alias of one declares it
  under the alias's name (`type Lone = "only"` is `enum Lone`).
* **`string` after string literals is every other string**, and
  **`number` after number literals every other number.**
  `"fast" | "slow" | string` is
  `enum Mode { @js("fast") Fast; @js("slow") Slow; @fallback Other(Str); }`
  and `200 | 404 | number` is
  `enum Status { 200; 404; @fallback Other(F64); }`:
  the last arm is the `@fallback`, with index -1, and takes what no other
  arm's test takes, as a box, unchecked. An enum has one `@fallback`, so
  where `string` and `number` each stand beside literals of their own,
  both are tested arms after the literals: `"a" | 1 | string | number`
  is `enum … { @js("a") A; 1; Str(str); F64(f64); }`, a closed
  set.
* **Arms aren't a set.** Two arms of one type are two arms of one test,
  and the first takes every value read (below).
* **The empties are the use's.** `null` and `undefined` are never arms
  ([§9](#9-nullability)): `string | Blob | null` is a `Body!`.
* **An `Any` arm takes what no other arm's test takes**, and keeps the
  value: with the `@fallback` that ends string literals, it's what an
  enum has for any other value.
* **Literals alone never nest.** An enum of string literals has no
  payload, so a set of them among literals is listed in its place, in
  its order, each once, where it's first listed: with
  `enum Base { @js("a") A; @js("b") B; }`, `Base | "c"` has the arms
  `A`, `B` and `C`, an `i32` from 1 to 3. Beside any other type the set
  is a nested enum arm (`Base(Base)`).
* **An arm is named for what it holds**, by the shared ts-gen-abi helper
  (§7): a number literal by the number (`200`, `-1`, `0.5`), which a
  generator spells as its language's identifier, any other literal by
  its words (`UntilFound`, `True`; `"NOT_FOUND"` is `NotFound`, and one
  word is as it is written, `"BGRA"` being `BGRA`: [§4](#4-names-and-containers))
  or, with none, its symbols (`"<="`
  is `LtEq`), a string that is a lone digit by its word (`"0"` is
  `Zero`) and any other that starts with a digit after `N` (`"404"` is
  `N404`, `"2d"` `N2d`), a path by its last name (`Blob`, an
  enum's `ZonedLike`), any other type by its type's word (`Str`, `F64`,
  `U8Vec`), the string that ends string literals `Other`, and two of one
  key ([§4](#4-names-and-containers)) told apart by a number
  (`F64Array`, `F64Array2`; `"GET" | "get"` is `GET`, `Get2`).
* **An arm names no type parameter.** An enum has none, so an arm that
  is one, or names one, is declared with `Any` in its place: `T |
  number[]` is `enum … { Any(Any); F64Array(arr<f64>); }`. The `Any` arm
  is tested after every other arm (below), and takes what's left, as a
  box. A value of `T` that another arm's test takes is read as that arm,
  and validated as it: a `T` that is an array of strings is a
  `TypeError`. The producer warns of each such arm. Writing is
  unaffected, since the language names the arm.
* **As a type argument**, and in every erased position, an enum crosses
  as its box, its arm's host value
  ([§13](#13-boxes-reference-wire-types-and-generics)).
* A parameter of one has a variant per value arm (§7).

The producer writes a TypeScript union's arms in the order the union
writes its members, each once, where it's first written. A union is
unordered and the arms are tested as declared (see Flattened payload
enums), so an arm whose test takes the values of one written after it is
listed after that one: `Event | MessageEvent` is
`MessageEvent(MessageEvent); Event(Event);`, an interface is after the
classes, and `any` is last. Arms whose tests share no value stay as
written:

* A string literal is a literal arm, and so is a number literal among
  literals alone or beside `number`, and a boolean literal among literals
  alone of more than one kind (above). Beside any other type it widens,
  and is its primitive: `boolean | "until-found"` has the arms
  `Bool(bool)` and `UntilFound`, and `1 | string` those of `f64` and
  `str`. A boolean literal beside `boolean` adds nothing, so the arm is
  where the primitive is written: `true | Blob | boolean` is a `Blob`
  arm, then a `bool` one.
* `string` beside string literals, and `number` beside number literals,
  is the `@fallback` that ends them, wherever it's written, an open set:
  `1 | Blob | number` is `1; Blob(Blob); @fallback Other(F64);`.
  Its literals are tested first, so the fallback takes every other
  string or number. With both, each is a tested arm, and each literal is
  tested ahead of its primitive.
* `ArrayBuffer` beside `ArrayBufferView` is one `buffer` arm
  ([§11](#11-sequences-and-memory)), where the first of the two is
  written. Where they stay the two classes, as a type argument,
  `ArrayBuffer` is the first arm, however they're written.
* A member that is a union alias is an arm of the alias's enum, and a
  member such an arm already holds isn't written again: `Body | string`,
  where `Body` holds `string`, is `Body`.
* A union of string literals alone lists its sets of them first, then
  the literals none of those holds: `"c" | Base` has `Base`'s arms, then
  `C`. A set is a union alias, or a TypeScript `enum`.
* `null` and `undefined` are the use's empties
  ([§9](#9-nullability)), never arms.

A union written in another order is another enum. The order gives each
arm its index, and is the order a generator lists the arms in and the
bridge tests them in (see Flattened payload enums). A literal's place
decides a read only beside another number: `1 | Tagged["n"]`, where `n`
is a `u32`, has an `f64` arm before a `u32` one, which reads every number
as `f64`, and `Tagged["n"] | 1` reads it as `u32`.

### Wire shapes, derived from the arms

| arms | wire | JS |
|---|---|---|
| all unit, no carrier | `i32` index | the arm's `@js` literal |
| all unit, explicit values, `enum E: <int>` | the carrier type; **open set** (any value is legal, e.g. combinations) | the number |
| any payload arm | `(i32 arm, slots…)`, flattened | per arm |

* **An arm's index is implicit**: one more than the highest index before
  it in index order (base arms included), starting at 1, so a zeroed slot
  never decodes as an arm.
* **An arm may state its index**, `Name = 4;` or `Name(T) = 4;`, in an enum
  without a carrier. It's at least 1 and fits `i32`, and the arms after it
  continue from it. Indices exist so that bases can be combined (see
  Inheritance); an enum's discrimination order doesn't depend on them.
* **`@fallback` has index -1** wherever it is declared, takes no implicit
  index, and states none.

* In an enum with `: <int>`, `Name = 1;` is the arm's numeric value. The
  producer always writes the carrier of a numeric enum. Index enums are
  closed; their only openness is `@fallback` ([Extensibility](#extensibility)).
* In a carrier enum every arm has a value that fits the carrier, and no arm
  has a payload, a `@js` literal or `@fallback` (the set is already open).
* Every unit arm of an index enum has a `@js` literal, except
  `@fallback`. A missing literal is a validation error; the producer always
  emits them. A literal is a string, a boolean or a number, an integer
  one a safe integer, and no two arms of an enum, its bases' included,
  have the same one: `@js(0)` and `@js("0")` are two.

### Flattened payload enums

Each arm's payload flattens to a list of wire values. The enum's wire is
`i32 arm` followed by **slots**:

* Arms are assigned in **declaration order, base enums first**, the same
  order as indices, with each enum's `@fallback` in its declared position.
  Because of this, a base enum's slots are a prefix of a child's slots.
* For each wire value of an arm, the bridge reuses the first slot of the
  same wire type that this arm hasn't already used. If there's none, it
  appends a new slot.
* Numbers and references are never bit-cast into each other.
* Unused slots are zero or null, so a reference slot is always nullable
  (`ref null`), and a payload value matches slots by the nullable form of
  its wire type (a GC `(ref $str)` uses a `(ref null $str)` slot).
* Unit arms contribute no slots.

First-fit is normative. It never needs more slots than strict positional
matching, and gives the smallest wire for ordinary codegen.

The slot layout is a pure function of the declaration plus the profile.
One ts-gen-abi helper computes it, and the bridge generator and every
language generator use it.

**All discrimination happens in the bridge,** at the JS ABI, in one
crossing: it runs the arm tests, fills that arm's slots, and returns. The
language only matches on the arm index.

An arm's test is its own `@js(instance = ...)` ([§4](#instance)), which
an arm with a payload may have, and otherwise is derived from the arm
type. An arm's own test is the whole of its test: what the arm holds
isn't tested again. Its values are still values of what it holds, which
the order of the arms (below) goes by as it does by the test.

| arm | test |
|---|---|
| unit with `@js("lit")` | `=== lit` |
| class or interface with an `instance` | that test |
| class | `instanceof` |
| interface | non-null object |
| `str`, numbers, `bool`, `i64`/`u64`, std `Symbol` | `typeof` (plus the scalar validation); an `i64`/`u64` arm takes a bigint only, and a carrier enum's arm its carrier's |
| `T[]` | `instanceof` the typed-array class |
| `buffer` | `instanceof ArrayBuffer`, or `ArrayBuffer.isView` |
| `arr<T>`, tuples | `Array.isArray` (plus length for tuples) |
| `fn(...)` | `typeof === "function"` |
| `future<T, E>` | thenable: `typeof v?.then === "function"` |
| nested enum | its own arms' tests, in its place (below) |
| box | the same test as its unboxed type (`Str` and `str` are both `typeof === "string"`) |
| `@fallback` | none |

A class path may hold no function at runtime, on `globalThis` or on its
module: workers-types declares `DurableObjectNamespace` as a class, but
workerd has no such global. The bridge resolves each class path once, at
instantiate time, and for a class with no value:

* a value check (a plain result or argument, a future's value where it's
  read, a host array's element) degrades to the interface test (a
  non-null object);
* its arm test never matches, so discrimination falls through to later
  arms;
* `("tw:instanceof", ...)` returns 0.

Arm tests run in the order the arms are declared: the child's arms, then
the base arms (§8 Inheritance), and the `@fallback` last. The first arm
whose test passes reads the value, so an arm is declared ahead of any
whose test takes its values too:

* a unit arm with a `@js` literal ahead of the primitive its literal is
  a value of: `str`, a number or `bool`;
* a class, an `instance`, `T[]`, `arr<T>`, a tuple, `fn(...)` and
  `future<T, E>` ahead of an interface with no `instance`, which takes
  any object;
* a subclass ahead of its class, and `Shape[sides = 4]` ahead of `Shape`;
* an interface with an `instance` ahead of a class it extends, whose
  values its own are, whether its test names the class or not: `[body,
  bodyUsed]` names none, and over `class R2Object` `R2ObjectBody` is
  still listed ahead of `R2Object`, as `[kind = "far"]` is ahead of a
  class its interface extends through one with no `instance`;
* a class, `T[]`, `arr<T>`, a tuple, `fn(...)`, `future<T, E>` and a
  `buffer` ahead of any other such `instance`, which takes any object
  with its properties, of whatever kind it asks of them: a `Response`
  has a `body` and a `bodyUsed` too, so
  `Response` is listed ahead of `R2ObjectBody`. An `instance` that names
  a class or holds a property `===` a literal (`[kind = "ok"]`,
  `[kind = "fail", code]`) isn't such a test, and stays where it's
  declared among them;
* a `buffer` after `ArrayBuffer` and the view classes, which it takes,
  and ahead of an interface with no `instance`;
* `Any` and a type parameter after every other arm.

An arm declared after one that takes all its values is never read.

A **nested enum** arm (one payload field, a non-nullable enum without a
carrier, and no `@js`) is tested as if flattened: its own arms, in its own
order with nested enums expanded in turn, take its place among the
containing enum's. A nested `@fallback` takes every value that reaches it.
The first arm that matches picks the nested arm holding it and, inside it,
that arm. A nested enum already being expanded (a recursive enum) is one
arm, tested by its own discrimination.

So for `enum OtherKind { ZonedLike(ZonedLike); DayLike(DayLike); }`
over the `ZonedLike` and `DayLike` above, every arm of `ZonedLike` is
tested before any of `DayLike`. A `Zoned` is `ZonedLike`'s `Zoned`, and a
JS `Day` is `ZonedLike`'s `ZonedFields`, since the interface takes any
object. Declared the other way round, a `Day` is `DayLike`'s `Day` and a
`Zoned` is `DayLike`'s `Zoned`, with `ZonedLike` never read. No order of
the two reads both: only one enum of the seven arms does. The wire is
`(i32 arm, i32, slots…)`: the enum's arm, then the nested enum's own.

Two arms with the same test, such as two interfaces with no `instance`,
two numbers, two arrays or two tuples of one length, can't be told apart: the first in this
order takes every value that passes the test, and the others are never
read. An array arm tested ahead of a tuple arm takes every tuple as well.
So does a class ahead of an interface with no `instance` that extends
it, as every value of the interface is an instance of the class: with
`interface Solid extends Shape {}`, `enum E { Shape(Shape); Solid(Solid); }`
reads a `Solid` as `Shape`, and listing `Solid` first would read every
`Shape` as `Solid`.
Writing the enum is unaffected, since the language names the arm.
The producer warns of each member that reads such an enum
(LOWERING.md: IR lowering warnings).

An arm ahead of another may take some of its values and not all: the
narrower of two tests is listed first, and reads each value of the
later arm that passes it. Where a property tells the two apart by the
kind of value it holds, the earlier arm's own test asks for that kind
([§4](#instance)):

```ts
@js(instance = [role = "user"] | [role = "system"])
interface Listed {
  get role(): str;
  get content(): arr<str>;
}
@js(instance = [role = "user"] | [role = "system"] | [role = "assistant"])
interface Easy {
  get role(): str;
  get content(): Any;
}
enum Message {
  @js(instance = Listed[content: arr]) Listed(Listed);
  Easy(Easy);
}
```

`Listed[content: arr]` is each alternative of `Listed`'s test with the
property added, so `{ role: "user", content: [] }` is read as `Listed`
and `{ role: "user", content: "hi" }`, which `Listed`'s own test takes
too, as `Easy`. The test is the arm's and not the interface's: another
enum that holds `Listed` tests it by its own arm, and a `Listed` read
on its own is checked by `[role = "user"] | [role = "system"]`. The
producer writes such a test where an arm's takes whole an alternative
of a later arm's (LOWERING.md: an arm told from a later one), and warns
of an alternative that is still taken.

Arm tests are dispatch, not validation, so they run in every validation
setting. A tagged union is an enum of interfaces with an `instance`:

```ts
@js(instance = [kind = "ok"])
interface Ok {
  get kind(): str;
  get value(): str;
}
@js(instance = [kind = "fail"])
interface Fail {
  get kind(): str;
  get reason(): str;
}
enum OkOrFail { Ok(Ok); Fail(Fail); }
```

Example: `Body` in the linear profile.

| arm | index | payload wire | slots used |
|---|---|---|---|
| `Text(str)` | 1 | `(i32, i32)` | 0, 1 |
| `Bytes(u8[])` | 2 | `(i32, i32)` | 0, 1 |
| `Stream(ReadableStream)` | 3 | `externref` | 2 |

The wire is `(i32 arm, i32, i32, externref)`. For JS
`new ReadableStream()`, the bridge returns `(3, 0, 0, stream)`. For
`"hi"`, it writes the UTF-8 bytes and returns `(1, ptr, 2, null)`.

### Inheritance

```ts
enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], args = ($payload, "NotFoundError"))
  NotFound(Str);
}
```

* A child **extends** its bases: it has more arms, so every base value is a
  child value. Base → child is free widening; child → base is checked
  narrowing.
* Index order: base arms first (the bases of `extends A, B` in order), then
  the child's arms. A base index keeps its value in the child.
  * A base reached twice (`extends A, B` where `B extends A`) is included
    once.
  * Two bases whose indices overlap can't be combined: that's an index
    collision, and a validation error. Implicit indices of two unrelated
    bases always overlap, so combining them needs explicit indices on the
    later one:

    ```ts
    enum DateUnit { @js("year") Year; @js("month") Month; @js("day") Day; }
    enum TimeUnit { @js("hour") Hour = 4; @js("minute") Minute; @js("second") Second; }
    enum DateUnitOrTimeUnit extends DateUnit, TimeUnit {}
    ```

    The producer writes none of it for `DateUnit | TimeUnit`, over
    aliases of the literals: that enum lists the six in order
    ([Unions](#unions)).
* Discrimination order is separate from index order: the child's arms are
  tested first, then base arms, then `@fallback`. So a child can catch a
  value before an inherited arm does.
* Arm names are unique across the hierarchy. There is at most one
  `@fallback`. Numeric values must not collide, and the carrier is
  inherited.
* Generators flatten the hierarchy, and may provide `From` (widen) and
  `TryFrom` (narrow).

For `KvError` the arms are `TypeError = 1`, `NotFound = 2`, `Error = -1`.
Discrimination tests `NotFound`, then `TypeError`, then `Error`.

### Fallback and no match

* `@fallback` must be the last arm, and it is taken unchecked.
* A unit fallback (`@fallback Unknown;`) catches unknown literals.
* A payload fallback keeps the value (`@fallback Other(Any);`), as a
  box: `Other(Str)` and `Other(F64)` hold any other value unchecked, as
  their boxes do.
* An incoming value that matches no arm, with no `@fallback`, is a
  validation failure (`TypeError`).

* Outgoing, a unit `@fallback` arm throws `TypeError`: the original literal
  is lost, so it has no JS value. A payload fallback (`@fallback Other(Str)`)
  is how unknown values round-trip.

### Extensibility

An enum gains arms compatibly, so that bindings made from the old
declaration keep working against a source that has the new one, as far
as its `@fallback` allows:

* **An enum with no `@fallback` is closed.** It gains arms compatibly
  for writes only: an old writer writes arms that still exist, and an
  old reader fails with a `TypeError` on a value of a new arm, which
  matches none of its arms.
* **An enum with a `@fallback` is open.** It gains arms compatibly both
  ways: an old reader reads a new arm's values as the fallback, and a
  payload fallback writes them back as they were read.
* **The wire follows from the arms** ([above](#wire-shapes-derived-from-the-arms)):
  all unit arms are an `i32` index, and any payload arm makes it
  `(i32 arm, slots…)`, which a gained arm doesn't change. So an enum that
  is to be extensible declares its payload `@fallback` from its first
  version, and a closed unit enum gains only unit arms.
* **A carrier enum is open by definition.** Any value of its carrier is
  one of it, so it takes no `@fallback`, and states its carrier.

### Nullable enums

* `Method?` is a plain `i32` with 0 meaning absent.
* A nullable payload enum uses `arm = 0` as absent.
* An explicit numeric enum (`Flags: u32?`, an open set where 0 may be legal)
  expands to `(i32 present, value)`.

`enum` + `namespace` merging folds the namespace's members into the enum's
statics, written `static` after the arms. They key as a class's statics do
(`Color.parse(str)`).

## 9. Nullability

* A type's **empties** are the JS values read as its absence. Each of
  the two is a test on the value:

  | type | JS → Wasm, absent when | Wasm → JS, absence is |
  |---|---|---|
  | `T?` | `v == null`: `null` or `undefined` | `undefined` |
  | `T!` | `v === null` | `null` |

  There's no `Null` type.
* At a `T!`, `undefined` isn't an absence: it's a `T` or nothing. It's a
  value of an `Any!`, and anywhere else a validation failure
  ([§10](#10-primitives-and-validation)).
* **`T?!` keeps the two apart**, for three states (`x?: T | null`, `T |
  null | undefined`). The layers read from the outside in: the `!` takes
  `null`, and the `?` under it what's left, `undefined`.
* `T!?` isn't a type: its `?` would take `null` before the `!` under it
  saw one.
* `unit` has no value to cross (§3): "no result" (`future<unit>`), or a
  type argument (`Fetcher<unit>`). JS sees `undefined`.
* `Any` is every JS value, `null` and `undefined` included, crossing as it
  is: `null` is `ref.null`, and `undefined` a non-null `externref`. `Any!`
  is the same wire with `null` read as its absence, and `Any?` reads both
  as one. TS `any` and `unknown` are `Any`, and an optional member of
  either an `Any?`.
* `T?` and `T!` are one absence in Wasm. The producer derives `!` from TS
  `| null`.
* A box's none is the profile's `box-none` (§12, §13): `ref.null` by
  default, which a `T?` box's two empties enter as; or under `unit`, the
  unit box, which the language writes with `("tw:const", "unit")`. At a `T!` box
  node the bridge writes none as `null`.
* A null write is a `T!` parameter: `set signal(value: AbortSignal!)`. The
  Rust generator expands it into a `_with_null` arm, as wasm-bindgen can't
  pass `null` for an `Option`.
* A `T?!` keeps its operand's box status.
  * An unboxed `T?!` lowers exactly as the payload enum
    `{ Null; Value(T?) }` (canonical path `T?!`), through the standard
    flattening and bridge-side discrimination ([§8](#8-enums)): `Null`
    tests `=== null` first, and every other value is `Value`. There's no
    extra import.
  * A box `T?!` (`Str?!`) is a box: the JS value itself on one
    `externref`, with `null` as `ref.null` and `undefined` a non-null
    `externref`. A language writes its outer none as `ref.null` and its
    inner none as `("tw:const", "unit")`. `("tw:unbox", str?)` reads the `undefined` as
    absent. This needs `box-none = unit`: under `null`, `?!` is carried
    only by unboxed types, and a box `T?!` lowers as `T?` with a warning.
* **An empty applies to what's under it**, where a type argument is
  substituted (§13) and where an alias is used. A `?` takes `null` too, so
  it replaces the empties under it, and a `!` over a `?` is `T?!`:

  | written | `T = Foo` | `T = Foo?` | `T = Foo!` | `T = Foo?!` |
  |---|---|---|---|---|
  | `T` | `Foo` | `Foo?` | `Foo!` | `Foo?!` |
  | `T?` | `Foo?` | `Foo?` | `Foo?` | `Foo?` |
  | `T!` | `Foo!` | `Foo?!` | `Foo!` | `Foo?!` |
  | `T?!` | `Foo?!` | `Foo?!` | `Foo?!` | `Foo?!` |

  `Map<str, Foo!>`'s `get(key: K): V?` is `Foo?`: a stored `null` and a
  missing key are one absence, as they are read erased, through `Any?`.
  With `type M = Foo?`, `M!` is `Foo?!`.

* **The producer decides how many states a TS union keeps**, once, at the
  TS boundary. The IR always means what it says, so the bridge and every
  language honour a `T?!` wherever it appears. `--strict-nullable` (off by
  default) keeps three states:

  | TypeScript | default | `--strict-nullable` |
  |---|---|---|
  | `T \| null` | `T!` | `T!` |
  | `T \| undefined`, `x?: T` | `T?` | `T?` |
  | `T \| null \| undefined`, `x?: T \| null` | `T?` | `T?!` |

  `T | null` writes `null` in both modes, since TS rejects `undefined`
  there. By default, `T | null | undefined` writes `undefined`, which TS
  accepts, and its reads fold `null` into none. `any` and `unknown` are
  `Any` in both, whatever empties the union adds. A lib IR is produced in
  one mode.

  A property's setter takes its type less `undefined`, in both modes:
  `T!` where the type admits `null`, and `T` otherwise, so it is never
  `T?` or `T?!`. Not calling the setter is its `undefined`, and that
  writes nothing, so `null` is a value it writes, where an omitted
  argument passes the `undefined` that stands for it:

  | TypeScript | getter (default) | setter |
  |---|---|---|
  | `x?: T`, `x: T \| undefined` | `T?` | `T` |
  | `x: T \| null` | `T!` | `T!` |
  | `x?: T \| null`, `x: T \| null \| undefined` | `T?` | `T!` |

* `nullish` is a TypeScript-side tag, spelled `@tw-nullish`. It tells the
  producer to collapse a declaration's `null` into `undefined`, so reads
  and writes are plain `T?`.

Wire niches are in [§10](#10-primitives-and-validation) (scalars),
[§11](#11-sequences-and-memory) (sequences) and [§8](#8-enums) (enums).
Nullable references are `ref.null`.

Example:

```ts
class AbortSignal {}
interface RequestInit {
  get signal(): AbortSignal!;
  set signal(value: AbortSignal!);
}
```

* Reading `init.signal` when it's `null` gives the language
  `ref.null extern`. When it's `undefined`, the read is a `TypeError`, or
  `ref.null extern` too where the value is trusted (§10).
* Writing `ref.null extern` sets `init.signal = null`.

## 10. Primitives and validation

### The JS representation follows the IR type

The bridge sees only the IR, so each type determines its JS value:

* `i53`/`u53` are a JS number, validated as a safe integer in range.
* `i64`/`u64` are a JS bigint. Wasm → JS always produces a bigint. JS →
  Wasm also accepts an integral number in range (any integral double
  converts exactly).
* `bigint` is a JS bigint of any size, and JS → Wasm accepts only a bigint.
  It crosses as its limbs ([§11](#11-sequences-and-memory)).
* Everything else is as in [§3](#3-types).

The producer maps:

* `number` tagged `i64`/`u64` → `i53`/`u53`;
* `bigint` tagged `i64`/`u64` → `i64`/`u64`;
* untagged `bigint` → `bigint`, and the lib's `BigInt` → its box `BigInt`;
* untagged `number` → `f64`.

### Carriers (padding)

Each type smaller than a Wasm value rides in its natural Wasm type, and
validation enforces the narrower range:

| type | wire |
|---|---|
| `bool`, `i8`, `u8`, `i16`, `u16`, `i32`, `u32` | `i32` |
| `i53`, `u53`, `i64`, `u64` | `i64` |
| `f16`, `f32` | `f32` |
| `f64` | `f64` |

### Nullable scalars

A nullable scalar never forces boxing:

| type | absence |
|---|---|
| `bool?` | `i32` 2 |
| `i8?` `u8?` `i16?` `u16?` | `i32::MIN` |
| `i53?` `u53?` | `i64::MIN` |
| `f16?` `f32?` `f64?`, `i32?` `u32?` `i64?` `u64?` | the pair `(i32 present, T)` |

Floats have no niche: every bit pattern, NaNs included, is a value. Enum
niches are in [§8](#8-enums).

### Validation

A value from JS is either **validated**, tested against its type, or
**trusted** to be of it. Which one depends on whether the binding that
receives it is **trusted**, and on `validation` (a profile option, §12):

| `validation` | a trusted binding | an untrusted binding |
|---|---|---|
| `on` (the default) | validated | validated |
| `untrusted` | trusted | validated |
| `off` | trusted | trusted |

A trusted binding's values are built by the host to their declared types.
The IR says nothing of it; where the binding is declared decides:

* A global import (`tw:js/global`, a lib IR's included) is trusted.
* An import from a module whose specifier is a URL with a scheme other
  than the Fetch standard's fetch schemes (`about`, `blob`, `data`,
  `file`, `http`, `https`) is trusted: only the host provides
  `cloudflare:workers` or `node:fs`.
* Any other import is untrusted: a package (`"some-package"`), a path
  (`"./lib.mjs"`) or a fetched URL (`"https://esm.sh/x"`) is code the host
  loads, which may not match its declarations.
* An export is untrusted: code the host runs can call it with anything.

`untrusted` is the fast path for a host that keeps its declarations, and
still holds the rest to their types. Under `on` a trusted binding
validates too. Trust is the binding's, not the receiver's: a trusted
import's result is trusted even when its receiver is an object untrusted
code supplied. A value a box operation reads (`tw:unbox`, `tw:arr get`)
has no binding: it's validated unless `validation = off`, and
`tw:unboxUnchecked` is how a language trusts one (§13). A constant member
([§6](#member-forms)) is no value from JS: it's held to its type when the
IR is validated, and nothing tests that JS has it.

A function or future type has values of its own to convert: a callback's
arguments, a JS function's result, the value `get` reads (§16, §18). They
take the trust of the bindings whose signatures reach the type, through
any depth of arrays, tuples, enums, boxes, futures and function types.
The type is trusted when only trusted bindings reach it, and untrusted
once an untrusted binding does, or a box operation names it (`tw:box`,
`tw:unbox`, `tw:tryUnbox`, `tw:arr get`). So under `untrusted` a callback
that only trusted imports take has its arguments trusted, and one an
export returns has them validated. The trust is the type's, not the
value's: a type that goes both ways is validated wherever it's used.

Validated:

* **Every validation failure throws `TypeError`**: a wrong `typeof`, a
  non-integer, or an out-of-range value alike.
* There are no implicit Wasm conversions (no wrapping, no `ToInt32`), and no
  `bool` coercion.
* At a `T!`, `undefined` is a `TypeError`, at any depth the bridge
  validates (a box position included), unless it's a `T`: an `Any!`, an
  erased `T!` (which `box-none = null` folds into `ref.null` all the same),
  or an enum with an arm that takes it. Where the value is
  trusted instead, it reads as the absence.

Trusted, a value converts as a valid one does, with no test of its type:

* `bool` is JS truthiness, and `i8`, `u8`, `i16` and `u16` keep the low
  bits of the value (so `u8` 300 is 44). A carrier enum is its carrier.
* `i32`, `u32` and the floats cross as they are, and Wasm converts them
  (`ToInt32`, `ToNumber`).
* `i53`, `u53`, `i64` and `u64` are `BigInt(v)`.
* A `host` `str` is the value itself. Any other `str` is encoded, so it's
  the value if it's a string, else `String(v)`.
* `bigint`, a class, an interface, `Any`, a symbol and a JS function are
  the value itself.
* `T[]` copies `length` elements of the value, `arr<T>` and a tuple read
  its indices, and a `buffer` takes an `ArrayBuffer`, or a view's window.
  A value with no `length` is empty.
* `("tw:unbox", u8[])` takes every buffer ([§11](#11-sequences-and-memory)),
  and reading one as its bytes is the conversion, not a test: a
  `Uint8Array` is copied as a `u8[]` is, by its `length`, and an
  `ArrayBuffer` or any other view gives its bytes as it does for a
  `buffer`. A value that is neither and has no `buffer` is empty, whatever
  its `length`.

A trusted value of the wrong type is a broken contract, and what follows
is the language's to bear: it may read a wrong value, trap, or see whatever
the conversion throws (`BigInt(1.5)` is a `RangeError`). Two things hold
regardless: a carrier is within its wire type, with a narrow one in its
own range, and the language's memory and the bridge's own state stay sound,
since no allocation takes its size from an untested value: a length is read
as a `u32`, and one whose bytes don't fit the memory's pointer is a
`RangeError` before anything is allocated.

What the conversion itself needs runs in every setting:

* Dispatch: arm tests, overload resolution and the discrimination of a
  `throws` ([§7](#7-overloads-and-the-js-call-dsl), [§8](#8-enums), §15).
* A handle's lookup: a value that isn't a live wrapper of its class, or of
  a function the language provided, is a `TypeError` (§14). A `future` is
  paired the same way (§16).
* Absence: `T?` reads both `null` and `undefined` as none.
* A literal type an untrusted binding takes: no wire value carries it, so the
  comparison is all there is of it (§13).

Example: `setStatus(code: u16)` exported to JS.

| JS call | result |
|---|---|
| `setStatus(404)` | the language receives `i32` 404 |
| `setStatus(70000)` | `TypeError` |
| `setStatus(4.5)` | `TypeError` |
| `setStatus("404")` | `TypeError` |

For `size(): u53`, a JS result of `2 ** 53` is a `TypeError`. For
`id(): i64`, a JS result of `5` (a number) is accepted as `5n`.

## 11. Sequences and memory

### Sequence types

* `T[]` is the **typed array**, for the typed-array element types only, as
  a fresh copy in both directions, under every carrier (`host` included).
  The borrowed form is `*T[]`:

  | `T` | `i8` | `u8` | `i16` | `u16` | `i32` | `u32` | `i64` | `u64` | `f16` | `f32` | `f64` |
  |---|---|---|---|---|---|---|---|---|---|---|---|
  | JS | `Int8Array` | `Uint8Array` | `Int16Array` | `Uint16Array` | `Int32Array` | `Uint32Array` | `BigInt64Array` | `BigUint64Array` | `Float16Array` | `Float32Array` | `Float64Array` |

  There's no widening: `bool[]`, `i53[]`, `str[]` and `(u32, str)[]` are
  validation errors, and use `arr<T>` instead. The box `Vec<T>` has the same
  restriction.
* `arr<T>` is a JS `Array` of any element type, as a fresh copy in both
  directions. Its box is `Arr<T>`.
* `bigint` is laid out as `u64[]`: its two's-complement little-endian
  `u64` limbs, `(ptr, len)` in linear memory and `(array (mut i64))` in GC.
  A writer gives the fewest limbs that keep the sign, at least one (`0` and
  `-1` are one limb, `2^63` two). A reader accepts any length, and zero
  limbs are `0`. Under the `host` sequence carrier it's the host bigint
  itself, as an `externref`.
* `(A, B, …)` is a fixed-length JS Array, validated with `Array.isArray` and
  `length`.
* `*T[]` and `*mut T[]` (import parameters only) are **views**: the
  language's storage lent to the callee for the call, to read or to write
  ([below](#views-t-and-mut-t)).
* `buffer` is a JS `ArrayBuffer` or any view of one (a typed array or a
  `DataView`), and the language's bytes: it's laid out as `u8[]`, in every
  position a `u8[]` is.

  ```ts
  class Kv {
    put(key: str, value: buffer);
    get(key: str): buffer?;
  }
  ```

  * JS → language the bridge takes either, as a fresh copy of its bytes: a
    view gives exactly its window (`byteOffset`, `byteLength`), whatever its
    element type, and anything else is a `TypeError`.
  * Language → JS the bytes are a fresh `Uint8Array`.
  * `*buffer` (import parameters only) is the bytes as a `Uint8Array`, a
    view laid out as `*u8[]`.
  * It is exactly `ArrayBuffer | ArrayBufferView`, and nothing is lost by
    it: a parameter takes either class as the object itself through its
    derived variants ([§7](#7-overloads-and-the-js-call-dsl)), every one
    the same JS call, and a consumer may read it back as the two classes.
    A producer writes it wherever a union holds both, whatever else the
    union holds; `ArrayBuffer` alone, or a typed array alone, stays its
    class.
  * It has no box, so it isn't a type argument: there the two classes
    stay the two arms of an enum.
* `Uint8Array`, `ArrayBuffer`, `DataView`, `Uint8ClampedArray` and the other
  buffer types are ordinary classes (externref). They convert to and from
  memory through `("tw:box", T[])` and `("tw:unbox", T[])`
  ([§13](#13-boxes-reference-wire-types-and-generics)), with no other
  protocol names:
  * `tw:box` returns a fresh typed array of `T`'s class, which is also a
    valid value of that class;
  * `tw:unbox` accepts any typed array of `T`'s class (`Uint8ClampedArray`
    for `u8`), and for `u8[]` also an `ArrayBuffer`, a `DataView` or any
    other view, read as its bytes.

### Tuples in direct positions

A tuple parameter or result flattens into multiple values, recursively.
A nullable tuple adds a leading `i32 present`. So `f(p: (u32, (f64, bool)))`
has the wire parameters `(i32, f64, i32)`.

A struct ([§4](#structs)) is the tuple of its fields here and in every
layout below: `struct P { a: u32; b: (f64, bool); }` gives `f(p: P)` the
same wire parameters.

### Linear-profile layout

| type | wire (memory32) | wire (memory64) |
|---|---|---|
| `str` | `(i32 ptr, i32 len)` | `(i64, i64)` |
| `T[]` | `(i32 ptr, i32 len)` | `(i64, i64)` |
| `*T[]`, `*mut T[]` | `(i32 ptr, i32 len)` | `(i64, i64)` |
| `arr<T>` | see below | |

* `len` counts elements (code units for `str`).

`arr<T>` splits each element's flattened wire values into two strided parts:

* **memory**: the numeric values, packed with no padding, so the stride is
  the sum of their sizes.
  * Scalars use their native size (`bool`/`i8`/`u8` 1, `f16` 2, `i53`/`u53`
    8).
  * Pointers and lengths are 4 bytes (8 on memory64).
  * A table base is 4 bytes.
  * Nested descriptors (`str`, `T[]`, nested `arr<T>`) store their own wire
    values. A plain `(ptr, len)` descriptor is 8 bytes on memory32 and 16 on
    memory64.
  * Access is unaligned: the bridge uses a `DataView`, and the language uses
    unaligned loads.
* **table**: the reference values, in the externref table, with a stride
  equal to the number of reference values per element. A reference that
  isn't an `externref` (a GC string, array or `anyref` handle under a mixed
  profile) is stored externalized with `extern.convert_any`, and read back
  with `any.convert_extern` and `ref.cast`. That includes a payload enum's
  GC reference slots; slots the element's arm doesn't use are zero or null.

The wire is `(ptr, len)` when every value is numeric, `(base, len)` when
every value is a reference, and `(ptr, base, len)` when mixed. Splitting
avoids boxing scalars, because Wasm can't read a number out of an
`externref` without a call.

* A nullable scalar in an `arr<T>` memory part is stored as `(u8 present, T)`,
  packed like every other value there. Scalar niches exist only on the call
  wire; nullable references are `ref.null` in the table. The same
  `u8 present` byte leads a nullable tuple and a nullable carrier enum.
* An enum stores its `i32` index or arm in 4 bytes, then its numeric slots
  at their wire size (4 or 8 bytes); its reference slots go to the table. A
  carrier enum stores its carrier at native size.
* `align` (for `tw:realloc`/`tw:free`) is the element's natural alignment:
  1 for UTF-8 `str` bytes (2 for WTF-16), `size_of(T)` for `T[]`, and
  for an `arr<T>` memory part the alignment of its largest field. Access inside
  a packed part stays unaligned.
* A zero-length sequence never allocates or frees, in either direction. The
  sender passes `ptr = align` (dangling, as Rust's `NonNull::dangling()`)
  and a table `base` of 0, and the receiver ignores both when `len = 0`.

Nullable `T[]?`, `arr<T>?` and `str?` use `len = u32::MAX` (`u64::MAX` on
memory64).

Example: `arr<(u32, str, Request)>`, linear, memory32. Each element has the
numeric values `u32, ptr, len` (12 bytes) and one reference. The wire is
`(ptr, base, len)`, where `ptr` points to `len × 12` bytes and `base` to
`len` table slots. Element *i*'s `Request` is in table slot `base + i`.

### Allocation and ownership

The language exports allocation in Rust's model (the Component Model's
`cabi_realloc` shape):

* `tw:realloc(old_ptr, old_size, align, new_size) -> ptr`;
* `tw:free(ptr, size, align)`.

The bridge defines the externref table and allocates its slots (§14), and
the language imports the allocator: `("tw:table", "alloc")(n) -> base` and
`("tw:table", "free")(base, n)`. Both sides allocate and free through it,
and freeing a range clears it to null, so a freed slot roots nothing.
The language defines and exports the memory, by default as `memory`. The
name is configurable, so a bridge can share it with another binary.

**Ownership:**

* **Results** transfer ownership to the caller.
  * Import results: the bridge allocates with `tw:realloc` and
    `("tw:table", "alloc")`, and the language owns the result.
  * Export results: the bridge reads, converts, then frees with `tw:free`
    and `("tw:table", "free")`.
* **Import parameters** are borrowed for the call: the language owns them,
  and the bridge never frees them.
* **Export parameters** all transfer ownership to the language, as do the
  arguments of a callback it provides (`tw:call:F`).
  * The bridge allocates them with `tw:realloc` and `("tw:table", "alloc")`, and
    they're the language's from the moment the call is entered. It frees
    them, nested allocations included (an `arr<str>`'s strings), whether it
    returns or unwinds, and may keep them past the call.
  * The bridge frees them itself only when the call is never made: an
    argument failed to convert, the receiver isn't a live instance, or the
    spill wasn't empty ([§15](#15-exceptions)).
* A view (`*T[]`, `*mut T[]`), an import parameter only, lends the
  language's storage itself rather than a value: what the callee writes
  through a `*mut T[]` is in that storage when the call returns. The length
  is fixed.

### Views: `*T[]` and `*mut T[]`

A view lends the callee the language's own storage for the call, like
Rust's `&[T]` and `&mut [T]`: `*T[]` to read, `*mut T[]` to write into.
`T[]` is the owned copy beside them. JS sees a typed array of `T`'s class,
so `@js(args)` passes the parameter like any other:

```ts
class Crypto {
  getRandomValues(@js(unshared) buf: *mut u8[]);
}
class GPUQueue {
  @js(args = (buffer, offset, data))
  writeBuffer(buffer: GPUBuffer, offset: u53, data: *u8[]);
}
```

**The callee uses the array during the call only.** What it reads then is
the language's storage as it is, and what it writes through a `*mut T[]`
is there when the call returns. Past the call the array is nothing it can
rely on, which is all that lets a profile choose how to lend:

| profile | wire | the callee's typed array | `*T[]` | `*mut T[]` |
|---|---|---|---|---|
| a linear memory | `(ptr, len)` | over the memory | no copy | no copy |
| no memory, `vec = gc` | the GC array, as `T[]` | fresh | a copy | a copy, written back after the call |
| no memory, `vec = host` | `externref`, as `T[]` | the language's own | no copy | no copy |

* With a linear memory configured a view is `(ptr, len)` into it, whatever
  the `vec` carrier: a GC language with a memory lends its memory.
* With no memory a view is the `vec` carrier's `T[]`. A GC array can't be
  a typed array's storage, so the bridge copies it out, and for `*mut T[]`
  copies the typed array back over the same array after the call. A `host`
  typed array is passed as it is.
* `*T[]` says the callee only reads, `*mut T[]` that it writes too. Under
  a copy only a `*mut T[]` is written back, and a generator may lend a
  `*T[]` as shared and a `*mut T[]` as exclusive (Rust `&[T]`, `&mut [T]`),
  so a callee that writes through a `*T[]` is a declaration error.
* The producer writes `*T[]` for a `{@slice view}` hint and `*mut T[]` for
  `{@slice mut view}`, which says the callee writes into it: a hinted
  `getRandomValues(buf)` is `{@slice mut view}`, and fills the caller's
  array under every profile.
* A typed array's class is all a producer writes for it, as a
  parameter, a setter's value or an arm: `digest(data: Uint8Array)`
  declares no `digest(data: u8[])` beside it. Its copy is the
  language's: one binds the class from its own array where it copies one
  in (Rust's `&[u8]`, through wasm-bindgen), and another boxes the array
  first (`("tw:box", u8[])`, [§13](#boxes)).
* `*T[]?` and `*mut T[]?` are absent as `T[]?` is (`len = u32::MAX`,
  `ref.null`, or a null `externref`), and JS sees the absent value of the
  position.
* Over a memory it's **unsafe**: the typed array aliases the language's
  memory with no lifetime, and a callee that keeps it past the call reads
  whatever is there later. Generators expose such members as unsafe (Rust
  `unsafe fn`) where the language has the notion. Aliasing is the
  language's responsibility.
* Over a memory, views are created per call and never cached, since
  `memory.grow` detaches the buffer, and are bounds-checked:
  `ptr + len × size_of(T) <= memory.byteLength`, or `TypeError`.
* A view is used only in `@js(args)`.
* `@js(unshared)` says the callee rejects a view of a `SharedArrayBuffer`
  (TS `Uint8Array<ArrayBuffer>`, a WebIDL buffer without `[AllowShared]`).
  If the memory's buffer is a `SharedArrayBuffer` at instantiation, the
  bridge passes a fresh copy instead, and writes it back after the call for
  `*mut T[]`. It applies only over a memory: every copy is a fresh
  `ArrayBuffer`, and a `host` typed array is the language's to choose.
* Views are legal only in import parameters; anywhere else they're a
  validation error.

Multiple memories are out of scope.

### GC-profile layout

| type | GC wire |
|---|---|
| `str` (`gc`, WTF-16, the default) | `(ref $str)`, `$str = (array (mut i16))` |
| `str` (`gc`, UTF-8) | `(ref $str)`, `$str = (array (mut i8))` |
| `str` (`host`) | `externref`, holding a JS string |
| `T[]` | `(ref (array (mut T')))`: `T'` is `i8` for `i8`/`u8`, `i16` for `i16`/`u16`/`f16` (holding the `f16` bits), `i32`, `i64`, `f32` or `f64` |
| `arr<T>` | `(ref (array (mut E)))`. For a scalar `T`, `E` is `T'` as for `T[]`, with `i8` for `bool` and `i64` for `i53`/`u53`, so `arr<u8>` and `u8[]` are both `(array (mut i8))`. Otherwise `E` is the element's wire value when there's one; a struct of the values (fields immutable) when there are several; `externref` for references. A reference `E` is always `ref null` |
| tuple element | a precise struct: `arr<(u32, str)>` = `(array (mut (ref null (struct (field i32) (field (ref $str))))))` |
| nullable sequence | `ref null` |

* Storage follows the element type only. `arr` vs `T[]` decides only the
  JS side (an `Array` or a typed array). A box element (`arr<U8>`) is an
  `externref`, the erasable form.
* Every GC carrier type is a singleton rec group, so the bridge's types and
  the language's types are identical by structural canonicalization.
* The GC profile needs no `realloc`. The bridge copies between JS and GC
  arrays through a private scratch memory, looping `array.get`/`array.set`
  with loads and stores (there's no bulk GC↔linear copy). WTF-16 strings
  use `wasm:js-string` `intoCharCodeArray` / `fromCharCodeArray`.
* Lowercase types use precise layouts and carry no runtime type
  information: the bridge always knows them statically.

* GC arrays are always `(mut E)`, and struct fields are always immutable.
  Both sides emit exactly these definitions, so the types are identical.
* A reference element is `ref null` even when its type is not nullable
  (`arr<str>` on the `gc` carrier is `(array (mut (ref null $str)))`), since
  `array.new_default` needs a defaultable element and most GC languages
  build arrays that way. The bridge checks a non-nullable element non-null
  when it reads one.

## 12. Profiles

The **profile** is shared by the bridge generator and the language
generator. The IR is unchanged by it.

| setting | values |
|---|---|
| `vec` (`T[]`) | `linear` \| `gc` \| `host` |
| `array` (`arr<T>`) | `linear` \| `gc` \| `host` |
| `str` | `linear` + encoding (UTF-8 by default, WTF-16) \| `gc` + encoding (WTF-16 by default, UTF-8) \| `host` |
| handles | `linear` (`i32`/`i64`) \| `gc` (`anyref`) \| `host` (`externref`) |
| linear memory | none \| `32` \| `64`; defined and exported by the language (default name `memory`) |
| externref table | defined by the bridge and imported by the language, with its allocator (§14) |
| exception handling | `modern` (default) \| `legacy` |
| validation | on (default) \| untrusted \| off: which values from JS are validated (§10) |
| `box-none` | `null` (default) \| `unit`: an optional box's none in Wasm (§13) |
| termination flag | off (default) \| on |
| exported-class finalizers | on \| off |
| `results` | `multi` (default) \| `single` |
| `throws` | `tag` (default) \| `js` \| `status` (§15) |
| `jspi` | off (default) \| on: the language may suspend in `tw:future suspend` and `suspend_list` (§16) |
| `stack` | `language` (default) \| `bridge`: who keeps the language's shadow stack across a suspension (§16); `bridge` needs `jspi = on` and a linear memory |
| `tls.<export>` | a size in bytes: a per-thread static, by the global the language exports its address as, which each promising call has its own of (§16); needs `stack = bridge` |
| `refs` | `externref` (default) \| `index`: a reference on the core wire is an `i32` table slot (§13); not with `throws = js` |
| protocol names | defaults (§19), each overridable |
| `mangle` | off (default) \| `<module>`: what the language imports from the bridge is all of the one module, under C identifiers, as are its exports but those the toolchain or a `rename` names (§19) |

Presets:

* **all-linear** (Rust): every category linear, memory32;
* **all-GC**: every category `gc`, with WTF-16 strings, which the
  `wasm:js-string` builtins read and write directly;
* **all-host** (Kotlin/Wasm): every category `host`, no memory.

Kotlin also needs `box-none = null`: it reads `undefined` as null, so it
can't hold the unit box.

GC doesn't preclude a linear memory: a language may be GC for every category
and still configure a memory, or turn GC off per category. A view is into
the memory when there is one, and otherwise the `vec` carrier's
([§11](#views-t-and-mut-t)).

With `host` strings, the language uses JS strings natively through
`wasm:js-string`. There `str` and `Str` share the wire type `externref`;
`str` only adds the static guarantee that the value is a string, as far as
it was validated (§10).

With a `host` carrier, the value crosses as one `externref` holding the JS
value itself, for languages whose interop can name no GC types (Kotlin/Wasm
externals take only primitives and `externref`):

* `T[]` is a typed array, and the bridge copies it in both directions
  rather than hand over the caller's, so neither side sees the other's
  later writes. A view (`*T[]`, `*mut T[]`) passes the caller's own typed
  array, so the callee reads it uncopied and its writes land in it.
* `arr<T>` is a JS array whose elements are the JS values of `T`. Each
  crossing is a fresh value, so the receiver owns it. From JS that holds
  at every depth: an element that is an `arr<T>`, a tuple, a `T[]` or the
  payload of an enum's arm is validated as its own type is (§10) and
  copied in turn, so the language holds none of the caller's arrays.
  Trusted, the same arrays are copied, untested. An empty stays the one
  it is, and so does a value with no type to convert it by: a box (§13),
  an `Any`, an erased `T`, or what a `@js` arm or a `@fallback` takes.
* A handle is the language object externalized (`extern.convert_any`),
  which the bridge treats as opaque. As in GC, no finalizers are needed.

**memory64:** pointers, lengths, handles (linear) and the `tw:realloc` /
`tw:free` arguments become `i64`, descriptors become 16 bytes, and the niche
becomes `len = u64::MAX`. Table indices stay `i32`.

The handle carrier is a per-category setting like the others, so a language
can be GC for every category or turn GC off for handles alone.

### `results = single`

A capability fallback for languages that can't declare multi-value
functions (Kotlin/Wasm), not a performance option: `multi` is the fast
path, since the bridge returns a JS import's extra results through a
scratch return area. It applies to every core function between the
language and the bridge whose flattened results are more than one value,
in both directions: IR imports
and exports, callback trampolines and calls, and the `tw` protocol
operations (`tw:future` `new`, `get<T>` and `states`,
`tw:unbox`, `tw:arr get<T>`, `tw:err`). Multi-value parameters are unaffected.

* The language declares slot 0 as the only result. Slots `1..n` go through
  the **spill**.
* **The language calls an import:** the import returns slot 0 with slots
  `1..n` on the spill. Straight after the call, the language pops each with
  `("tw:ret", "<vt>")() -> <vt>`, in slot order.
* **The bridge calls a language export:** the language pushes slots `1..n`
  in slot order with `("tw:ret", "push:<vt>")(v)`, then returns slot 0. The
  bridge drains the spill right after the call.
* `<vt>` is `i32`, `i64`, `f32`, `f64` or `externref`. A slot of another
  reference type (a GC carrier) can't spill, so its member is unsupported
  under `single`.

Order is slot order both ways: from the language's side the spill is first
in, first out within a crossing. It's empty at every crossing boundary:

* the bridge checks it's empty before each spilled import and each
  `throws = status` import, and before and after each export that spills
  results, that may leave a `throws = js` or `throws = status` error, or
  that the bridge module calls (one with GC positions, or a promising
  call, [§16](#16-async));
* reading a slot that wasn't pushed, overflowing, or leaving slots unread
  throws a `TypeError` and resets it;
* an exception unwinding out of an export resets it: one Wasm catches in
  the bridge module, and any other, a trap or an exception the engine makes
  uncatchable (V8's stack overflow `RangeError`), in the JS glue once it
  reaches the export's JS frame.

Storage is the bridge's: `externref` slots in the `tw:table` range
`[stack_base, const_base)` (§14), growing down from `const_base`, and numbers
in 8-byte slots of the bridge's scratch memory. Each crossing's spill fits in
127 references and 64 numbers. Under `refs = index` a spilled reference is a
number, a table slot (§13): the language pops it with `("tw:ret", "i32")`
and owns it as a result, and the spill fits in 64 references and numbers
together.

## 13. Boxes, reference wire types and generics

### Boxes

A box (`Bool`, `I8` … `F64`, `Str`, `BigInt`, `Unit`, `Vec<T>`, `Arr<T>`, `Tuple<A, B>`) is
an **opaque value of the bridge**. It's a single `externref` in every
profile, it is never converted, and its parameters name unboxed inner types
(`Vec<u8>`, `Tuple<str, u16>`).

* The language never builds or inspects a box. The bridge does it through
  derived operations:
  * `("tw:box", T)`: `(T wire) -> externref`. It copies out, for example
    into a JS array.
  * `("tw:unbox", T)`: `(externref) -> T wire`. It runs a type test and
    throws `TypeError` on mismatch, then copies into the language's carrier
    and validates. `tw:unbox T?` reads both `undefined` and `null` as none, and
    `tw:unbox T!` `null` alone.
    With `validation = off` it's `tw:unboxUnchecked`.
  * `("tw:unboxUnchecked", T)`: the same with the value trusted (§10), in
    every setting, for a language that knows the type already. It still
    reads both empties as none.
  * `("tw:is", "nullish")` and `("tw:is", "undefined")`:
    `(externref) -> i32`, since Wasm can't compare externrefs. A `T?` box's
    presence test is `nullish`. A `T?!` box's outer none is
    `ref.is_null`, and its inner none is `undefined`.
  * `("tw:const", "unit")`, `("tw:const", "true")` and
    `("tw:const", "false")`:
    `() -> externref`, the unit box (`undefined`) and the `Bool` boxes. The
    bridge module
    serves them, so the call is Wasm to Wasm. They're the portable form of
    the externref table's constants (§14), and the two are equivalent: a
    language that reaches the table reads `table.get(const_base)`, `+ 2` and
    `+ 3` instead, the fast path.
* **A box is an ABI value with a normative representation.** The bridge
  does every conversion, so the Wasm ABI stays pure:
  * the host aggregates (`Str`, `Arr<T>`, `Vec<T>`, `Tuple<…>`) and class
    references are encapsulated host references, operated on only through
    imports;
  * a number box (`I8` … `U32`, `I53`, `F16` … `F64`) in an `anyref`
    position is an `i31ref` when its value is integral and fits (by value,
    not by type), and the host number otherwise. A language reads one with
    `i31.get_s`/`i31.get_u` and makes one with `ref.i31`, with no call;
  * `I64` and `U64` are the host bigint;
  * `Bool` is the host boolean, never an `i31ref`: in an erased position the
    bridge has no type to read one with;
  * `Unit` is the host `undefined`, and `ref.null` under
    `box-none = null`.

  The language knows every box's type, but the bridge knows it only in mono
  positions, so an erased box describes itself, and only numbers share
  `i31ref`.
* **Boxes are lazy**: a box is the faithful host value, and every check
  waits for `tw:unbox`. Nothing is tested when a box crosses a position,
  so a non-null `Str` position passes `undefined` through, and
  `tw:unbox str` then throws. Only none is normalized, as `box-none` says
  (below). `("tw:box", T?)` writes none as the box's none. Host containers
  stay raw: an `Arr<T?>` element or a `Tuple` field keeps its empty, and
  `tw:arr get<B?>` normalizes it as `tw:unbox` does. The JS API's
  conversion to `anyref` gives the `i31ref` form.
* **A box's none is the profile's `box-none`** (§12). Which empty a none
  is in JS is the bridge's to write.
  * `null` (default): an optional box's none is `ref.null` everywhere in
    Wasm. On entry, the bridge maps `undefined` and `null` to `ref.null` at
    `T?` box nodes and erased positions, where a `T!` box node takes
    `null` alone; a non-optional box node stays faithful. On exit,
    `ref.null` writes the node's default (`undefined`, or `null` for a
    `T!`), and `undefined` at a bare erased position.
    `("tw:const", "unit")` is only a value constant, read as none.
    The loss is empties through erased positions: an `Any` `null` read
    through an erased `Arr<T>` goes back out as `undefined`.
  * `unit`: a language writes an optional box's none as the unit box. At a
    concrete `T!` node, the bridge writes a box holding unit as
    `null`, by an `=== undefined` test that needs no `T`. Everything else
    is faithful: default nodes, erased type arguments, and received boxes
    passed back (a received `null` goes back as `null`). A `T?!` box's
    outer none is `ref.null` and its inner none unit. `null` is `ref.null`.
* A box's host representation, its JS binding:

  | box | host value |
  |---|---|
  | `Unit` | `undefined` |
  | `Bool` | boolean |
  | `I8` … `U32`, `I53`, `U53`, `F16` … `F64` | number; an `i31ref` in `anyref` positions when integral, in [−2³⁰, 2³⁰) and not −0 |
  | `I64`, `U64`, `BigInt` | bigint |
  | `Str` | string |
  | `Vec<T>` | the typed array of `T`'s class |
  | `Arr<T>` | an Array of `box(T)` |
  | `Tuple<A, …>` | a length-n Array of `box(A)`, … |
  | an enum `E` | its arm's host value: a unit arm's `@js` literal, a carrier enum's number, a payload arm's `box(payload)`, `@fallback`'s raw value |
  | a class, interface, `Any`, `Symbol` or JS function | itself |
  | `future<T>` | a Promise of `box(T)` |
  | an exported class, a callback the language provides | its wrapper; `tw:unbox` recovers the handle |
* Boxes are **values**, not classes:
  * `Vec<u8>` has no identity, and may be copied;
  * `Uint8Array` is an object with identity and an API.

  They stay distinct types even though both are externrefs.
* Scalar boxes are legal in any position.

`Arr<T>` boxes can be read without a full copy through the `tw:arr` group:

| import | signature | meaning |
|---|---|---|
| `("tw:arr", "len")` | `(externref) -> i32` | the length, as `u32` |
| `("tw:arr", "get<T>")` | `(externref, i32 index) -> W(T)` | one element, converted as `("tw:unbox", T)` converts it; a value that isn't an array, or an out-of-range index, is a `TypeError` in every setting |
| `("tw:arr", "get<B>")` | `(externref, i32 index) -> externref` | for a box element type `B` (`get<Str>`, `get<Arr<u8>>`), the element itself as a box, unconverted; `get<B?>` reads an empty as `ref.null` |

More operations are future work.

Unboxing in the GC profile: a JS string goes into `$str` with
`intoCharCodeArray`. An `arr<T>` goes into a precise GC array.

### Reference wire types

A reference's wire type follows what the value **can be**:

| the value can be | linear | GC | `refs = index` |
|---|---|---|---|
| only a host value: classes, interfaces, `Any`, boxes, `future`, a JS function received | `externref` | `externref` | `i32` slot |
| a language object: handles ([§14](#14-handles)) | `i32` (`i64` on memory64) | `anyref` | `i32` (`i64` on memory64) |
| erased `T`: a box, a host reference or a wrapper | `externref` | `anyref` | `i32` slot |

The linear and GC columns of handles and erased `T` follow the handle
carrier setting ([§12](#12-profiles)). With `host` handles, both are
`externref`, and a language object crosses externalized. Erased `T` is
`anyref` in GC for its `i31ref` number boxes. It never holds a language
object: a handle enters an erased position only through `("tw:box", C)`, as
its wrapper (below).

* `Cache#put(Request,Response)` has the same wire, `(externref externref
  externref)`, in both profiles.
* From an erased (`anyref`) position, the language converts to `externref`
  with `extern.convert_any` before calling `("tw:unbox", T)`. The JS API
  maps an externalized `i31` back to a number.

Under `refs = index` ([§12](#12-profiles)) every `externref` on the core
wire between the language and the bridge, in every operation of §19, is an
`i32` slot of the externref table ([§14](#14-handles)) instead, with null as
slot 0. It's for a linear language whose toolchain can't hold an
`externref` (Go, with `results = single` and `throws = status`): it needs
every category linear, and not `throws = js`, since a JS exception would
enter the language as an `externref`. The bridge converts in its Wasm
module, so a crossing stays Wasm to Wasm. A slot follows its value's
ownership (§11):

* a reference result is a new slot that the receiver owns and frees: the
  language for an import's, the bridge for an export's;
* an import's reference parameter is borrowed for the call, and an
  export's is the language's;
* a tag's message slot moves with the exception: whoever catches it as a
  tag frees it, and the bridge frees it when it leaves the language through
  an export or a callback;
* under `throws = status`, each read of the kept exception,
  `("tw:err", "get:")`, and of a status-1 error's message is a new slot the
  language owns, 0 for a foreign exception's, and `("tw:err", "set:")`
  borrows its slot, 0 for the kept exception (§15). The bridge holds the
  kept exception and the error set itself, never in a slot, so an entry
  that returns or unwinds leaves none behind;
* an entry's reference results are the bridge's even when a pending error
  replaces them, so the bridge frees those slots too;
* `("tw:const", "unit")`, `"true"` and `"false"` return the constants'
  static slots, which freeing leaves alone, as it does slot 0.

`Cache#put(Request,Response)` is `(i32 i32 i32)` under `refs = index`.

In every profile, a language handle enters an erased position only as its
JS wrapper ([§14](#14-handles)): `("tw:box", C)` makes or reuses the wrapper
(only reuses it for a class with an imported base, §17), and
`("tw:unbox", C)` returns the handle (a `TypeError` if the value isn't a
live wrapper of `C`). This is symmetric with boxes. Unless
`validation = off` (§12), the bridge rejects a raw language object
reaching JS from an erased position with a `TypeError`. The same
holds for a callback type `F`. `("tw:tryUnbox", C)` is `(externref) ->
W(C?)`: the handle, or none when the value isn't a live wrapper of `C`,
without an exception. It takes only a class with handles or a function
type.

### Mono generics (concretized, usage-driven)

The bridge is generated **after** the language module is compiled, so it
derives each concrete variant from the language's imports, and never
enumerates them.

* A concrete variant carries its type arguments in the key (§6):
  `Map#get<Str,f64>(K)`. The bridge substitutes them into the generic
  signature and reuses the per-type converters. An argument's empties
  are under the ones written on its parameter ([§9](#9-nullability)):
  `Map#get<str,Foo!>(K)` returns `Foo?`.
* **Concrete bounds** `<K in (Str, f64)>` give a finite set of allowed
  concretizations. The bridge rejects any other. Languages without
  per-instantiation import names can enumerate the set as overloads. With
  no bound, any type is allowed.
* **Exports** work the same way in reverse: a generic export the language
  exports under its erased key is erased; otherwise each mono variant it
  exports (`util.id<u32>(T)`) is an overload of the JS member, dispatched
  on its arguments in the bound's order. Variants the arguments can't tell
  apart (`make<T>(): T`) are an error, and so are mono variants of a generic
  exported class's members, since JS can't name an instance's type
  arguments.
* Generators may take an instantiation list
  (`--instantiate 'Map<Str,f64>'`).
* Zena: `@external` names templated per instantiation
  (`@external("tw:js/global", "Map#get<{K},{V}>(K)")`).

### Erased generics

* There's exactly one ABI per generic member. Every `T` is a box, a host
  reference or a handle's wrapper, carried as `anyref` in GC and
  `externref` in linear. An enum crosses as its box, through `("tw:box",
  E)` and `("tw:unbox", E)` (`Map<Str, Mode>`).
* The box representation (above) lets a language skip a call where it's
  identical by definition:
  * a number box in an erased (`anyref`) position that is an `i31ref` is
    read and made directly, and `tw:unbox` of any number box type accepts
    one whose value fits it (an `F64` box holding `3` is an `i31ref`);
  * under the `host` string carrier, `Str` ≡ `str`;
  * a `Bool` box is the table's `true` or `false` constant, or
    `("tw:const", "true")`/`"false"` in the bridge module, with no JS call;
  * JS class references aren't boxes, and pass through erased positions
    as-is. A language handle goes through `tw:box` and `tw:unbox` (above).
* The cost is one bridge call per box/unbox, on erased paths only.
  Converting to a JS value has to happen anyway.
* An erased `T` is `Any`, which holds both empties: TS's `<T>` can be
  `undefined`. An empty written on it stays (`T?` is `Any?`).
* A type parameter names nothing outside its member, so a derived
  operation on a type that names one is its erasure's, in name and in
  wire: each type parameter is `Any`, under the empties written on it
  (`keys(): Arr<T>` is unboxed through `("tw:unbox", "arr<Any>")`). A
  type parameter named like a declaration is erased all the same.
* A future of an erased `T` is read and resolved on its erasure
  ([§16](#16-async)), and a function type over one is called on its
  erasure ([§18](#18-callbacks)).
* The enum of a union over a type parameter has an `Any` arm in its
  place, tested after the others ([§8](#unions)): `T | number[]` reads
  an array as its second arm, whatever `T` is.

### Recursion that grows

From `Grow<f64>`, with `type Grow<T> = fn(Grow<arr<T>>);`, the function
types a value reaches have no end ([§3](#type-aliases)). Each has a
finite layout and operations of its own, so what has no end is only the
list of them. Nothing makes that list: a layout stops at the back-edge.

```ts
type Grow<T> = fn(Grow<arr<T>>);
type Feed<T> = fn(T, Feed<arr<T>>);
grow(g: Grow<f64>);
feed(f: Feed<f64>);
```

* **A reference is its instantiation**, as any alias's is. `Feed<f64>`
  takes an `f64`.
* **Its back-edge is the alias's erased reading**: the alias with each of
  its type parameters `Any`, whatever the back-edge's arguments. The
  back-edge of `Feed<f64>`, written `Feed<arr<f64>>`, is `Feed<Any>`. A
  value typed by a type parameter is a box there, as any erased `T` is,
  and the erased reading's own back-edge is itself: one function type.
* **A protocol name spells the back-edge so**, since an operation is
  laid out from its name. `Feed<f64>` is `fn(f64,Feed<Any>)`, and
  `Feed<Any>` is `fn(Any,Feed<Any>)`. `feed` above reaches those two,
  with the trampolines `tw:call:fn(f64,Feed<Any>)` and
  `tw:call:fn(Any,Feed<Any>)`, and `("tw:call", "fn(Any,Feed<Any>)")`
  for the JS function either is given. `grow` reaches one,
  `fn(Grow<Any>)`, which every instantiation of `Grow` is.
* A member's key doesn't change. It spells the back-edge as written,
  `feed(fn(f64,Feed<arr<f64>>))`, and its wire is a function value's.
* **A deeper instantiation is the language's to name.** The bridge
  provides each operation a language imports, as it does a mono variant
  (above), and lays it out from its name:
  `("tw:call", "fn(f64,Feed<arr<f64>>)")` calls a JS function with an
  `f64` and a language function of `Feed<arr<f64>>`, whose trampoline is
  `tw:call:fn(arr<f64>,Feed<Any>)`. So a language that monomorphises
  reaches as deep as the types it writes, and no member needs it to: a
  member's layout names nothing past a back-edge but the erased reading.
* What lists the function types a value reaches ends there: the lowered
  JSON lays out each erased reading once, and the bridge sorts it by
  trust (§10) once.
* Recursion that cycles is unaffected. Its back-edge is the reference
  written (`tw:call:fn(Next<f64>,f64)->f64`).

### Bounds

* `T: C` is a subtype bound (TS `<T extends C>`).
* `T in (A, B)` is a concrete bound: a finite set of allowed
  concretizations. A one-element set is `T in (A)`. An element is a
  type, listed once however it's named: with `type Unit = TimeUnit;`,
  `TimeUnit` and `Unit` are one element, and listing both is a
  validation error.
* `K in keyof M` is a key bound: the literal types of `M`'s property names
  ([Keys](#keys)).

The IR has no generics mode flag.

### Defaults

A type parameter may have a default, after its bound: `T = D`, `T: C = D`,
`T in (A, B) = A`.

```ts
interface Fetcher<T = unit> {}
class D1PreparedStatement {
  all<T = Record<Any>>(): future<D1Result<T>>;
}
```

* The default is the **erased type**. A generator that erases reads an
  erased or uninferrable parameter as its default, else its bound, else
  `Any` (above). A mono generator uses it for an argument the language leaves out.
* A type reference still gives every argument, so keys always carry the
  full list: the producer writes defaults out (`Fetcher<unit>`).
* A default may name the parameters before it. An `in` bound's default is
  one of its elements, whether or not a reference leaves it out, and is
  read as an argument is: `<U extends "hour" | "minute" = "hour">` is
  `U in (HourOrMinute, Hour) = Hour` ([§8](#8-enums)).
* A default is stated as the source writes it, an alias over the
  parameters before it included ([§3](#type-aliases)). One that is a
  union alias over them is the alias's enum, which has no parameters to
  take them ([§8](#unions)):

  ```ts
  enum CfProperties { Incoming(Incoming<Any>); Init(Init); }
  class Request<CfHostMetadata = Any, Cf = CfProperties> {}
  ```

  A use that leaves `Cf` to its default writes the default,
  `Request<Any, CfProperties>`, so it's the declaration's default, under
  one key.
* Erased, a default over type parameters is read as any type over them
  is: each parameter it names is its own erasure.

Example: Kotlin, erased, `Map<Str, Tuple<u32, bool>>`.

1. `map.set("a", Pair(7u, true))`: Kotlin calls `("tw:box", "Str")` and
   `("tw:box", "(u32,bool)")`, then `("tw:js/global", "Map#set(K,V)")`
   with `(externref, anyref, anyref)`.
2. `map.get("a")` returns `anyref` holding the JS array `[7, true]`,
   unconverted.
3. Kotlin knows `V` statically, and calls `("tw:unbox", "(u32,bool)")`,
   which validates and returns `(i32 7, i32 1)`.

### Keys

A literal type, a key bound and an index state what TypeScript's
`K extends keyof M` and `M[K]` do: a value picks a property, and the
property types the rest of the signature.

```ts
class Event {}
class MessageEvent extends Event {}
interface Record<V> {
  @js(index) at(key: str): V?;
}
interface WebSocketEventMap {
  get message(): MessageEvent;
  get close(): Event;
}
class EventTarget<EventMap: Record<Event> = Record<Event>> {
  addEventListener<Type in keyof EventMap>(type: Type, handler: fn(EventMap[Type] = Event));
}
interface Model {
  get inputs(): str;
  get outputs(): f64;
}
interface AiModelList {
  get "text-model"(): Model;
}
class Ai {
  run<Name in keyof AiModelList>(model: Name, inputs: AiModelList[Name]["inputs"] = str): future<AiModelList[Name]["outputs"] = f64>;
}
```

* **A literal type** is a string, number or boolean literal in type
  position: `"message"`, `1`, `true`. It is a key, and never the type of
  a value: its one value doesn't cross. It stands only where a type is
  named:

  | a literal type is | as in |
  |---|---|
  | a type argument | `GetOptions<"text">` |
  | an element of an `in` bound | `Units in ("hour", "minute")` |
  | a row of a `match`, or the row's type | `match Units { "hour" => "hours", "minute" => "minutes" }` |
  | an index's key | `M["message"]` |

  An alias of one (`type One = "message"`) is the literal wherever it's
  named there. Where a value crosses, a literal type is a validation
  error, written out or through an alias: a parameter, a result, a
  getter, a setter's value, a callback's parameter or result, an array's
  or a tuple's element, a future's value, an arm's payload, and under `?`
  or `!`. What a source types by one literal there is the enum of that
  literal ([§8](#unions)), in every one of them: `c1(t: "screen")` is
  `c1(t: C1T)` with `enum C1T { @js("screen") Screen; }`, a parameter
  that takes one value, and `mode: "byob"` a getter and a setter of
  `OptsMode`, which a fill gives its one value (`mode = "byob"`).
* **A value has a literal type only through a type parameter**: a key
  parameter in a mono variant (below), or a parameter a literal
  argument instantiates (`Box<"a">`'s `get v(): T`). There the bridge
  supplies the value to JS, and checks a value from JS against it with
  `===`. No member writes a literal type as a value's, so none has one
  that an erasing reading crosses as its primitive and a mono reading
  doesn't cross at all.
* A type whose name the text would quote is written from the root in
  type position (`."content-type"`), since a lone string is a literal
  type. A literal a union holds is a unit arm of its enum
  ([§8](#unions)), and no literal type.
* **`K in keyof M`** bounds `K` to the literal types of `M`'s property
  names. `M` is a class or an interface, an alias of one, or a type
  parameter bounded by one. Its properties are its getters, its own before
  its parents'. An interface nothing names but as a map is a
  [`type interface`](#type-interfaces), which has those getters alone.
  An `M` with an `@js(index)` getter (a `Record`) is open: every string
  is a key, and each has the getter's value.
* **`M[K]`** is the type of the property `K` names: `K` is a key
  parameter or a literal type, and indexes chain (`M[K]["inputs"]`).
* **`M[K] = T`** states what a lookup reads as where its key is erased.
  A lookup that leaves a key a parameter states it, once, after the last
  index of its chain (`M[K]["inputs"] = T`), and one by literal keys
  alone is its property and states none. `T` runs to the end of its slot,
  so the lookup is parenthesized under a postfix or as an arm: `(M[K] =
  T)?`. In a type parameter's bound the first `=` states `T` and a second
  the default: `<V: M[K] = T = D>`. Every property the lookup reads is a
  `T`, for each map `M` may be: its type, less empties `T` has too; an
  arm of the enum `T` names; a class that is or extends the class `T`
  names; or anything, for `Any`. A type parameter of the map counts as
  any value. `T` is no part of a member's key.
* **A mono variant** gives a key as a type argument, a literal type, after
  those of the class: `EventTarget#addEventListener<WebSocketEventMap,"message">(Type,fn(EventMap[Type]))`.
  Its key parameter has no wire value, and each index is that property's
  type: here `fn(MessageEvent)`. A literal that names no property of a
  closed map is a link error. A variant that leaves a key a value gives it
  `str`: the key crosses as a string, and each index reads as the
  member's does erased, whatever map the variant gives.
* **Erased**, a key parameter is a `str`, and `M[K] = T` is `T`: a
  generator that erases keys reads the lookup as the type it states, and
  one that keeps them as the property. The key is still the keyed
  member's: `EventTarget#addEventListener(Type,fn(EventMap[Type]))` takes
  `(externref, str, fn(Event))`.
* A key parameter has no default, and an arm can't name one: a union
  over an index is an overload per member (§7).

### Associated types

A type can vary with a concretely bounded parameter by more than
substitution: TS `PluralizeUnit<Units>` is a different union for each unit
set. An **associated type** tabulates it, one row per element of the bound:

```ts
interface RoundingOptions<Units in (AnyUnit, DateUnit, TimeUnit)> {
  type PluralUnit = match Units { AnyUnit => PluralAnyUnit, DateUnit => PluralDateUnit, TimeUnit => PluralTimeUnit };
  get smallestUnit(): PluralUnit?;
  set smallestUnit(value: PluralUnit);
}
```

* `match` names a type parameter of the class or interface that has an
  `in` bound. The rows are exhaustive: one per element of the bound, in
  the bound's order.
* A parameter passed on to another declaration (`extends
  RoundingOptions<Units>`) instantiates it at each element of its own
  bound, so that declaration's bound holds them too.
* Inside the declaration, the associated type is a type that takes no
  arguments. Its name is unique among the declaration's type parameters
  and associated types, and a row can't name an associated type.
* A **mono** consumer substitutes the row for the argument:
  `RoundingOptions<DateUnit>`'s `smallestUnit` is `PluralDateUnit?`.
* An **erased** consumer reads the first row. The producer puts the
  parameter's own constraint, the union of the bound (`AnyUnit`), first.
* Keys spell an associated type by its name, like a type parameter, and
  a mono variant's type arguments are the real parameters' only:
  `RoundingOptions#set:smallestUnit<DateUnit>(PluralUnit)`.
* Rust generators can emit a trait with the associated type and one impl
  per row.

## 14. Handles

A **handle** is a language-owned value held by JS: a callback's environment,
or an instance of an exported class. Its wire type follows the profile:
`i32` (a pointer; `i64` on memory64) in linear, `anyref` in GC, and the
externalized object (`externref`) with `host` handles. A nullable
handle (`Counter?`) is `0` in linear, since handles are non-null pointers,
and `ref.null` in GC.

* The bridge wraps a handle in a JS value (a function, or an exported-class
  instance). **Pairing:** the same handle yields the same JS value while it's
  alive, so `removeEventListener` works. In a typed position the bridge
  wraps a handle itself; into an erased one, the language boxes it with
  `("tw:box", C|F)` first ([§13](#13-boxes-reference-wire-types-and-generics)).
* A wrapper is made when its handle first crosses to JS, and made again if
  it was collected while the language kept the handle, since a wrapper with
  no state of its own can be recreated unobservably. That holds for every
  callback and for a base-less exported class. An exported class with an
  imported base is the exception: its wrapper comes only from `tw:new`
  ([§17](#17-exports)).
* **Finalizers (linear only):** the bridge registers each wrapper with a
  `FinalizationRegistry`. Collecting the wrapper calls the language's drop
  export (`tw:drop:fn(Event)`, `tw:drop:Counter`). In GC the wrapper and the
  language object are collected by the same GC: no finalizer, no drop
  export.
  * For exported classes, finalizers are a profile option.
  * The drop releases JS's reference to the handle, and no more: the
    language owns the handle. JS holds its reference for as long as the
    wrapper lives, so a call may use the handles it's passed while its JS
    frame is on the stack. Past that (a call parked under JSPI, an async
    method that has returned its future, [§16](#16-async)) the wrapper can
    be collected and its drop run, so the language takes its own reference
    to a handle it uses there. The bridge keeps nothing alive for it.
* **Language-side end of life:** the language calls `("tw:destroy", F)` or
  `("tw:destroy", C)`, of type `(handle)`. The bridge then:
  1. marks the wrapper dead, so later calls throw `TypeError` without
     reaching the language (no use-after-free);
  2. unregisters the finalizer (no double free);
  3. removes the pairing entry, so a reused pointer gets a fresh wrapper
     (from `tw:new` for a class instance with an imported base, §17).

  The wrapper stays a valid JS value. In GC, `destroy` revokes the wrapper
  early but frees nothing.
* **`@once`** (a semantic attribute on a callback-typed parameter) enforces
  at most one call: the bridge destroys the wrapper automatically after the
  first call. It gives no at-least-once guarantee; the finalizer still
  applies in linear. Anything that needs completion uses `future`.

`@once` is written inline before the parameter:
`then(@once cb: fn(Response))`.

Example: Rust, linear.

```rust
let cb = Closure::new(move |e: Event| count.set(count.get() + 1));
target.add_event_listener("click", &cb);
drop(cb);
```

* `add_event_listener` passes the handle (`i32` `0x1a40`). The bridge makes
  or reuses the JS function and registers it.
* `drop(cb)` calls `("tw:destroy", "fn(Event)")(0x1a40)`.
* A later click throws `TypeError` from the dead function, and the language
  is never entered.

### The externref table

The externref table is split into ranges, wasm-bindgen heap style:

```text
0 .. stack_base .. const_base .. heap_base ..
```

| range | holds |
|---|---|
| `[0, stack_base)` | reserved; slot 0 is null |
| `[stack_base, const_base)` | the spill (§12 `results = single`), growing down from `const_base` |
| `[const_base, const_base + 4)` | the constants `undefined`, `null`, `true`, `false`, in that order |
| `[const_base + 4, heap_base)` | reserved |
| `[heap_base, ..)` | the slots `("tw:table", "alloc")` hands out |

* The bridge defines the table, and the language imports what it uses of
  it from `tw:table`: the table as `table` (a minimum of at most `132`, and
  no maximum), the bases as the immutable `i32` globals `stack_base`,
  `const_base` and `heap_base` (`1`, `128` and `132`), and the allocator.
  Tables are 32-bit indexed, so the bases and slots are `i32` under memory64
  too.
* The language never grows the table, and writes only the slots it owns:
  those it allocated, or the bridge handed it.
* The bridge instantiates before the language and stores the constants, so
  they're valid from the language's start function on.
* The constants are the index form of `("tw:const", "unit")`, `"true"`
  and `"false"` (§13), and equivalent to them: `table.get(const_base)` is
  the unit box. They're the fast path for a language that reaches the
  table; the function imports are the portable form.
* The bridge's allocator owns `[heap_base, ..)`, and both sides allocate
  through it: `("tw:table", "alloc")(n) -> base` returns `n` contiguous
  slots (0 for `n = 0`), and `("tw:table", "free")(base, n)` clears `n`
  slots to null and recycles them. A range is freed whole or in parts, one
  slot at a time if need be. A single slot is O(1), and a run never scans
  live slots, so neither slows as live slots grow.
* A language that can't `table.get` or `table.set` (`refs = index`, Go)
  reaches its slots through three more imports:
  * `("tw:table", "dup")(slot) -> slot` copies a reference into a new slot
    it owns (0 for null), for a value it holds twice.
  * `("tw:table", "is_null")(slot) -> i32` tests one, for a null inside a
    reference run (an `arr<T>`'s elements, §11), which isn't slot 0.
  * `("tw:table", "copy")(dst, src, n)` is `table.copy`, for the run of an
    `arr<T>` it builds. `src` is any `n` slots it may read, which stay as
    they were: its own, ones it was lent, the constants or slot 0 (null).
    `dst` is `n` live slots it owns, whose references are overwritten,
    not freed. Unless `validation = off` a `dst` that isn't traps.
* The bridge module defines the allocator only when it's used: a
  conversion keeps references in the table, `refs = index`, or the
  language imports `alloc`, `free`, `dup`, `is_null` or `copy`. Its records share the bridge
  module's one memory, at the end, past the scratch stack. They grow in
  place as the allocator's slots double. When the scratch stack would
  reach them they move up, and the memory grows by what the stack needs;
  past 64 KiB of records, by up to twice their size more (no more than the
  memory's size), unless that fails.
* Freeing slot 0, a constant or anything below `heap_base` does nothing, so
  the language frees a reference slot without testing what it holds.
  Freeing a slot past the allocator's traps. Unless `validation = off`
  (§12), so does freeing a slot that isn't live (a double free), or a range
  that starts below `heap_base` and reaches it. Under `validation = off`
  such a range is ignored whole, and a double free is undefined: the slot
  may be handed out twice.
* The glue's `tableLive()` counts the live slots, for leak tests.

**Migrating a generator** from a language-defined table: drop the exports
`tw:table`, `tw:table/stack_base`, `tw:table/const_base`,
`tw:table/heap_base`, `tw:table/alloc` and `tw:table/free`, and the
language's own slot allocator. Import from `tw:table` the table, the bases
the language reads, and `alloc` and `free`, and call those instead. The
ranges and slot numbers are unchanged. The bridge rejects a language that
still exports any of them. Renaming them is gone too: the profile rejects a
`rename.tw:table` or `rename.tw:table/…`. So a module that defines its own
externref table, as wasm-bindgen output does, can't be used unmodified: it
must import the bridge's.

## 15. Exceptions

### Transport and throw levels

Exceptions travel through native Wasm exception handling. Both modern and
legacy EH are supported, as a profile setting.

| declaration | meaning |
|---|---|
| no `throws` | no error type: an exception **may unwind** through the language, up to the entry point's caller |
| `throws` | the built-in enum `err` |
| `throws E` | the enum `E` |

### Tags

Any enum used in `throws` derives a dedicated Wasm tag, `tag:<E>`. The tag
carries the enum's flattened value `(i32 arm, slots…)`, the same shape as in
every other position. There's no global numbering of errors.

The bridge defines every tag and provides it as the import
`("tw:tag", "<E>")`; the built-in is `("tw:tag", "err")`. Languages import
the tags they use.

An enum used in `throws` must:

* **end in `@fallback`** (its own, or inherited);
* have only `(Str)` payload arms, for now.

So its tag is `(i32, externref)` in every profile.

### The built-in `err`

```ts builtin
enum err {
  @js(instance = TypeError | RangeError) TypeError(Str);
  @fallback Error(Str);
}
```

* `instance = A | B` matches either class incoming, and the first one is
  constructed outgoing. So a host `RangeError` round-trips as a
  `TypeError`, which is accepted.
* Specific enums extend it and inherit both arms, including the fallback.
* It's **minimal and frozen**: adding base arms would shift every child's
  indices.
* `future<T>` means `future<T, err>`.

### Mapping

An arm maps to JS errors through its `@js`: `instance` is the test of an
incoming error ([§4](#instance)), and `new` and `args` make the outgoing
one.

```ts
enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], args = ($payload, "NotFoundError"))
  NotFound(Str);
  @js(instance = RangeError[code = 7]) Coded(Str);
}
```

* **Incoming (JS → tag):** the bridge tests arms in discrimination order
  ([§8](#8-enums)), each by its `instance`. An arm with none never matches,
  except `@fallback`, which matches anything. A test that throws (a
  throwing getter, a proxy) doesn't match, under every profile.
* **Message extraction** for a `(Str)` arm: `err.message || String(err) ||
  'unknown error'`. Reading `message` and calling `String(err)` both run
  user code and can throw (a throwing getter or `toString`), so each is
  guarded: a throwing `message` counts as no message and falls through to
  `String(err)`, and a throwing `String(err)` falls back to
  `'unknown error'`. The message is a boxed `Str`: no allocation on the
  error path, and it's unboxed lazily.
* **Outgoing (tag → JS):** the bridge constructs `new <class>(<args>)`.
  It does so when it throws the error, and making it runs user code: what
  that throws is thrown in its place.
  * The class is the arm's `new = <path>`: an IR class, by its JS value,
    or else a JS global, and not an interface, which has no constructor.
    Without a `new` it is the class the first alternative of its
    `instance` tests for, and `Error` when that names none, or an
    interface with no `instance`, or the arm has no `instance`.
  * `args = (...)` is the whole call. Its elements are `$payload`, the
    arm's message, constants and `undefined`:
    `new DOMException(message, "NotFoundError")`. Without it the call
    takes the message alone.

  Nothing else is read from the `instance`: the properties it tests
  aren't set on the error, so an arm that should be read back as itself
  passes them as `args`, where its class takes them.

The producer writes the `args` of an arm whose class declares a
constructor taking `message` and, by name, a property its test reads.

### `throws = js`

A profile setting for languages that can't import tags (Kotlin/Wasm), with
or without `results = single`. The bridge uses no tags with the language,
and `("tw:tag", E)` imports are an error.

* **Imports with `throws E`:** the bridge rethrows the original JS value
  untagged, so the language catches it as a JS exception. It then reads it
  with `("tw:err", "E")(exn: externref) -> (i32 arm, slots…)`, which maps it
  like a tag would ([Mapping](#mapping)). Validation `TypeError`s propagate
  the same way and map to the `TypeError` arm.
* **Exports and trampolines with `throws E`:** the language doesn't throw.
  It calls `("tw:err", "set:E")(arm, slots…)` and returns normally, with
  any values, which the bridge ignores, and nothing pushed. The bridge
  throws the arm's outgoing JS error in place of the results, made then
  ([Mapping](#mapping)). The error set is the entry's own
  ([The entry's errors](#the-entrys-errors)).
* Futures are unchanged: `reject<E>` and `error<E>` carry the enum's value
  as before.

### `throws = status`

A profile setting for languages that can neither catch a Wasm exception nor
let one unwind through their frames (Go). No exception an import throws
enters the language, JS or foreign: the bridge module catches it, keeps it,
and returns a status instead. Only what Wasm can't catch still unwinds: a
trap, and an exception the engine makes uncatchable (V8's stack overflow
`RangeError`), which terminates the instance
([Termination](#termination)). As under `throws = js`, the bridge uses no
tags with the language, and `("tw:tag", E)` imports are an error. It needs
`eh = modern`, since the bridge catches with `try_table`.

* **Imports that can run user JS** lead their results with an `i32`
  **status**: the IR members, and the `tw` operations that call JS,
  convert a JS value or validate one (`tw:new`, `tw:call`, `tw:unbox`,
  `tw:unboxUnchecked`, `tw:arr`, `tw:future get<T,E>`). Every other op
  can't throw: it runs no user JS (an `instanceof` or error test that
  throws reads as false), or it throws only on the language's misuse, a
  bug, which throws as it does under every profile; a spill fault is one.

  | status | meaning |
  |---|---|
  | 0 | it returned |
  | 1 | it threw a JS exception, mapped to its `throws E`: read with `("tw:err", "E")() -> W(E)` |
  | 2 | it threw anything else: a JS exception with no `throws`, or a foreign Wasm exception with or without one. Its JS value is `("tw:err", "get:")() -> externref`, null for a foreign one (under `refs = index`, a new slot, 0 for a foreign one) |

  * The status is the first result under `multi`, and slot 0 under
    `results = single`, where every other result spills (§12), the call's
    own slot 0 first. A member whose spill would then hold a GC reference
    has no layout, by §12's rule, reported for that member alone.
  * On a nonzero status every other result is zero or null, spilled slots
    included, so the language reads the same shape either way. A reference
    result is nullable for that reason. The language drains the spill
    before it reads the error, as after any call.
  * The bridge keeps the exception of the last nonzero status, as its JS
    value and as thrown, until the next nonzero status replaces it.
    Reading it, with either form, leaves it kept, and a status 0 stores
    nothing. The status-1 read maps it then, like a tag would
    ([Mapping](#mapping)), so the import's shape is the same for every
    `E`. The kept exception is the entry's own
    ([The entry's errors](#the-entrys-errors)).
  * Every JS exception with `throws E` is status 1, since `E` ends in
    `@fallback`. A validation `TypeError` is one like any other: status 1
    on its `TypeError` arm with `throws`, status 2 without.
  * A foreign Wasm exception (another module's `WebAssembly.Exception`)
    is status 2, kept as thrown in the bridge module. It never becomes a
    JS value: `("tw:err", "get:")` reads null for it.
  * The language's misuse inside a status import, a value that fails the
    import's validation, is reported through the status like any throw,
    since it can't be told from one. A spill fault is checked before the
    call, and faults.
  * An import that throws once the instance has terminated
    ([Termination](#termination)) traps (`unreachable`) rather than
    report, with the termination flag or without. So does one that throws
    while that can't be told, which terminates it. The bridge module asks
    the JS glue through an import there, since it's instantiated before
    the language's memory exists; only a throw, the cold path, asks.
* **Exports, exported-class methods and trampolines:** the language never
  throws. It sets an error with `("tw:err", "set:E")(arm, slots…)`, as
  under `throws = js`, or rethrows an exception with
  `("tw:err", "set:")(externref)`: a JS value it took, or null for the
  kept exception as it was thrown, which rethrows a foreign exception as
  itself (under `refs = index` a slot it lends, 0 for the kept exception).
  With nothing kept, null traps. It returns normally with any
  values, which the bridge ignores, and nothing pushed. The bridge throws
  the error, made from `E`'s arm then ([Mapping](#mapping)), or the
  exception itself. Any entry may set one, with or without `throws`.
* Futures are unchanged.

```text
st = ("tw:js/global", "Kv#get(str)")(kv, key)    ;; (i32 status, ptr, len)
st == 1: ("tw:err", "KvError")()                 ;; (i32 arm, externref message)
st == 2: e = ("tw:err", "get:")()                ;; the JS value, or null
         ("tw:err", "set:")(null); return 0      ;; from an export: JS sees the exception
```

### The entry's errors

Under `throws = js` and `throws = status` the error an entry sets, and
under `throws = status` the exception it keeps, are the entry's own: its
**unit**, held in the bridge module.

* Every entry that may set an error (an export, exported-class method or
  trampoline with `throws` under `throws = js`, and every one under
  `throws = status`) sets its caller's unit aside and starts with none.
  The caller's comes back when control returns to the caller: when the
  call completes, or at a promising call's first suspension (§16). So a
  reentrant call neither sees nor replaces its caller's, and a new call
  can't read an earlier call's exception.
* A suspension parks the call's unit with its stack, and resuming puts it
  back: a call that runs meanwhile sees none of it.
* Finalizers (`tw:drop:*`), `tw:loop/tick` and `tw:future/wake` call the
  language with no unit of their own: the language must not set an error
  there, or keep an exception it expects to read.
* A trap, or an exception the engine makes uncatchable, that unwinds
  through the language's frames skips the bridge module's restores. The
  units of the entries it unwinds through, and of those enclosing them,
  are then undefined, as the language's own state is: the instance has
  terminated ([Termination](#termination)). The bridge module counts the
  entries running, a resumed call among them, so once none is, the JS
  glue clears what's left: where the unwind reaches an export's JS frame,
  or a promising call's promise.

```text
E0: set:E                ;; E0's error
    import → JS → R1()   ;; R1 starts with none, suspends: E0's comes back
    return 0             ;; JS sees E0's error
```

### Where mapping happens

Under `throws = tag`:

* **Imports with `throws`:** the bridge catches under `JSTag`, maps the
  error, and throws `tag:<E>` into the language.
* **Entry points** (exports, exported-class methods, callback trampolines):
  the bridge catches every known tag, maps it outgoing, and throws the JS
  error. Incoming argument validation throws real JS `TypeError`s.

Under `throws = js` the language maps an import's error itself, with
`("tw:err", E)`, and an entry throws the error it set; under
`throws = status` the bridge maps it when the language reads it, and an
entry throws the error it set or the exception it rethrew. Either way:

* Validation failures get no special treatment: inside an import with
  `throws`, a validation failure is a `TypeError`, discriminated like any
  caught error. With `err`, it lands on `TypeError`.
* **Unknown exceptions pass through untouched:**
  * a JS exception that unwound from an import with no `throws` is rethrown
    as the original value, so identity is preserved;
  * a foreign tag (a Rust panic, a C++ exception) leaves as a
    `WebAssembly.Exception`. Converting panics is the language's job.
  * Under `throws = status` an import reports either instead, and it
    leaves only as the language rethrows it, as itself.
* Identity loss on mapped round trips is accepted: a mapped JS error comes
  back reconstructed (same class and message, a new object).

### Unwinding without `throws`

The language defines what an unwinding JS exception means.

* In Rust it unwinds as an uncatchable panic and runs destructors. It's
  fatal under `panic=abort` and recoverable under `panic=unwind`.
* GC languages define their own rule.

### Termination

A call into the language that's unwound by what Wasm can't catch
**terminates the instance**: a trap, and an exception the engine makes
uncatchable (V8's stack overflow `RangeError`). None of the language's
handlers ran as it unwound, so its state is undefined. This holds under
every profile.

* **Where it's seen.** The JS glue catches around each call it makes into
  the language: entries (exports, exported-class methods, trampolines),
  finalizers, `tw:loop/tick` and `tw:loop/next_sleep`, `tw:future/wake`,
  and the allocator (`tw:realloc`, `tw:free`). It throws what it caught
  again under a handler in the bridge module: if that unwinds with the
  same value, no handler catches it, and the instance has terminated.
  Either way the glue then rethrows it as it was, except where there was
  no stack to judge on: what's thrown there may be the stack overflow in
  its place. An entry catches around the Wasm call alone: lowering its
  arguments and lifting its results run user JS, whose own stack overflow
  unwinds nothing of the language.
* **A value is judged where there's stack.** What unwound a call is
  recorded where it's caught, which can't fail, and judged at once if it
  can be. With too little stack left the judgment itself fails, and the
  value waits: for the next entry at the latest, which is refused with
  what the judgment threw until it can be made. An import that throws
  meanwhile rethrows what its call threw, unmapped and unfolded, for that
  call alone, and under `throws = status` it traps. What unwound a call
  before the bridge was instantiated unwound nothing of the language's.
* **The test is the engine's**, not the value's class. A JS error, a
  `WebAssembly.Exception`, and a `WebAssembly.RuntimeError` the host makes
  unwind a call without terminating anything. And what unwound the
  language needn't be its own trap: a stack overflow in host JS, or the
  trap of another module the host runs, that reaches the language's frames
  skips their handlers just the same.
* **A stack overflow on the way through an entry terminates the
  instance**, since it unwinds the language's frames: in the language, or
  in the wrapper of an import it calls. So does one at the entry's own
  call, which needs nothing unusual of the language. Any entry called with
  too little stack for the call itself, from a `catch` or `finally` that
  runs while a host stack overflow unwinds for instance, is unwound by an
  overflow the bridge can't tell from one inside the language. So the
  instance is terminated though none of the language ran, more readily the
  larger the called function's frame.
* **Once terminated**, no entry is entered: each throws
  `"Module terminated"`, a finalizer skips its drop, and a tick and a wake
  do nothing. And what an import's JS call throws is no longer an error
  for the language: it's neither mapped to a tag nor folded into a
  future's rejection ([§16](#16-async)), but rethrown as it is, and under
  [`throws = status`](#throws--status) the import traps rather than
  report it. So a callback that traps under an import unwinds the export
  that called the import too, with the trap itself: none of its handlers
  runs on from an error made of it.
* **An activation already running isn't stopped.** Termination is tested
  where a call into the language starts and where an import throws. The
  export under a callback that trapped runs on if host JS catches what
  unwound the callback and returns to it, and under `throws = js` what an
  import throws is the language's to catch, terminated or not.
* **Mapping an error can terminate the instance**: its guarded reads
  ([Mapping](#mapping)) run user code, and swallow what that throws
  whatever it is (a `message` getter that calls back into the language,
  which traps). An import with `throws` under `throws = tag` tests after
  it has mapped, and rethrows what its call threw, unmapped. A read the
  language makes, `error<E>` or under `throws = js` and `throws = status`
  `("tw:err", E)`, returns as it would have, and the activation that made
  it runs on until it returns.
* **Where the handler is Wasm's, what it can't catch was never an error
  to map.** Under `throws = js` the handler of an import with `throws` is
  the language's own, and under `throws = status` the bridge module's: a
  stack overflow in host JS, or another module's trap, unwinds the import
  and the activation that called it, which terminates the instance where
  that was entered. Under `throws = tag`, and for a fold under every
  profile, the JS glue catches: nothing of the language was unwound, so
  it maps or folds it like any error, and the instance lives.
* **Which values Wasm can't catch is the engine's to say.** V8 keeps a
  trap's error uncatchable when JS throws it again, and makes its stack
  overflow uncatchable. On an engine that marks neither, the bridge
  module's handler catches whatever it's given, so the bridge terminates
  nothing itself: only the termination flag does.

**Termination flag** (profile option; recommended for Rust under
`panic=abort`): the state is the language's to share.

* The language exports `tw:terminated` (0 live, 1 terminated), and the
  language or JS sets it (a panic under `panic=abort`). So does the
  bridge, when it terminates the instance, and again with each entry it
  refuses for that.
* The bridge reads it, beside its own state, on every call into the
  language (entries, finalizers, `tw:loop/tick` and `tw:future/wake`) and
  where an import throws under `throws = status`. An import's mapping to a
  tag and its fold test the bridge's own state alone: a flag the language
  set stops neither.
* Without the option the bridge holds the state itself. Only the bridge
  terminates the instance then, and neither the language nor JS reads it.

`tw:terminated` is an exported global, and the bridge reads it according to
the profile:

* with a linear memory: an immutable pointer-sized global (`i32`, or `i64`
  on memory64) holding the address of a state byte (wasm-bindgen's
  `__instance_terminated` shape);
* GC with no memory: a mutable global holding the state itself.

### Bridge unwind and memory safety

The bridge is **unwind safe** and **fully memory safe**, including through
validation failures.

* Every bridge wrapper around a call into Wasm installs cleanup handlers:
  * modern EH: `try_table` with `catch_all_ref`, then cleanup, then
    `throw_ref`;
  * legacy EH: `try` / `catch_all` / `rethrow`.

  The cleanup releases scratch use and per-call `@js` state. Then it
  rethrows, or maps the exception if it's a tag. The arguments of a call
  that was entered are the language's to free as it unwinds (§11).
* **Conversions are transactional.** Every allocation made while converting
  a value goes onto a per-call cleanup list, which the JS glue and the Wasm
  wrapper share.
  * A failure part-way through (a `TypeError` at element 500 of a list, a
    throwing getter or Proxy trap) releases everything allocated so far,
    including nested strings and slots, before the error propagates.
  * Ownership of a result passes to the language only on success, and of
    an export's arguments only once the call is entered. Handing them over
    is the last thing the bridge does before it: every argument has
    converted, the receiver is a live instance, and a call that checks
    the spill (`results = single`, §12) has found it empty.
  * A call that fails before the language runs (the stack exhausted at
    the call itself, or memory in the bridge module's GC entry) can't be
    told from one that failed inside it. Its arguments are already the
    language's, so they leak: the bridge never frees what the language
    may have freed.
* User JS can run during a conversion (getters, Proxy traps), and may
  reenter the language. That's ordinary reentrancy: partially built values
  are never visible to the language.
* What Wasm can't catch skips cleanup, the bridge module's and the
  language's. That's acceptable, since it terminates the instance
  ([Termination](#termination)). The JS glue's own cleanup still runs as
  it unwinds: a result part lowered is released, which calls the
  language's `tw:free` even after a trap in `tw:realloc`.

Example:

```ts
enum KvError extends err {
  @js(instance = DOMException[name = "NotFoundError"], args = ($payload, "NotFoundError"))
  NotFound(Str);
}
class Kv {
  get(key: str): str throws KvError;
}
```

1. JS throws `new DOMException("missing", "NotFoundError")`.
2. The bridge throws `tag:KvError` with `(2, "missing")` into the language.
3. The language lets it escape an export.
4. JS receives `new DOMException("missing", "NotFoundError")` (a new
   object).
5. `throw 42` from JS gives `(-1, "42")`: the `Error` arm.

## 16. Async

### `future<T, E>`

* `future<T, E>` replaces `Promise<T>`: `T` is the result, `E` the
  rejection enum. `future<T>` is `future<T, err>`. `future<never>` only
  rejects (§3).
* `future<T, never>` never rejects (§3), so `future<never, never>` never
  settles. It says so to the language, and nothing to the bridge, where
  it's a `future<T>`: its operations are `future<T>`'s, under their names
  (`get<T>`, `error<err>`), and its rejection enum in the lowered JSON is
  `err`.
* A future is an `externref` (a JS Promise).
* There's no async syntax. Languages treat functions that return a
  `future` as async on their own, or block on futures under JSPI (below).
* **Folding:** without `throws`, every synchronous exception (validation or
  host) becomes the future's rejection (WebIDL's rule). With `throws`,
  synchronous throws go to the tag. So `f(): future<T, never>` neither
  throws nor rejects, and `f(): future<T, never> throws E` only throws.
  Once the instance has terminated, or while that can't be told, an
  import folds nothing, whatever the future's `E`: it rethrows what its
  call throws ([§15](#termination)).

* An export or a callback that returns a `future`, written out, through
  an alias or under an empty, doesn't throw
  synchronously either: its own argument validation failures (WebIDL's
  behaviour), and whatever unwinds the call, become the returned
  Promise's rejection. What Wasm can't catch terminates the instance all
  the same.

### The cooperative loop (tokio-rs/tokio#8479)

The ambient JS event loop is the only parent. Fairness is its FIFO
interleaving of macrotasks.

* **The language creates its own loops** (one per request, as in
  workers-rs) through its bindings' macro system. Loop and waker handles
  are `i32`s owned by the language.
* The language exports:
  * `tw:loop/tick(loop: i32, max: u32) -> u32`: runs up to `max` ready
    tasks, and returns non-zero if ready work remains. The bridge passes a
    budget of 64;
  * `tw:loop/next_sleep(loop: i32) -> u53?`: in nanoseconds. 0 means work
    is ready now; absence means nothing is scheduled;
  * `tw:future/wake(waker: i32)`: a remote wake, routed by the language to
    the waker's loop.
* The bridge provides:
  * `("tw:loop", "work_available")(loop)`: posts one coalesced macrotask
    that ticks that loop. It never reenters;
  * `("tw:loop", "drop")(loop)`: clears that loop's pending macrotask or
    timer.
* **Driving:** a tick runs in its own macrotask. A non-zero tick result
  posts another macrotask. Otherwise the bridge reads `next_sleep`:
  * 0: post another macrotask (`MessageChannel`);
  * `n`: `setTimeout`;
  * absent: stay idle.
* A promise's `then` callback (a microtask, which can never interleave
  inside a tick) calls `tw:future/wake` directly. That's tokio's remote-wake
  path.
* Multiple bridges and loops coexist in one JS event loop: all state is per
  instance, with no globals.
* While what unwound a call into the language can't be judged
  ([§15](#termination)), a wake, a tick and a finalizer's drop are refused
  as an entry is, and aren't delivered again. Nor is a settlement's resume
  under JSPI.

### JSPI (`jspi = on`)

A language with no async of its own (one whose coroutines run on a
synchronous executor) blocks instead: it suspends its whole stack until a
future settles. Under `jspi = on` the bridge provides two
`WebAssembly.Suspending` imports, which return at once when they can:

* `("tw:future", "suspend")(f) -> i32` suspends until `f` settles, and
  returns its state, 1 fulfilled or 2 rejected. It reads nothing: the
  language reads the value with `get`, or the rejection with `error`, as
  usual.
* `("tw:future", "suspend_list")(fs: arr<Any>) -> i32` suspends until one
  of the futures in `fs` settles, and returns its index: the lowest one
  already settled, or else the first to settle. The others are left as
  they are. An empty list is a `TypeError`.
* Several suspensions, in one call or in several, can be parked on one
  future, beside its listeners, and each resumes once it settles.

Promising calls:

* The bridge calls an export or callback returning a `future` through
  `WebAssembly.promising`. The JS result is the promise of the call's own
  future, and an error escaping the call rejects it.
* Such a call returns to JS at its first suspension. Its arguments are
  the language's own (§11), so they outlive that return. A linear handle
  it was passed (its receiver, a callback's environment, an exported-class
  argument) doesn't: with the JS frame gone, the wrapper can be collected
  and its drop run while the call is parked (`await new Foo().run()`). A
  call that uses a handle past a suspension takes its own reference to it
  first (§14), and holds the wrapper too where it can't be re-made (a
  class with an imported base, §17).
* It enters the language through a root in the bridge module, which
  records the scratch base: a suspension moves what's live above it out of
  scratch while it's parked, and puts it back once resumed. The root also
  drains the spill (`results = single`) and a pending `throws = js` or
  `throws = status` error itself, since the call has returned to JS by
  the time the language finishes.

What the language must do:

* **Several calls can be parked at once**, each on its own stack, and they
  resume in the order their futures settle, not the order they were made.
* **The bridge still enters the instance while calls are parked:** other
  exports, other promising calls, `tw:future/wake`, `tw:loop/tick`,
  finalizers (`tw:drop:*`) and `tw:free` all run between a suspension and
  its resumption. The language's state must be consistent at every
  suspension, as at a return.
* **A shadow stack is kept across a suspension**, by the language
  (`stack = language`, the default) or by the bridge (`stack = bridge`):
  another call runs on it while this one is parked
  ([below](#the-shadow-stack-stack)).
* **A suspension outside a promising call throws** a `SuspendError`
  (`WebAssembly.SuspendError`): a synchronous export, a finalizer, a tick
  or a wake has no suspendable stack. The language may catch it and go on:
  the bridge's scratch is as it was before the call, and the suspension
  leaves nothing on its futures.
* **A synchronous callback reached through JS can't suspend**, even within
  a promising call: the JS frame between them can't be suspended. Only a
  callback returning a `future` is called through `WebAssembly.promising`,
  and suspends on its own stack.

Termination (§15): once the instance has terminated, a settlement doesn't
resume a parked stack. Every promising call in flight rejects with the
termination error from JS instead, where the bridge first sees it
terminated (any entry, or a settlement), and the stacks stay parked, so
the language runs nothing more, its exception handlers included.

A promising call unwound by what Wasm can't catch, before a suspension or
on a resumed stack, terminates the instance where its promise rejects,
and no sooner: what unwound it surfaces only there. Until that reaction
runs, an entry is still entered, and an activation the call ran under
runs on.

### The shadow stack (`stack`)

JSPI keeps a parked call's Wasm locals and operands, and nothing of linear
memory. A stack the language keeps there, behind a stack pointer global
(LLVM's `__stack_pointer`), is one stack for every call: a call entered
while another is parked starts where that one stopped, and the one that
resumes first unwinds over the other's frames.

* **`stack = language`** (default): the language saves and restores its
  stack around each suspension itself, as wasm-bindgen does under JSPI by
  transforming its module after linking.
* **`stack = bridge`**: the bridge does, for a language that can do
  neither. It can't transform its module, and a wrapper written in it has
  a frame of its own, under the mark it would record. The language exports
  its stack pointer, a mutable global of the memory's pointer type, as
  `__stack_pointer` (wasm-ld's `--export=__stack_pointer`, or another name
  under `rename.__stack_pointer`), and its memory. Nothing else is asked of
  it: no wrapper, no export, no allocation. The stack grows down.

Under `stack = bridge`:

* **The top** is the pointer once the language is instantiated, before
  any of its exports is called, with no Wasm on the stack, and the bridge
  puts it back there whenever a call that suspended leaves the stack. A
  frame the language keeps under it from then on, by lowering the pointer
  in an initializer the host calls, is written over.
* **A promising call's base** is the pointer where the call is entered,
  before the language's export runs: the export's own frame is the call's.
* **A suspension moves the call's frames out of the memory**, the bytes
  from the pointer up to its base, and keeps them in JS beside its scratch,
  as a copy. It leaves the pointer to whatever runs next: at the base the
  first time, which returns to the call's caller, whose frames are above
  it, and at the top from then on, when the call was resumed from the
  event loop and returns to it.
* **Frames keep their addresses, so the stack is as deep as where its
  calls were entered, not as the calls alive.** A call entered by a
  resumed one starts under that one's frames, and stays there once that
  one has returned. Calls that each enter the next once resumed, and
  return, go down a frame a generation with two alive at a time: the
  stack is sized for such a chain, or the next is entered from the event
  loop, at the top.
* **Resumed, the call's frames go back to the addresses they had**, with
  the pointer, on the resumed stack and before anything else runs. So calls
  resumed in one microtask checkpoint each find their own frames, and a
  pointer a call holds into them still holds.
* **A call that never suspended leaves the pointer where it was entered**,
  and one that suspended leaves it at the top, since the callers it was
  entered under returned while it was parked. Both hold for a call that
  returns and for one that's unwound, through frames it didn't pop.
* **A suspension that throws** (a `SuspendError`) leaves the pointer and
  the frames as they were before the call.
* **Every entry starts at or below every frame in the memory.** Only the
  calls on the Wasm stack have frames there, and the pointer is under them:
  an entry made while calls are parked (another export, a promising call,
  a wake, a tick, a drop, `tw:free`) runs where a parked call's frames
  were, and writes over none of them.
* **Nothing is allocated in the language**, so a call left parked, by
  termination or by a future that never settles, leaks nothing there and
  frees nothing twice: its frames go with its stack.

Per-thread statics (`tls.<export> = <bytes>`):

A runtime may keep more per-thread state in linear memory than its stack:
an arena used as a stack, the head of a scope or drop list, a chain of
export frames. Compiled without atomics a `thread_local` is a static at a
fixed address, which every call shares as it does the stack: a call
entered while another is parked goes on in that one's arena, and the one
that finishes first resets the watermark under the other.

Under `stack = bridge` each `tls.<export> = <bytes>` names such a static.
`<export>` is an immutable global of the pointer's type that the language
exports, holding the static's address (wasm-ld's `--export=<symbol>` on a
data symbol), and `<bytes>` is its size. A promising call is then a thread
of its own:

* **The fresh statics** are what the statics hold once the language is
  instantiated, before any of its exports is called: what a new thread
  starts on. An initializer the host calls afterwards writes the event
  loop's, and no call's. They're copied as bytes, so what a fresh static
  points to is every call's.
* **A promising call starts on the fresh statics**, before the language's
  export runs, and those it was entered over are set aside: its caller's,
  or the event loop's. It doesn't go on in its caller's. A call entered
  under a synchronous caller would share that caller's arena, and be
  written over once the caller goes on.
* **A suspension takes the call's statics** with its frames, and puts back
  those the call ran over.
* **Resumed, the call runs over the statics that are there**, the event
  loop's, which are set aside, and its own go back with its frames, before
  anything else runs.
* **When the call returns or is unwound**, the statics it ran over go
  back, and its own are dropped. A suspension that throws leaves them as
  they were.
* **Everything else runs on the statics that are current**: a synchronous
  export, `tw:realloc`, `tw:free`, a drop, a tick, a wake. Those are the
  running call's when it's entered from inside one, and the event loop's
  otherwise.

A language built with atomics keeps its thread-locals behind `__tls_base`
instead, a global, which no entry covers.

What the language must not do:

* **A parked call's frames and statics aren't addressable.** An address
  in a frame is good to the call it belongs to, while that call runs, and
  the address of a static reads the statics of whatever call is running.
  The language doesn't hand either to what uses it across a suspension:
  JS, which is lent memory for one synchronous call only (§11), another
  call, or a structure another call reads (a wait queue's node on the
  stack).
* **Nothing walks a parked call's frames or statics.** They're out of the
  memory while it's parked. A collector that scans the stack for roots,
  or an unwinder that follows a scope list from its head in a static,
  finds none of a parked call's from another entry.
* **A call's statics end with it.** What they come to own, an arena made
  on first use, is the call's to release before it returns, and is lost
  with a call that's unwound or left parked.
* **The allocator keeps nothing in the statics.** The bridge allocates a
  call's arguments with `tw:realloc` before the call is entered, on the
  statics of what calls it, and the call frees them on its own.
* **The pointer is the whole of the stack's state.** The bridge keeps the
  one global. A second stack, or a table of the language's own with a
  stack range, is still the language's to keep. Nothing of `tw:table` is:
  the bridge defines it (§14), the language holds only slots it allocated
  or was handed, under `refs = index` too, and a reference in a Wasm local
  is JSPI's to keep.

### Future operations (bridge imports, group `tw:future`)

A future is a host object: its state, and the raw JS value it settled
with. The language reads the state whenever it likes, and a value crosses
into the language only where it's read.

| name | signature | meaning |
|---|---|---|
| `state` | `(externref f) -> i32` | 0 pending, 1 fulfilled, 2 rejected |
| `get<T, E>` | `(externref f) -> (i32 present, T wire)` | the value's option: `present` is 1, with the value, once the future is fulfilled |
| `error<E>` | `(externref f) -> E wire` | the rejection of a rejected future, mapped through `E` as in §15 |
| `cancel` | `(externref f)` | asks the call to stop (below) |
| `add_listener` | `(externref f, i32 waker)` | adds a waker to a pending future |
| `remove_listener` | `(externref f, i32 waker)` | removes it |
| `suspend` | `(externref f) -> i32` | `jspi = on`: suspends until `f` settles; 1 fulfilled, 2 rejected |
| `new` | `() -> (externref future, externref resolver)` | a language-created future; JS sees a Promise |
| `resolve<T>` | `(externref resolver, T wire)` | |
| `reject<E>` | `(externref resolver, E wire)` | the JS rejection value is the outgoing mapping of `E`, or what making it threw ([Mapping](#mapping)) |

* Each takes a future: any other value is a `TypeError`.
* `state` only reads: nothing is registered, and it can't miss a
  settlement, since a promise settles in a microtask, never inside a call
  from the language.
* **`get` is the one read**, and an await's fast path: a fulfilled future
  is read in that one call. With no value, `state` says whether the future
  is pending or rejected.
* **A listener is how an await waits.** The bridge calls
  `tw:future/wake(waker)` once, when the future settles. `add_listener`
  does nothing on a future that has settled: the language reads `get` or
  `state` first, and nothing can settle between the two.
* A future holds a waker once: adding it again, alone or in a list,
  replaces its earlier listener there. It lets it go when it settles.
  `remove_listener` takes it off sooner, for an await that's abandoned:
  without it the waker stays for as long as the future is pending.
  Removing one that isn't there does nothing. A removal holds from the
  call on, within a wake of the same settlement too: a waker taken off
  there before its own wake isn't woken.
* A wake that throws doesn't keep the future's other listeners, or the
  suspensions parked on it, from running. The first such error surfaces
  once they have.
* A wake says only that a future the waker listened to has settled. The
  language reads the state to learn which, and how.
* **The option is its own flag**, not `T?`: its none is "no value yet", not
  a JS value, so it wraps a `T` that has nones of its own (`T?`, `T?!`)
  without merging with them. It's laid out as the nullable tuple of the
  value alone (§11), so the value's slots are zero when `present` is 0,
  and a `unit` future's option is the flag alone.
* **A value is validated where it's read, and nowhere else.** `get` lowers
  it exactly as an import with `throws E` lowers its result (§15): a value
  that isn't a `T` is a `TypeError`, thrown to `E`'s tag, left for
  `("tw:err", E)` under `throws = js`, or reported as status 1 under
  `throws = status`. So state 1 says the promise fulfilled, not that its
  value is a `T`. Whether it's validated at all is
  the future type's trust (§10).
* `E` is the future's rejection enum, and `get<T>` is `get<T, err>`, as
  `future<T>` is `future<T, err>`. In a name the two are written with no
  space (`get<Response,FetchError>`). A `future<T, never>` is read through
  `get<T>` too.
* Reading consumes nothing. `get` lowers the value afresh each time it's
  called, and `error` leaves the rejection in place. The future holds its
  settlement for as long as the language holds the future.
* `error` on a future that isn't rejected is a `TypeError`, the language's
  own misuse.
* A `future<never>` that fulfils is rejected instead, with a `TypeError`
  (§3): it has no value to read. A `future<T, never>` that rejects is
  rejected as any other is, and read through `error<err>`.

### Several futures together

Several futures are read and listened to together as an `arr<Any>` of
them, the profile's own array ([§11](#11-sequences-and-memory)): a future
is an `externref` there whatever its `T`. These are `tw:future` imports
too.

| name | signature | meaning |
|---|---|---|
| `states` | `(arr<Any> wire) -> u8[] wire` | each future's state, by index |
| `add_listener_list` | `(arr<Any> wire, i32 waker)` | adds a waker to the futures as a race |
| `remove_listener_list` | `(arr<Any> wire, i32 waker)` | removes it from each |
| `suspend_list` | `(arr<Any> wire) -> i32` | `jspi = on`: suspends until one settles; its index |

* `add_listener_list` is a race: the bridge calls `tw:future/wake(waker)`
  once, when the first of the futures that were pending settles, and the
  waker is off the rest. Futures settling in the same turn share that
  one wake.
* `remove_listener_list` takes the waker off each of the futures, for a
  wait that's abandoned before any settles.
* The bridge keeps nothing of the array past the call, only the waker on
  each pending future.
* An element that isn't a future is a `TypeError`, and nothing is added
  or removed.

A type parameter names nothing outside its member, so an operation on a
future whose value names one is named by its erasure: each type parameter
becomes `Any`, under the empties written on it (§13)
(`run<T>(): future<T>` is read through `get<Any>`, `first<T>(): future<T?>`
through `get<Any?>`,
`all<T>(): future<D1Result<T>>` through `get<D1Result<Any>>`). Its wire is
the erasure's, `externref`, in every profile. Under GC handles the erased
value itself is `anyref` ([§13](#13-boxes-reference-wire-types-and-generics)),
so the language converts with `any.convert_extern` after `get` and
`extern.convert_any` before `resolve`, as it does around `("tw:unbox", T)`.

### Cancellation (guest only)

`cancel` asks a pending future's call to stop. The JS side of cancellation
is explicit call shape:

```ts
@js(
  let c = AbortController.new(),
  args = (input, init? { signal = AbortSignal.any([init.signal, c.signal]) }),
  cancel = c.abort,
)
fetch(input: Request, init: RequestInit?): future<Response, FetchError>;
```

* `let` values live with the future until it settles.
* A cancel signal joins the caller's and never replaces it: the fill
  passes `AbortSignal.any` of the signal `init` came with, when it has
  one, and the controller's (§7). The caller's signal still aborts the
  call, and its `init` is unchanged.
* An overload without the dictionary parameter cancels through one the
  bridge makes: `let i = RequestInit.new()`, filled as `i? { signal =
  c.signal }` in the dictionary's position.
* On `cancel`, the bridge calls the cancel function, once, if the future
  is pending. A failing cancel function is swallowed.
* **Cancelling is a request, not a state.** The future settles as its
  promise does, usually by rejecting with the host's `AbortError`, which
  `E` maps like any rejection. A future with no cancel function isn't
  affected, and may still fulfil. The language that wants nothing more
  from a future stops reading it.
* `$result` names the call's JS result, for APIs that return a cancellable
  handle (`cancel = $result.cancel`).
* JS-side cancellation of language-created futures is out of scope.

Example:

1. Rust awaits `fetch(req)`. The bridge creates `c`, calls
   `fetch(req, { signal: AbortSignal.any([c.signal]) })`, and returns the
   Promise as an `externref`.
2. The language gets no value, reads its state, 0, and adds its waker
   to it.
3. The language cancels the future: `("tw:future", "cancel")` runs
   `c.abort()`.
4. The fetch rejects with an `AbortError`: the bridge wakes the waker,
   and the future's state is 2.

## 17. Exports

`export` marks what the language module exports to JS. Exports follow the
nested-namespace rule:

```ts
export namespace default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): future<Response>;
}
export version(): str;
```

* Every member of an exported namespace is an export, so it holds no
  constant (§6), which is nothing for the language to provide. JS sees
  `export default { fetch }`.
* A top-level function can be exported on its own. A top-level getter or
  setter can't be: an ES module binding can't be an accessor, so it's a
  validation error, and an exported namespace carries it instead.
* An export's Wasm export name is its key, as for imports:
  `default.fetch(Request,Env,ExecutionContext)`, `version()`.
* Exports are **incoming**: `@js(args)` reads as a pattern, and dispatch
  applies (§7).
* Arguments past an export's parameters are ignored: the host calls
  `alarm(alarmInfo)`, and an export declared `alarm()` runs.
* `export { A as default };` (a list, inside a `module` block) is an
  imported module's export list. The syntax disambiguates the two.
* The export boundary is the top-level exports. Callbacks aren't entry
  points, but they share the entry points' error membrane.
* An export is untrusted: under `validation = untrusted` its arguments are
  validated (§10).

A generator binds a **target**: a set of roots. A root is the IR (its
top-level declarations and every `module` block, the default), its globals
alone (`tw:js/global`), a `module` block by specifier, or a declaration by
path. A `module` block by specifier is what its export list names (§5): a
local is held only where an export's types name it, and with the whole
IR. The target holds its roots and, as a type, each declaration their
types name, and so on: a function or a global value is held only by a
root. A declaration of a `with` lib (§5) is referenced, never held, so
reach stops there. A held declaration of a block is exported under each
name the list gives it, and under none when it's a local.

### `export class`

```ts
export class Counter extends DurableObject {
  new(ctx: DurableObjectState, env: Env);
  increment(by: u32): future<u32>;
  get count(): u32;
  static create(): Counter;
}
```

* An instance is the language's **handle** ([§14](#14-handles)), and it can
  appear in any type position.
* An exported class may extend an imported class, or nothing. In the IR an
  imported class is only its members, so `extends` means the prototype
  chain plus the inherited imported members applying to the instance (a free
  upcast). An interface it implements is one whose members it exports,
  so one with a member only an import states, element access among them
  (`@js(index)`), is none it implements.
* The bridge realizes it as a real JS class:

  ```js
  const handles = new WeakMap();
  class Counter extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      handles.set(this, lang["Counter.new(DurableObjectState,Env)"](this, ctx, env));
    }
    increment(by) {
      return lang["Counter#increment(u32)"](this, handles.get(this), by);
    }
  }
  ```

  The handle lives in the bridge's pairing registry, a `WeakMap`, which
  function wrappers share: a JS function can't carry a class's private
  fields.

* **Every instance export, including `new` (called after `super`),
  receives `(this: externref, handle, args…)`.**
  * `this` and the handle are borrowed for the call. An async method that
    uses the handle once the call has returned, or past a suspension,
    takes its own reference to it (§14).
  * In linear, the language must not keep `this` once the call is done. It
    would sit in the externref table (a GC root), and the instance would
    never be finalized.
  * GC languages may cache `this`, since that cycle lives in one heap.
  * `new` returns the handle.
* `super` arguments pass through by default. `@js(super = (...))` overrides
  them.
* Statics become statics on the JS class, called with no receiver.
* Finalizers (linear, profile option): `tw:drop:Counter(h)`.
* Custom descriptors (WebAssembly/custom-descriptors) are out of scope.

* **Instance lifetime follows whether the wrapper can be recreated.** A
  wrapper that carries no state of its own can be recreated unobservably:
  once JS has dropped it, nobody holds the old one to compare against.
* **A base-less class** is constructed natively by the language. The bridge
  makes its wrapper when the handle first crosses to JS, with
  `Object.create(Counter.prototype)` (the JS constructor doesn't run), and
  again if the wrapper was collected while the language kept the instance.
  An instance that never crosses has no wrapper.
  * In linear, each wrapper's finalizer drops JS's hold once
    (`tw:drop:Counter`, §14), and a re-made wrapper takes it again.
  * A JS subclass instance (`class MyCounter extends Counter` in JS) is only
    ever a `Counter` to the language. After its wrapper is collected it
    comes back as a plain `Counter`, so subclass state isn't preserved.
* **A class with an imported base** is constructed through JS, since only a
  real `new` gives the base its internals, so its wrapper can't be
  recreated. The language constructs one (in a static factory such as
  `create()`, or anywhere else) with the import `("tw:new", ctor)`, named by
  the constructor's key: `("tw:new", "Counter.new(DurableObjectState,Env)")`.
  Its signature is the constructor's read as an import,
  `(W(args)) -> externref`.
  1. The bridge runs `new Counter(...)` with the arguments as JS passes
     them, so `super` gets its real arguments (`@js(super = (...))` if
     given), and dispatch takes the named constructor even where an earlier
     overload would match.
  2. The JS constructor calls the language's `Counter.new(...)` export,
     which returns the handle, and pairs it with the new wrapper.
  3. `tw:new` returns the wrapper. The language recovers the handle with
     `("tw:unbox", C)` or `("tw:tryUnbox", C)`.

  Construction re-enters the language, as callbacks do, so the export runs
  inside the `tw:new` call. `tw:new` takes only such a constructor.
  * Returning a handle with no live wrapper is a `TypeError`: one the
    language built without `tw:new`, one destroyed, or in linear one whose
    wrapper was collected (and dropped).
  * In linear, a language that keeps an instance past JS's interest pins its
    wrapper: it takes it with `("tw:box", C)`, keeps it (in the externref
    table, say), and releases it when the language drops the instance.
  * A call that outlives its JS frame ([§16](#16-async)) is such a keeper
    while it runs. Its own reference to the handle keeps the instance but
    not the wrapper, and with the wrapper collected the handle no longer
    crosses. A method parked under JSPI holds its `this` until it's done.
    One that has returned its future, or a call passed the instance as an
    argument, takes the wrapper with `("tw:box", C)` on entry, while it's
    still live, and holds that.
  * In GC, pairing is a `WeakMap` keyed by the handle, so the wrapper lives
    as long as either side holds it, and nothing is pinned.

## 18. Callbacks

Function types are first class and structural: `fn(Event)`,
`fn(T, u32) -> U`, `fn(Event)?`, `arr<fn(Event)>`,
`fn(Event) -> unit throws E`. Identical types share one set of operations.

| direction | value | operations |
|---|---|---|
| language → JS (the language provides the function) | a handle | export `tw:call:F(env, args…) -> R` (the trampoline); linear: export `tw:drop:F(env)`; import `("tw:destroy", F)`; into an erased position, `("tw:box", F)` |
| JS → language (JS provides the function) | `externref` | import `("tw:call", F)(fn, args…) -> R` |

* The direction is the position's: an import parameter is
  language → JS; an import result or an export parameter is JS → language.
  What `("tw:box", T)` and `resolve<T>` take is language → JS, and what
  `("tw:unbox", T)` and `get<T>` give is JS → language. So an enum with a
  function arm (`Handler(fn() -> Any)`) is boxed
  with the arm a handle, whose trampoline the language exports, and
  unboxed with it an `externref`.
* The trampoline converts its arguments outgoing to the language (incoming
  from JS) and its result back to JS. The call import does the reverse.
  What comes from JS, the trampoline's arguments and the call import's
  result, is validated by the function type's trust (§10).
* `throws E` on a function type follows the import rules for the call import
  and the entry-point rules for the trampoline: **an error escaping a
  language callback into JS is mapped at the trampoline exactly as at entry
  points.**
* Synchronous reentrancy (`forEach`, a `Promise` executor) is ordinary
  nested reentrancy, and it's allowed.
* A **rest parameter** `fn(A, ...arr<T>)` (`arr<T>` or `Arr<T>`, last) is
  part of the type, so `fn(...arr<f64>)` and `fn(arr<f64>)` are distinct types with
  distinct keys. The wire is the sequence's. When JS calls a language
  function, the remaining arguments bind into the sequence (none binds an
  empty one), as `...rest` does incoming (§7).
  `("tw:call", F)` spreads it as the remaining arguments.
* The JS receiver (`this`) of a callback call is ignored. Binding it to a
  parameter is future work (§22).
* Keys: mono keys are concrete at each use (`fn(f64,u32)->Str`). Erased type
  parameters become boxes, so the key is the erased shape: each type
  parameter is `Any`, under the empties written on it
  ([§13](#13-boxes-reference-wire-types-and-generics)).
  `forEach(cb: fn(T, f64))` exports `tw:call:fn(Any,f64)`, and
  `get size(): (fn(T) -> f64)?` is called through
  `("tw:call", "fn(Any)->f64")`. One key is one set of operations, so
  their wire is the erasure's too: `Any`'s `externref` where the type
  parameter is, in every profile, holding both empties as `Any` does.
  Under GC handles the language converts, as it does around
  `("tw:unbox", T)`. A type parameter named like a declaration is erased
  all the same: under `interface ExportedHandler<Env>`,
  `fn(Request, Env)` is `fn(Request,Any)`, not the function type over a
  declared `Env`. The back-edge of an alias whose recursion grows is
  called on the alias's erased reading, whatever its arguments
  ([§13](#recursion-that-grows)).
* Pairing, finalizers, `destroy` and `@once` are as in [§14](#14-handles).

* A JS → language `fn` position stays `externref`, since it can hold any JS
  function. When the value is a wrapper of the language's own handle (an
  `onclick` the language set, read back), the language recovers the handle
  through the pairing with `("tw:unbox", F)` ([§13](#13-boxes-reference-wire-types-and-generics)).
  Calling it through `("tw:call", F)` also works.

Example:

```ts
class EventTarget {
  addEventListener(type: str, listener: fn(Event));
}
```

* Rust (linear): the import has the wire `(externref, i32, i32, i32)`: the
  target, the `str`, and the env handle.
* When JS dispatches the event, the bridge calls
  `tw:call:fn(Event)(env, event)`.
* If the callback throws `tag:err`, JS sees the mapped error at the dispatch
  site.

## 19. The `tw` protocol

Every bridge ↔ language protocol member is a (group, member) pair in the
`tw` protocol. User keys never start with `tw:`, so the two can't collide.

* **Imports** (the bridge provides): module `tw:<group>`, name = the member
  (for typed operations, the subject type or path in canonical spelling).
* **Exports** (the language provides): one name. Typed operations join the
  op and the subject with `:` (`tw:drop:Counter`). Grouped operations join
  with `/` (`tw:loop/tick`). Allocation and the termination flag are
  ungrouped.
* Every default name is configurable, so fixed toolchain names (such as
  wasm-bindgen's `__instance_terminated`) can be mapped. A profile's
  `rename.<default> = <name>` renames an import group by its module
  (`rename.tw:box = my:box`) and an export by its whole name, a
  protocol name or a key (`rename.tw:call:fn(u8) = cb_u8`). Two exports
  of one name are an error. A profile's text ends an entry at a `,` and
  a line at a `#`, so it renames no name that holds either
  (`tw:call:fn(u8,u8)`, `C#f()`), which only the profile as a value
  does (`Profile::renames`). A module specifier isn't a protocol
  name, so it's never renamed. The profile is shared (§12): the bridge
  takes only the renamed name, and the lowered JSON gives each import and
  export by it.
* A toolchain that can't write these names takes them
  [mangled](#mangled-names).

Notation in the tables:

* `ptr`/`len`/`size`/`align` are `i32` (memory32) or `i64` (memory64).
* `handle` is `i32`/`i64` (linear) or `anyref` (GC).
* `W(T)` is `T`'s wire ([§10](#10-primitives-and-validation),
  [§11](#11-sequences-and-memory)).
* Under `refs = index`, each `externref` is an `i32` table slot (§13),
  including `tw:err`'s under `throws = status`; a status stays an `i32`.
* Under `throws = status`, the user keys and `tw:call`, `tw:unbox`,
  `tw:unboxUnchecked`, `tw:new`, `tw:arr` and `tw:future get<T,E>` lead
  their results with an `i32` status (§15).

### Bridge imports

| module | name | signature | notes |
|---|---|---|---|
| `tw:js/global` | user key | per key | ambient globals (§5) |
| module spec | user key | per key | module declarations (§5) |
| `tw:instanceof` | class path | `(externref) -> i32` | classes only; 0 for a class with no value (§8) |
| `tw:destroy` | `F` or class path | `(handle)` | §14 |
| `tw:call` | `F` | `(externref fn, W(args)…) -> W(R)` | call a JS function |
| `tw:box` | `T` | `(W(T)) -> externref` | §13 |
| `tw:unbox` | `T` | `(externref) -> W(T)` | checked |
| `tw:unboxUnchecked` | `T` | `(externref) -> W(T)` | trusted (§10) |
| `tw:tryUnbox` | `C` or `F` | `(externref) -> W(C?)` | the handle or none (§13) |
| `tw:new` | constructor key | `(W(args)) -> externref` | constructs an exported class with an imported base through JS (§17) |
| `tw:arr` | `len` | `(externref) -> i32` | §13 |
| `tw:arr` | `get<T>` | `(externref, i32) -> W(T)` | §13 |
| `tw:is` | `nullish` | `(externref) -> i32` | 1 for `undefined` or `null` (§13) |
| `tw:is` | `undefined` | `(externref) -> i32` | 1 for `undefined` (§13) |
| `tw:const` | `unit` | `() -> externref` | the unit box, `undefined`: a box's none (§13); the table's `const_base` |
| `tw:const` | `true`, `false` | `() -> externref` | the `Bool` boxes (§13); the table's `const_base + 2`, `+ 3` |
| `tw:tag` | enum path | tag `(W(E))` | §15; `err` for the built-in |
| `tw:future` | `state` | `(externref) -> i32` | §16; 0 pending, 1 fulfilled, 2 rejected |
| `tw:future` | `get<T,E>` | `(externref) -> (i32 present, W(T))` | `,E` omitted for `err` |
| `tw:future` | `error<E>` | `(externref) -> W(E)` | |
| `tw:future` | `cancel` | `(externref)` | |
| `tw:future` | `add_listener` | `(externref, i32 waker)` | |
| `tw:future` | `remove_listener` | `(externref, i32 waker)` | |
| `tw:future` | `suspend` | `(externref) -> i32` | `jspi = on`; suspending |
| `tw:future` | `new` | `() -> (externref, externref)` | future, resolver |
| `tw:future` | `resolve<T>` | `(externref, W(T))` | |
| `tw:future` | `reject<E>` | `(externref, W(E))` | |
| `tw:future` | `states` | `(W(arr<Any>)) -> W(u8[])` | futures as `arr<Any>` |
| `tw:future` | `add_listener_list` | `(W(arr<Any>), i32 waker)` | |
| `tw:future` | `remove_listener_list` | `(W(arr<Any>), i32 waker)` | |
| `tw:future` | `suspend_list` | `(W(arr<Any>)) -> i32` | `jspi = on`; suspending |
| `tw:loop` | `work_available` | `(i32 loop)` | |
| `tw:loop` | `drop` | `(i32 loop)` | |
| `tw:ret` | `<vt>` | `() -> vt` | `results = single`: pop the next spilled slot |
| `tw:ret` | `push:<vt>` | `(vt)` | `results = single`: push the next slot |
| `tw:err` | `E` | `(externref exn) -> W(E)` | `throws = js`; `() -> W(E)` under `throws = status`, reading the kept exception |
| `tw:err` | `set:E` | `(W(E))` | `throws = js`, `throws = status` |
| `tw:err` | `get:` | `() -> externref` | `throws = status`: the kept exception's JS value, null for a foreign one (§15) |
| `tw:err` | `set:` | `(externref)` | `throws = status`: the value an export throws, or with null the kept exception, which traps with none (§15) |
| `tw:table` | `table` | table `externref`, minimum at most `132`, no maximum | §14 |
| `tw:table` | `stack_base`, `const_base`, `heap_base` | global: immutable `i32` | §14; `1`, `128`, `132` |
| `tw:table` | `alloc` | `(i32 n) -> i32 base` | §14 |
| `tw:table` | `free` | `(i32 base, i32 n)` | §14; clears the slots |
| `tw:table` | `dup` | `(i32 slot) -> i32` | §14; a new slot of the same reference, 0 for null |
| `tw:table` | `is_null` | `(i32 slot) -> i32` | §14; 1 for a null slot |
| `tw:table` | `copy` | `(i32 dst, i32 src, i32 n)` | §14; `table.copy` into `n` slots the language owns |

### Language exports

| name | signature | when |
|---|---|---|
| `tw:realloc` | `(ptr old, size old, align, size new) -> ptr` | linear memory configured |
| `tw:free` | `(ptr, size, align)` | linear memory configured |
| `memory` | memory | linear memory configured |
| `tw:terminated` | global: immutable `ptr` address (linear memory) or mutable `i32` state (GC, no memory) | termination flag option |
| `__stack_pointer` | global: mutable `ptr` | `stack = bridge` (§16) |
| the `<export>` of a `tls.<export>` | global: immutable `ptr`, an address | per `tls.<export>` (§16); the language's own name, not renamed |
| `tw:loop/tick` | `(i32 loop, i32 max) -> i32` | async used |
| `tw:loop/next_sleep` | `(i32 loop) -> W(u53?)` | async used |
| `tw:future/wake` | `(i32 waker)` | async used |
| `tw:call:F` | `(handle env, W(args)…) -> W(R)` | per callback type the language provides |
| `tw:drop:F` | `(handle env)` | linear only |
| `tw:drop:C` | `(handle)` | linear, exported class, finalizer option |
| user export key | per key; instance members take `(externref this, handle, …)` | §17 |

### Mangled names

A key and a protocol name hold any character, and an import is a pair. A
toolchain may only be able to name a C identifier, or to import from one
module (a C symbol, of `env`). Under
`mangle = <module>` the language module imports and exports what it does
under any other profile, each by a **symbol**:

* every import `(M, N)` the bridge provides, of any kind, an IR member's
  and a `tw` operation's alike, is of the module `<module>`, under
  `twi__<M>__<N>`;
* every export `N` that is a key or a `tw` name is under `twx__<N>`.

`M` and `N` are the import's module and name, the module after `rename`,
and the export's name, in the tables above. `<M>` and `<N>` are those
**escaped**:
the name's UTF-8 bytes, where an ASCII letter or digit stands for itself
and every other byte is `_` and its two lowercase hex digits. That's
percent-encoding with `_` for `%`, and only letters and digits unreserved.

| | name | symbol under `mangle = env` |
|---|---|---|
| import | `("tw:js/global", "Request#get:url()")` | `("env", "twi__tw_3ajs_2fglobal__Request_23get_3aurl_28_29")` |
| import | `("cloudflare:workers", "DurableObject#get:ctx()")` | `("env", "twi__cloudflare_3aworkers__DurableObject_23get_3actx_28_29")` |
| import | `("tw:future", "get<Response,FetchError>")` | `("env", "twi__tw_3afuture__get_3cResponse_2cFetchError_3e")` |
| import | `("tw:table", "stack_base")` | `("env", "twi__tw_3atable__stack_5fbase")` |
| export | `tw:call:fn(Event)` | `twx__tw_3acall_3afn_28Event_29` |
| export | `tw:loop/next_sleep` | `twx__tw_3aloop_2fnext_5fsleep` |
| export | `memory`, `__stack_pointer` | as written |

* A symbol matches `[A-Za-z_][A-Za-z0-9_]*`, and starts with a letter. It
  holds `__`, which C++ reserves to the implementation and C doesn't.
* An escape holds no `__`, since an `_` is followed by two hex digits. So
  the first `__` after the prefix ends the module, and a symbol reads back
  as the one import or export it names. No other string reads back: a
  letter or digit is never escaped, and a hex digit is never uppercase. Two
  names never share a symbol, so nothing is resolved when a module is
  built.
* The prefixes keep an import's symbol from an export's, where a
  toolchain declares both in one namespace, and both from its own.
* A symbol reads back with no table, which a hash wouldn't: a trace, a
  name section or a check of a built module restates the rule.

  ```js
  const esc = (s) => s.replace(/[^A-Za-z0-9]/gu, (c) => [...new TextEncoder().encode(c)].map((b) => "_" + b.toString(16).padStart(2, "0")).join(""));
  const mangle = (...n) => (n.length === 2 ? "twi__" : "twx__") + n.map(esc).join("__");
  const demangle = (s) => s.slice(5).split("__").map((p) => decodeURIComponent(p.replaceAll("_", "%")));
  mangle("tw:future", "state"); // "twi__tw_3afuture__state"
  demangle("twi__tw_3afuture__state"); // ["tw:future", "state"]
  demangle("twx__tw_3arealloc"); // ["tw:realloc"]
  ```

* A symbol has no length bound. Of `@cloudflare/workers-types`' at the
  time of writing, the median is 74 bytes, a handful are over 255, and
  the longest, the object constructor of `AiModels` (§7), is 2899, of a
  key of 2246.

The symbols are of the names this spec gives the language to declare. An
export the toolchain names is read as it is written, since the language
can't declare it otherwise: the memory, `__stack_pointer` and the export
of a `tls.<export>` (§16), and any export a `rename` names, which is
there to give the toolchain's name for it. So
`rename.tw:terminated = __instance_terminated` is the export
`__instance_terminated` with `mangle` as without it, and never a symbol
of either name. An import's group is renamed and then escaped, since a
module of its own is what the toolchain can't import.

The prefixes are the bridge's. An import of the module under `twi__` that
doesn't read back, or that names nothing the bridge provides, is an error,
as is one of another module that the bridge would provide unmangled. Any
other import is the embedder's, of the module too: the toolchain's own
(an imported memory, a stack pointer) are passed to `instantiate` under
it, beside the bridge's. Any other export that isn't under `twx__` is
the toolchain's own, which the bridge doesn't read, and one under it that
doesn't read back is an error.

A module specifier is escaped into the symbol like a group. The language
never imports from the specifier itself: the glue does, and gives the
member under the module the language declares it with (§5).

It is one setting. A toolchain with either limit alone, one module or C
identifiers, is given the same symbols: they hold the module, so they are
distinct in one module, and they are identifiers wherever they're
declared. A setting for each would leave a module specifier to be
mangled by a third rule.

A generator in Rust doesn't state the rule: it takes each import and
export from the profile (`Profile::import`, and `Profile::export` by an
export's default name). The lowered JSON gives each member's `"symbol"`,
and every protocol name it has as the language declares it. A generator
reading it applies the rule to the names it makes itself: the key of a
mono variant (§13) or of an arm variant (§7), and the protocol names the
JSON doesn't give. An export of those that a `rename` names is as
written, and any other the symbol of its default name. The rule in
another language is `mangle` above.

## 20. End-to-end example

```ts
ir 1;

enum FetchError extends err {
  @js(instance = DOMException[name = "AbortError"], args = ($payload, "AbortError"))
  Aborted(Str);
}

class Request {
  get url(): str;
}
class Response {
  new(body: str);
}

@js(
  let c = AbortController.new(),
  args = (input, init? { signal = AbortSignal.any([init.signal, c.signal]) }),
  cancel = c.abort,
)
fetch(input: Request, init: RequestInit?): future<Response, FetchError>;

export namespace default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): future<Response>;
}
```

Language imports (both profiles, except where noted):

| import | wire |
|---|---|
| `("tw:js/global", "Request#get:url()")` | `(externref) -> (i32, i32)` (linear) / `(ref $str)` (GC, `gc` str) |
| `("tw:js/global", "Response.new(str)")` | `(i32, i32) -> externref` (linear) / `((ref $str)) -> externref` (GC) |
| `("tw:js/global", "fetch(Request,RequestInit?)")` | `(externref, externref) -> externref` |
| `("tw:future", "get<Response,FetchError>")` | `(externref) -> (i32, externref)` |
| `("tw:future", "state")` | `(externref) -> i32` |
| `("tw:future", "add_listener")` | `(externref, i32)` |
| `("tw:future", "error<FetchError>")` | `(externref) -> (i32, externref)` |

Language exports: `default.fetch(Request,Env,ExecutionContext)`, of type
`(externref, externref, externref) -> externref` (a future made with
`("tw:future", "new")`), plus `tw:realloc`/`tw:free` (linear) and the loop
exports.

At runtime:

1. JS calls the module's `default.fetch(req, env, ctx)`. The bridge checks
   that the instance hasn't terminated and calls the export.
2. The language reads `req.url` (copied into its carrier), calls `fetch`,
   and listens to the returned future until `get` has its value.
3. If the request is aborted, `error<FetchError>` yields
   `(1 or 2, message)`: `Aborted` when the rejection is a
   `DOMException` named `AbortError`, `TypeError` for a `TypeError`, and
   otherwise `(-1, message)`.
4. The language resolves its own future with `Response.new(...)`, and JS's
   Promise resolves with that `Response`.
5. If the language rejects with an `err` value, JS receives
   `new TypeError(message)` or `new Error(message)`.

Arm indices for `FetchError`: `TypeError = 1`, `Aborted = 2`, `Error = -1`.

## 21. Grammar

```
file        = "ir" "1" ";" ("lib" ident ";")? ("with" ident ";")* item*
item        = doc* attr* decl
attr        = "@js" "(" jsentry ("," jsentry)* ","? ")" | "@fallback" | "@once"
            | "@feature" "(" string ("," string)* ","? ")"
            | "@deprecated" ("(" string ")")?
decl        = namespace | class | interface | struct | enum | alias | module | member
alias       = "type" name tparams? "=" type ";"
namespace   = "export"? "namespace" name "{" item* "}"
class       = "export"? "class" name tparams? extends? implements? "{" (doc* attr* (assoc | member))* "}"
interface   = "type"? "interface" name tparams? extends? "{" (doc* attr* (assoc | member))* "}"
struct      = "struct" name "{" (doc* attr* name ":" type ";")* "}"
assoc       = "type" name "=" "match" ident "{" row ("," row)* ","? "}" ";"
row         = type "=>" type
extends     = "extends" typeref ("," typeref)*
implements  = "implements" typeref ("," typeref)*
enum        = "enum" name (":" inttype | "extends" path ("," path)*)? "{" (arm | doc* attr* "static" member)* "}"
arm         = doc* attr* (name | number) ("(" type ("," type)* ")")? ("=" (int | "." (name | number)))? ";"
module      = "module" string "{" item* exportlist? "}"
exportlist  = "export" "{" name ("as" name)? ("," name ("as" name)?)* "}" ";"
member      = "export"? "static"? ( "get" name "(" ")" ":" type throws?
                                  | "set" name "(" param? ")" throws?
                                  | "new" name? "(" params? ")" throws?
                                  | name tparams? "(" params? ")" (":" type)? throws?
                                  | "const" name ":" type "=" number ) ";"
throws      = "throws" path?
params      = param ("," param)*
param       = pattr* name ":" type
pattr       = "@js" "(" "unshared" ")" | "@once"
tparams     = "<" tparam ("," tparam)* ">"
tparam      = ident (":" type | "in" "(" type ("," type)* ")" | "in" "keyof" type)? ("=" type)?
type        = single
            | single "=" type                         // what a lookup by a key parameter states (§13)
single      = prefix postfix*
postfix     = "?" | "!" | "[" "]" | "[" type "]"      // `M[K]` (§13)
prefix      = "*" "mut"? primary "[" "]" | "*" "buffer" | fntype | primary
fntype      = "fn" "(" ((type ",")* "..."? type)? ")" ("->" type)? throws?
primary     = scalar | "bigint" | "str" | "buffer" | "unit" | "never" | "Any" | box
            | "arr" "<" type ">" | "future" "<" type ("," (path | "never"))? ">"
            | "(" type ")" | "(" type "," ")" | "(" type ("," type)+ ")"
            | string | number | "true" | "false"      // a literal type (§13)
            | typeref
box         = "Bool" | "I8" | "U8" | "I16" | "U16" | "I32" | "U32" | "I53" | "U53"
            | "I64" | "U64" | "F16" | "F32" | "F64" | "BigInt" | "Str" | "Unit"
            | "Vec" "<" type ">" | "Arr" "<" type ">" | "Tuple" "<" type ("," type)* ">"
scalar      = "bool" | "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i53" | "u53"
            | "i64" | "u64" | "f16" | "f32" | "f64"
inttype     = "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64"
typeref     = path ("<" type ("," type)* ">")?
path        = ("." | string ".")? name ("." name)*
name        = ident | string
jsentry     = string | number | "true" | "false"        // enum arm literal
            | "instance" "=" instance
            | "name" "=" string | "object" ("=" expr)? | "index" | "delete"
            | "getter" | "setter" | "optional"
            | "symbol" "=" ident | "this" "=" ident
            | "new" "=" name ("." name)*
            | "args" "=" "(" tmpl? ")" | "super" "=" "(" tmpl? ")"
            | "let" ident "=" expr | "cancel" "=" expr
instance    = pred ("|" pred)*
pred        = path (props | "[" "]")? | props
props       = "[" prop ("," prop)* "]"
prop        = ident ("=" literal | ":" kind)?
kind        = "str" | "f64" | "bool" | "bigint" | "arr" | path   // a class (§4)
tmpl        = telem ("," telem)* ","?
telem       = expr | "$payload" | "..." ident
expr        = literal | "undefined" | "[" (expr ("," expr)*)? "]"
            | (ident "?")? "{" (name "=" expr ("," name "=" expr)* ","?)? "}"
            | ("$result" | ident | path) ("." name)* ("(" (expr ("," expr)*)? ")")?
literal     = string | number | "true" | "false" | "null"
number      = int | float                               // §2

key         = path ("#" | ".") mname targs? "(" (ctype ("," ctype)*)? ")"
            | (path ".")? ("get:" | "set:") name "(" ctype? ")"   // global values
            | (path ".")? name targs? "(" (ctype ("," ctype)*)? ")" // top-level functions
mname       = name | "get:" name | "set:" name | "new" | "new:" name
targs       = "<" ctype ("," ctype)* ">"
ctype       = the canonical spelling of a type (§3)
```

* `T: C` is a subtype bound, `T in (A, B)` a concrete bound and
  `K in keyof M` a key bound (§13).
* A `string` in type position that no `.` follows is a literal type, so a
  lone quoted type name is written `."name"` there, and in a canonical
  spelling.
* `type` begins an alias only before a name and `=` or `<`, and an
  associated type only before a name and `=`, so it stays a member name
  (§3, §13).
* `const` begins a constant only before a name and `:`, so it stays a
  member name too (§6).
* A `|` in type position is no type (§8). In a canonical spelling,
  `|throws:` is the function type's `throws` (§3).
* An `exportlist` entry names a type as it names a value (§5): what it
  exports follows from the declaration it names, so it takes no marker.
* In a `ctype`, a type declared in a `module` block is the path
  `"spec".Name` (§3); `name` already admits the quoted segment.
* A `jsentry` that's a lone string, number or boolean is an arm's
  literal. A class match that starts with a string goes on with `.`, `[`
  or `|`.

## 22. Future work

Deferred, and not part of this version:

* error `stack` and `cause`; multi-field `throws` arms;
* reinit after termination (it needs a bulk destroy of every handle, plus
  an instance generation so stale finalizers can't reach the new instance);
* multiple memories, and table64;
* JS-side cancellation of language-created futures;
* custom descriptors for exported classes;
* language-built GC scalar boxes as an optional fast path (`tw:unbox` would
  accept them);
* symbols beyond the well-known ones;
* binding a JS receiver to a parameter (`@js(this = p)`), for callbacks whose
  `this` carries meaning; the entry is reserved and rejected;
* a general intrinsic namespace beyond the typed-array and `DataView`
  `view` intrinsics;
* `tw:arr` operations beyond `len` and `get`;
* Rust directly on the `tw` ABI (reading 2), pending externref support in
  Rust. Until then Rust bindings are generated through wasm-bindgen from the
  IR. Every IR decision stays compatible with externref-native Rust.
  [examples/rust-bridge-experiment](examples/rust-bridge-experiment) is
  an experiment with it for stable Rust, under `refs = index`.

## Open items

None. Every question raised while writing this version is settled in the
sections above, and everything deferred is listed under
[Future work](#22-future-work).
