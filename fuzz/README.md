# ts-gen-fuzz

A fuzzer for the ts-gen IR ([IR.md](../IR.md)).

The IR's pipeline is a chain of stages, each total on what the one before
accepts. A **generator** writes IRs, and an **oracle** checks one arrow of
the chain on each.

```sh
just fuzz                                   # every oracle, seeds 0..10000
just fuzz text-roundtrip --seeds 0..1000000
just fuzz text-reparse --secs 60 --keep-going
just fuzz --secs 240                        # every oracle, sharing four minutes
just fuzz --list
```

A failure prints its oracle, its seed and its reduced input, and
`just fuzz <oracle> --seed <n>` replays it. An oracle's seeds run on every
core (`--jobs <n>` says how many), taken in order, so a range of seeds
gives the same failures however many it runs on: the lowest seed that
fails, or with `--keep-going` the lowest of each kind. `just test` runs
every oracle over a fixed range of seeds (`FUZZ_SEEDS` widens it), and CI
fuzzes each change for what its build leaves of three minutes.

| oracle | checks |
|---|---|
| `lower-total` | a `.d.ts` lowers, by default and with `--strict-nullable`, to an IR that validates, names every declaration, and prints to text that parses back equal; each constant the text declares is a constant of the IR, of its literal's value and its tag's scalar; each declaration it tags `@tw-struct` is a struct of the IR, of properties the text writes, or is warned of by its name, for no reason of what names it but a declaration that extends it, and the IR has no other struct, and has the same without the text's `@throws` tags; with its declarations in the reverse order it lowers to an IR that validates too, with the same `type interface`s and the same structs; and a map that a function, a class or a variable names only where the IR states less than is written, or where the source alone reads a value, is an `interface` of it; and under `--no-type-interfaces` the same declarations lower to an IR that validates, states no `type interface` and has the same structs |
| `lower-siblings` | one TypeScript type lowers alike in the positions IR.md §9 and LOWERING.md read alike: through an alias, with each empty, as a setter, nested, under `NonNullable` and `@tw-nullish`; a member returning a `Promise` rejects with what its `@throws` says (§16), written on it or in an `--annotate` side file; and a `@deprecated` or a `@tw-feature` is stated on the member it is written on, a constant too, and on no other |
| `rust-total` | a `.d.ts` generates Rust, by default and with `--experimental-generic-mono`, that parses, skips nothing but for a listed reason or a struct where CONVENTIONS.md has no wrapper convert one, and has an import for every other member of the IR, and none for a member of a `type interface` |
| `rust-siblings` | a member has the same Rust types written out and through an alias, and the alias is declared as its type is as an argument |
| `rust-gates` | a `.d.ts` that states features generates Rust, by default and with `--experimental-generic-mono`, whose gates add only themselves and the doc lines that say them, and under every set of its features, with what each enables in the `[features]` table: every type, module and function an item names is there, every private item is used by another, and a public item is there where the features its doc requires are enabled; the table has the features the IR states and is TOML `cargo` reads; each constant of the IR is a `pub const` that is there only with the features it and what it is in state, and is deprecated as the IR states it |
| `text-roundtrip` | a generated IR, and a generated type, print to text that parses back equal |
| `text-reparse` | edited text parses or is an error, and what parses prints to text that parses back equal |
| `validate-total` | validating any IR the grammar writes gives a verdict |
| `validate-accepts` | an IR built valid from the spec's rules validates |
| `validate-rejects` | a valid IR with one rule broken is rejected, for that rule |
| `layout-total` | a valid IR has a layout for every member, and for the variant each arm of a parameter's payload enum derives, and a JSON lowering, under any profile; the JSON has each constant as it's declared, with the features and the deprecation it states and nothing of a call, and its value's text reads back as the number |
| `bridge-total` | a valid IR's bridge generates, or refuses it for a listed gap; its module validates and its glue parses |
| `names-link` | a language module written from the lowered JSON alone links: the bridge takes each name it gives, with the type it gives |
| `order-invariant` | declarations in another order have the same keys and signatures, and the same constants |
| `alias-transparent` | an IR with its aliases written out has the same keys and signatures, and the same constants |
| `lib-scoped` | a lib's members have the same keys and signatures under an IR that declares the lib's names |
| `features-inert` | an IR without its `@feature`s and `@deprecated`s has the same keys and signatures, and lowers to the same JSON but for its `"features"` and `"deprecated"`, which it has where the IR states one, of a call, of a constant or of a `type interface`'s property |
| `mono-refines` | a mono variant has the signature of its member written out with its type arguments (§9), refines the erased one, and is the one the bridge takes |
| `spelling-reads-back` | a type's canonical spelling parses, to a type spelled the same |
| `runtime-echo` | a value sent through the language comes back as it went, under every profile, and leaves no allocation |
| `names-grow` | a `.d.ts` with declarations added after it names what it declared before the same: each declaration's path, each enum arm and its index, each member's key, each constant's type and value where it's declared, and each public item of the Rust, by default and with `--experimental-generic-mono` |
| `reach-matrix` | a generic that keys its type parameter and is named at an interface, with one more member, a case of the reach matrix: where the text without the member lowers the interface to a `type interface`, a member that has a value of the parameter cross lowers it to an `interface`, with what it extends; and with any member the text lowers to an IR that validates |

## How a case is made

Every decision a generator takes is read from a `Source` of bytes, so a
case is a function of its bytes: a seed expands to them, and the reducer
shrinks a failure by dropping and zeroing them. An exhausted source answers
0, and each generator puts its smallest alternative first.

`gen::syntax` writes the text format's whole language (§21): every IR the
grammar spells, valid or not, a constant of any type among its members,
a `type interface` among its interfaces and a struct of any fields, none
too.
Its module docs list the model values the text has no spelling for.

`gen::valid` writes valid IRs (§2 to §17), from the spec's rules and not
from the validator's code: it declares every name first, then fills each
declaration with types that only refer to what its position allows.
A type parameter may take a declaration's name, which a path of one
segment then names (§4). A class extends one class and implements
interfaces, an exported class too, and declares each property they and
what they extend have that it and the classes above it lack, with the
interface's type arguments written in, or `Any` for one that doesn't
stand wherever a member writes its parameter (§4). A unit arm's literal
is a string, a boolean or
an integer, each once in an enum and its bases (§8). A carrier enum
stands as a payload, an element
and the parameter that tells two overloads apart (§7). An import's
parameter takes a payload enum, which derives a variant key per arm
where each arm's is its own, whether or not the bridge can tell the
arms apart (§7, §8). An alias's body is
any type, a function type, a future and a nullable one too, and a
function alias may name itself (§3). A member may be keyed by a map's
property (§13), and a template may read a property through a parameter
(§7). A `type interface` (§4) is a map no value is, of getters or of an
`@js(index)` reader, which extends those before it and a map a value
is. It is named where no value of it crosses: by a function keyed by
its properties, and as the bound of a type parameter that a class or an
interface reads as a map alone, and that parameter's argument, in a
parent and in a signature, where it is the bound or a map that extends
it. Its properties' types are of what is declared before it, so none is
a `type interface`, and one is a struct at times, alone, under an empty
or as an element. They are drawn after everything else an IR has,
each with what names it, so the rest of it is what its bytes wrote
before. A method of an imported class may be element access (§6), of an
instance or of the class's value: a read, a write or a delete, by a
string, an index, or each as two overloads, with no other `@js` entry.
Constants (§6) are put last, beside every member of their
container: the statics of a class, an interface and an enum, and the
values of the top level, a namespace and the module, which exports each.
An exported class and the exported namespace have none, since a constant
is nothing the language provides. One is a number at an
edge of what a number scalar holds, or inside it, of a scalar that holds
it exactly, and is named as itself, by what the text quotes, a keyword,
a declared type that its container doesn't declare beside it, or a
member beside it that is no property of its side. Module specifiers and property names are of what the text quotes
and the protocol's names nest: commas, brackets, quotes and spaces. A
declaration and a member, a constant too, name a feature, alone or in a
namespace, a module or a class that names one, and each of them, one
overload of two and an arm is deprecated, with a note or none (§4): by a source of
their own, the bytes of how many names the IR has, so an IR is the one
its bytes wrote before, with these on it. It
writes one IR and no lib (§5), since each oracle validates, lays out and
bridges one IR alone, but for `lib-scoped`: that one reads the IR as a
lib, under an IR that is `with` it and declares another type at each of
its types' paths. Structs (§4) are a pass of their own, over the IR as it
is filled and from a source of their own, so an IR is the one its bytes
wrote before, with these in it, and before its `type interface`s, so
no field names one: a tuple of the IR becomes a struct of
its elements, declared at the top level, in a namespace or in the
module, which exports it as a type at times, with a field or two more,
a field of a struct declared before it among them, and at times a field
that holds the struct itself as a class's type argument; a field is
named by an identifier, by what the text quotes, a keyword, a number or
`__proto__`, and states a feature or a deprecation. New members then
take and return a struct, an import's, an export's and a class's: as
itself, under each empty, as the element of an array and of an array
box, in a tuple and a tuple box, as a future's value, in a function
type, and as a class's type argument; and an enum that tells its arms
apart takes one as an arm's payload. `tests/smoke.rs` lists the constructs it doesn't
build yet, and holds its IRs to every kind of layout in each position,
to each way a parameter takes a payload enum, to each element
access, to each way a `type interface` is named, and to a constant of
each number scalar at each of its edges,
in each place one is declared, that states a feature and a deprecation.

`gen::mutate` is a list of edits that each break one rule, with the error
the rule earns. A type edit picks its site among every type nested in the
IR, so a rule is checked wherever a type can stand, and an edit of a
feature or a deprecation among every declaration, member and arm, a
constant's among them. A constant is no
call, so an edit of a member leaves it alone, and it has its own: a value
one past what its type holds, or that is no number, a type that is no
number scalar, an instance's constant, one with an attribute, an
`export`, a parameter or a `throws`, one of an exported class or in an
exported namespace, one declared twice or beside an accessor of its name,
one named as a type beside it, and one a module doesn't export. So has a
`type interface`: one stated of a class, or of an interface with a
member that is no property, one given such a member, an `instance` or
an associated type, and one named where a value crosses, as a
parameter, a result, a parent or a struct's field. So has
a struct: no fields, a field twice, a field that reaches the struct
directly, under an empty, in an array, a tuple, a box, a future or a
function type, and through an alias, an enum or another struct, a
`@js(...)`, a `@js(fallback)` or a `@js(once)` on one or on its field, a
field of `never`, of a view or of a literal type, a struct declared
twice or under a built-in type's name, one given type arguments, one a
class extends, one that bounds a type parameter, one an index reads as
a map, one an `instance` tests for and one an error arm's `new` names.

`gen::profile` writes a profile (§12): a preset, or one with any of its
settings moved, with up to three of the protocol's names renamed
(`rename.*`, §19), and a quarter of the time with its names mangled
(`mangle`, §19), into `env`, a specifier or a group's name. What a profile doesn't carry isn't a failure: a linear
carrier without a memory, and under `results = single` a second result
that isn't a number or an `externref`, or a table of the language's.

`lang` writes the bridge generator's third input, a language module, from
the IR's layouts. It passes values through: each import is re-exported as
`call:<key>`, the variants its enum and `buffer` parameters derive
(§7) beside it, and each export forwards to `("test:impl", key)`. It exports
what the bridge asks for by name too, a callback's trampoline and a
handle's drop. Each protocol name is the profile's, and each import and
export as the profile has it (`Profile::import`, `Profile::export`): a
symbol under `mangle`, but an export a `rename` names. For half of
`bridge-total`'s cases it takes the mono variants of a keyed member too
(§13), one for each property of its map: an import beside the erased
one, and an export in its place.

`oracle::names` writes that module from the lowered JSON instead, as a
generator of another language would, and from nothing else: an import
for each `{"module", "name"}` the JSON has, typed by the `params` and
`results` beside it, and an export for each member, trampoline and drop
the JSON says the language provides. Each name is the JSON's as it
gives it, under a profile that renames its group or its export too
(§12), or mangles it: a symbol then reads back as the name, and is an
identifier, and a renamed export is as the `rename` writes it (§19). Where the JSON names an operation
and gives it no type (a host box, a future, an error's tag), the module
imports it with the type the bridge's error reports, so only its name is
checked. The JSON says which parameters have a variant per arm and
names no variant of one (§7), so a member is imported whole. Half its cases are
`gen::valid`'s, and half are of the shapes whose names carry an empty: a
function type, a future, a box and an array under each of `?`, `!` and
`?!`, from JS and from the language, with a result that ends in one, and
aliases of these.

`oracle::mono` writes a generic class and the same class with no type
parameters, each member's types written out with the type arguments by
its own table of how empties compose (§9). It writes an empty over a
type parameter in every position, `T?`, `arr<T!>`, `fn(T?!) -> T?`,
`future<T?>` and aliases over `T`, and type arguments that carry each
empty.

`gen::data` writes a type whose values JS can make and compare (§8 to
§13), in an IR that echoes one through the language: an export `echo`
lends its argument to an import and returns it, and an export `make`
returns what an import gives. One case in four has these imports as
element access (§6) on a class's value, at an index the language gives:
`echo` writes the element, and `make` reads it and then deletes it. A
payload enum's arms each take what no
other's test passes (§8), so a value has one arm, and the import is
called with the enum, never a variant of it. A unit arm's literal is a
string, `true`, `0` or `-1`, and none is beside a boolean or a number
arm, whose test takes it. A carrier enum is a
value, and a payload, as its number. An arm in three is deprecated and
the exports name a feature, which no value shows (§4). The type is echoed as it is, behind
an alias `type A = T`, behind a generic one `type G<X> = X`, or under an
empty of the alias, which composes with the alias's own (§9). `lang`
writes the
module doing so, over
`bridge/tests/runtime.wat`, which counts its live allocations.
`js/runner.mjs` instantiates the bridge under each preset and one
generated profile, sends seeded values of the type, and compares what
comes back and what the language's import saw with what the type says
of each: an empty comes back as the one its type writes (§9), and a box
or a host array as it was (§12, §13). An element the language wrote is
what its import saw, and one it read is deleted. It then sends a value
that isn't
of the type, an `undefined` where a `T!` holds none, which is a
`TypeError` where it's validated and the absence where it's trusted
(§10). A struct (§4) is a tuple's elements one case in two, its
fields named by an identifier, by what the text quotes or by a number:
the runner sends an object whose
fields are its own or its prototype's, with a property the struct
doesn't declare at times and none for a field that is absent, behind a
proxy, and holds that each field is read once, in the order declared,
and no other; what comes back is a new plain object of the fields that
aren't `undefined`, in that order; in a box it is the object that was
sent, and as a host array's element a new object of the fields
declared, each empty as it was. A value that is no object, or has a field of another
type, is the `TypeError` where it's validated. A profile under which
the type's wire differs by direction, which the module can't forward, is
left out. It needs Node 26, and
without one `runtime-echo` passes unrun, except under `CI`.
`FUZZ_DUMP=<dir>` keeps the IR, profile, language module and bridge of
each case run, to read or to run by hand.

`gen::dts` writes small `.d.ts` texts, the producer's input and through
it the Rust generator's, over the declarations and types whose lowering
turns on `null` and `undefined` (§9), and the tags that say how a call
fails (§16): classes, class-like and dictionary
interfaces, functions, variables, aliases, generic ones too, and
namespaces; properties that are `readonly` or optional, accessors,
methods with optional and rest parameters, optional methods, statics,
constructors and overloads; and, as their types, the primitives, `any`,
`unknown`, `void`, `never`, an empty alone, a class with its argument, a
union with `null`, `undefined` or both, string literals and their
unions, arrays, tuples, `Promise`, `Record`, `Map`, function types,
aliases, `NonNullable`, `Exclude`, `Partial` and an indexed access.
A dictionary in four is tagged `@tw-struct` (LOWERING.md, "Structs"),
half of them as the alias of an object type, by what the draw of its
kind leaves over: one with no property, one that extends a class or an
interface and one that an interface extends are among them, which stay
what they are with a warning, and so are one that a keyed shape keys,
indexes or names as its generic's argument and one that a `@throws`
names, which are structs all the same, where the use is read without
the struct and warned of.
It writes the constants of LOWERING.md's "Constants" too, each a numeric
literal (an integer, a fraction, a hex and an exponent) under a
`@tw-abi` of a scalar that holds it at times: `static readonly` in a
class, a `const` of the top level and of a namespace, an interface and
the `declare var` of its constructor with the literal on the variable
and at times on the interface too, and a variable that is an object of
constants. `lower-total` finds each by its name in the IR.
It writes the keyed shapes of LOWERING.md's "Type parameters" and
"Reach" too: a type parameter `K extends keyof M` on a function and on a
method of a class and of an interface, a static one too, with `M[K]` as
a parameter, an optional one, a callback's parameter and the result,
alone, in a `Promise`, in an array and beside `undefined`, each or none.
`M` is a dictionary, a class or an interface the text declares, in a
namespace too, which its other declarations name as a value or don't; a
map declared for the shape, an interface or an alias of an object type,
with a property that is no identifier at times, and of types that are a
class, a primitive, an
empty beside one, a function type, `any` and a dictionary of the text;
a map that extends one of these; and the type parameter of a generic
class or interface (`class Kt1<M extends Record<string, A>>`, of `any`,
or unbounded), which a variable, a function's result and a parent
(`extends Kt1<Km2>`) name at a map. A generic names itself at its
parameter, and one to three of them are a cycle: each has a property of
the next at its own parameter, and members that key the parameter, hold
it, or key and index another of the cycle at it
(`q<K extends keyof Kg2<M>>(key: K): Kg2<M>[K]`). A map is a value at
times, of a variable, and an interface with keyed methods is at times
reached by none. Under a bound of `A` the argument is an interface,
which the producer reads and `tsc` wants an index signature of. These
are drawn after everything else a text has, up to three shapes, and
each declaration is put at a place among the others that is drawn too,
a map before what keys it or after: the rest of a text is what its
bytes wrote before, in the same order, with these among it. A text
`grown` has them in both parts, and the added one keys only what is
added, with no bound on a generic's parameter: an interface nothing
reached is kept whole, `Record` as the bound of an unreached generic
too, and keyed by what is added it would be a `type interface` without
its members' names, which `names-grow` would find: the last but one of
the gaps below. `lower-total` lowers each text with its declarations in the
reverse order as well, as `reordered` gives it: what is a `type
interface` doesn't follow the order.
It writes the erased shapes of LOWERING.md's "What the IR doesn't
state" too, up to two of a text, drawn after the keyed ones: a
declaration that names a map declared for a keyed shape only where the
lowering reads a type as less than it is written. One is a function
with a type predicate (`x is Km1`), with a `this` parameter of its own
or of a function type it takes, with a result that is a conditional
type, an index of a tuple (`[Km1, string][0]`), an alias of a
conditional at the map (`Ku2<Km1>`) or an interface that extends
`Array<Km1>`, with a parameter that is a constructor type or an
intersection (`T & Km1`), or with a type parameter bounded by `Km1[]` or
by `Km1 | undefined`; a class with a type parameter that defaults to a
conditional, with a member keyed by a `unique symbol`, or that
`implements` the map, whose properties it declares again as `tsc` wants;
or a constant of an interface with a construct signature, or with a
call signature beside a property. Nine more have what is erased beside
what isn't: a `this` parameter of a method and of a function that key a
map, the same or another, and return an index of it
(`n2<K extends keyof Km3>(this: Km1, k: K): Km3[K]`); of a method under
a `@tw-abi u32` and under a `@tw-nullish`; two arms of one union, two
conditionals and two function types with a `this` parameter, of two maps
where the text has two, both named with it; a construct and a call
signature in a second block of an interface, the first a property's,
with a constant of the interface, which the second is without at times;
and an alias nothing names, a union with a function type whose `this`
parameter is the map (`type Kl4 = string | ((this: Km1, ev: C2) =>
void)`), beside a class or an interface of the text. Four more name the
map through another declaration: as the argument of a class whose type
parameter only a `this` parameter names, at a generic that keys its own
(`n3(this: Ke2<X>): void`, of `Ke4<Km1>`), where it is a map still, and
the text is held to an IR that validates; as the argument of a class
whose type parameter is an arm of a union, beside a method that keys it
(`r3(next: T | ((prev: T) => T)): void`); in a constructor type that is
a property of an interface keyed alone, which a function's result
copies (`Pick<Kl2, "p3">`); and as the argument of a generic alias, an
object type beside `null` with a type predicate over its parameter
(`type Ku2<T> = { p3: (x: unknown) => x is T; q4: number } | null`),
which a class's property is of. The type parameter of the first two is
bounded by `Record<string, any>` in half, where a keyed generic's may
be, and the producer reads no key of one that isn't. But for the first
of those four, the source names the map where a value is typed, and its
map is a value however it is
keyed: `reordered` gives the names of the maps so named with the text,
and `lower-total` holds that none is a `type interface`. The maps are the ones a text declares for
a keyed shape, never a type parameter. Seven more name the map where
the walk of the source has a reading of its own (LOWERING.md, "Reach"),
which nothing of the IR shows: in the keys of a mapped type that hold
its `keyof` and aren't one (`{ [K in Extract<keyof Km1, string>]:
Km1[K] }`, under `Exclude<keyof Km1, never>` and as `keyof Km1 &
string`), a function's parameter or its result, and the same over the
type parameter of a class or an interface that keys it, named at the
map; as an `infer` name of the map's, past the branch it is bound in
(`type Ku2<T> = T extends Promise<infer Km1> ? never : Km1`, of a
function's `Ku2<string>`); as a function type's own type parameter,
which the parse binds none of (`cb: <Km1>(x: Km1) => void`, and `r3:
<T>(x: T) => T` in a generic over `T` that keys it); as `this`, in a
property of a map the shape declares and keys itself (`p3: this`,
`this[]`, `(x: this) => void`); and as the argument of a generic
TypeScript's lib has too, which the text declares again with a member
of its own, once (`interface Promise<T> { q3(): void; }` beside `h4():
Promise<Km1>`, and `PromiseLike`, `Set`, `Map`, `WeakMap`, `Iterable`,
`ArrayLike` and `ReadableStream`). `lower-total` lowers with no lib IR,
and the producer reads each of the eight with no declaration of it, so
it holds them to no parameter that is a map alone there too. Each of
the seven is a value's reference, and its map one of those `reordered`
names. The first sixteen shapes are drawn by the bytes that
drew them before there were more, so most texts are what they were. In
a text `grown` the first part names a map and a class of its own, and
the added part any, and keys what its keyed shapes do. It declares no
generic of the lib again, and names one the first part did or the
lib's own: the last of the gaps below.
A function, a method, a property, an accessor, a variable and a
constructor has a doc comment at times: `@tw-nullish`, or `@throws` of
`never`, `TypeError`, `Error`, an error
class the text declares, a class that isn't an error, a name nothing
declares, a union, a `{@link}`, several lines, and a line that names no
type. One method or function in four returns a `Promise` of its result,
so the tag is over a result that is a `Promise` and one that isn't. A
tag is chosen by a draw the text makes without it, its doc comment's or
the one of its member's kind, so it shifts no other byte.
Every text is one TypeScript accepts: a name is declared before it's
read, and `void` and `never` are results. `file` writes a few
declarations, and `siblings` writes one type `T` in each position the
spec reads alike, as the members of one class: before another parameter,
last, optional, a result, a property, each with `null`, `undefined` and
both, through `type S = T` and `type G<X> = X`, nested in an array, a
tuple, a `Promise`, a type argument and a function type, under
`NonNullable` and under `@tw-nullish`. `later`, which returns
`Promise<T>`, is written under `@throws` of `never` and of two error
types `E` and `X`, written out
and through `type SP = Promise<T>`, and in each form the tag takes: a
union, `never | E`, two lines, and a line that names no type.
`sided` gives the text again
without these tags, and the side file that has them: `Sib` with only the
members that had one. For the producer `Sib` has members that are
deprecated and that state a feature, a constant of each among them. The oracles state each relation
from the spec's words and compare what the producer, or the Rust
generator, made of the two members; a type is compared as its shape, so
an enum or a dictionary the producer names for where it's written is the
same in both. A text is for one stage (`For`), and steps around that
stage's gaps alone. `rust-total` reads the generator's warnings, and allows a
skip only by the messages in its `SKIPS`, and of a struct only where the
member names one in a place CONVENTIONS.md's "Structs" lists.
`FUZZ_DUMP=<dir>` keeps each text, to check with `tsc`.

`featured` writes a text of `file`'s shapes that states features
(LOWERING.md, "Features"), which `rust-gates` generates with
`--cargo-features`: a `@tw-feature` or two on a declaration, on `A` and
the base declarations, and on a member, as often as the text's first
draw says, of nine names `cargo` takes, a `.`, a `+` and a letter past
ASCII among them; a class or an interface that extends `A` or one
declared before it, whose features its own enables in the table; and a
method or a function that returns bytes, which Rust reads through one
private helper. A constant states features as a member does, in each
form `file` writes one, and a `@deprecated` with a note or none in one
of four, beside its `@tw-abi`; the interface of a static side and an
object of constants state them as a declaration does. It draws for
each, so `file`'s texts are as they were.

`oracle::gates` reads the gated Rust with `syn`, and with nothing of
the generator's pass. A `#[cfg]` is `feature = ".."`, `all(..)` or
`any(..)`, on a module, a block of imports, an `impl` or an item of
one, and leaves out what it is on; one anywhere else is a failure. A
path is resolved from the module it is written in, through that
module's `use`s, so a name the file doesn't declare there is another
crate's, and a type parameter, a variant, a field and a local are no
type. `extends`, `static_method_of` and `is_type_of` are read from
`#[wasm_bindgen(..)]`. A method called on `self`, on a field of `self`
or on a local of a stated type is one of that type. On anything else it
is read by its name alone, as a macro's arguments are, which says what
may use a private item and never that a name is left out. A private item
that nothing uses with every feature enabled isn't the gates' to use.
Every set of features is checked up to ten of them, which is more than
a text states. It doesn't hold that a feature enables no more than it
has to, as that compiles. A constant is held to the IR too, which the
gates alone aren't: it is found by its name, its gates and those of the
module or the `impl` it is in have each feature it and what it is in
state, or one that enables it, its own gate has no other, and its
`#[deprecated]` and note are the IR's.

## Names under growth

A name is stable under additions where it depends on nothing that can be
added: itself, and what owns it (LOWERING.md, "Declared and named").
`names-grow` holds that of new declarations. `names-extend` adds members
to a class or an interface the text declares, where an overload still
renames its siblings' variants: it is in `OPEN`, the oracles that don't
hold yet, which a run takes only by name.

`tests/growth/` holds the additions that renamed a declaration once, each
a `.d.ts` with a `//! @added` line: the names of what is above the line
are held to be those of the whole text. `tests/growth/open/` holds the
ones that still rename, and a case there that stops renaming fails, to be
moved up.

## The reach matrix

`gen::matrix` writes one shape in each way a library declares it: a
generic `Store<T>` that keys `T`, named at a plain interface `Settings`,
with one more member (LOWERING.md, "Reach").

```ts
interface Ev { type: string }
interface Settings { depth: number; label: string }
declare class Store<T extends Record<string, unknown>> {
  get<K extends keyof T>(key: K): T[K];
  getState(): T;
}
declare const s: Store<Settings>;
```

A case is one choice of each of five tables, and its id is their names:
this one is `cls.rec.const.get.getState`.

| table | | a choice is |
|---|---|---|
| holder | 18 | how `Store` is declared, and where the member is written: a class, an abstract one, one in a namespace, an interface, one in two blocks, one with the `declare var` of its constructor, an alias of an object type, a class merged with an interface, an interface or a class that a property of `Store` names, a method's result, or a property of an interface between them, two interfaces that name each other, a parent class or interface, a child, and an interface the class implements or its own interface extends |
| bound | 8 | what `T` extends: `Record<string, unknown>`, `Record<string, any>`, `object`, an interface `Base` that `Settings` then extends, or nothing, and the first, the fourth and the last with a default of `Settings` |
| inst | 26 | how what exists at runtime names `Store<Settings>`: a constant's type, alone, through an alias, beside `null`, in an array, a tuple, a `Map` and an intersection, in a namespace and in a `declare module`; a function's result, alone, in a `Promise` and in a union, its parameter, its callback's parameter, its `this` parameter and its type predicate; a static property; a property of an interface a constant is of; what a class or an interface extends, with a member of its own or none, and what a class implements; `Store` alone, at its default; and `Store<U>` in a generic class, interface, alias or function that is named at `Settings` |
| base | 6 | the member that keys `T`: `get<K extends keyof T>(key: K): T[K]`, `on` with a listener of `T[K]`, `has(key: keyof T)`, and `get` beside a member that passes `T` on to a generic that only keys it, `Store<T>`, `Store<U>` of a `U extends T` or another interface |
| member | 346 | the member, with what it has `Settings` be: `V` (282), a value of `T` crosses a declared API, so `Settings` is whole; `M` (41), `T` is only a map there; `D` (23), a type derived from `T` by a utility type or an alias, where either holds |

The members are what libraries declare of such a generic (state stores,
forms, query builders, event emitters, schemas, the handlers of
workers-types), each position a type parameter is written in, and the
ones the lowering reads as less than is written, in the holder, in a
generic it names and in an inline object. The first, `ctl`, is empty: a
case with it is the control of its context, the four other choices. A
few cases have no text: a member of a class alone (a constructor, a
static, a modifier) in an interface, a call signature in a class body,
`Store` at its default under a bound without one, and a class that
implements a class.

A case says something where its control lowers `Settings` to a `type
interface`, and is skipped where it doesn't: a `Settings` that is whole
without the member says nothing of it. `reach-matrix` draws up to four
cases of a seed, to the first that isn't skipped, and lowers it against
the std lib as `ts-gen --ir` does. It fails as `a value's interface reduced` where
the member is a `V` and `Settings`, or `Base`, is a `type interface`,
and as `a text of the matrix lowers to no IR that validates` with any
member. Each names its member in its second line, so `--keep-going`
prints one failure of each member. A control is lowered once in a run.

A seed whose cases are all skipped passes, so the oracle would hold of
nothing were no control to reduce `Settings`. `tests/matrix.rs` holds
it to a floor: of the seeds `just test` runs it over, nearly all draw a
case under a control that does.

The matrix is seven million cases, five million of them under a
control that reduces `Settings`, and a seed draws one. So
`tests/matrix.rs` runs a covering sample, in a test `just test` leaves
out:

```sh
cargo +stable test --profile fuzz -p ts-gen-fuzz --test matrix -- --ignored
MATRIX_COMBOS=48 cargo +stable test --profile fuzz -p ts-gen-fuzz --test matrix -- --ignored
```

It runs every member under each holder and inst, in two of the bounds
and bases whose control reduces `Settings`: with the `n` of them in the
order of their tables, and `p` the index of the holder and inst among
all of them, the ones at `p` and at `p + n / 2`, modulo `n`. That is a
quarter of a million cases on every core. `MATRIX_COMBOS` takes more of
them, at even steps, and at 48 the whole matrix. A failure lists the
members that fail, by what they fail as, each with how many of its
cases do and the id of one. It lowers every control, and fails where
fewer of them reduce `Settings` than did, 16005 of 22464: a control
that turns whole takes its cases out of what the matrix holds.

## Adding an oracle

An oracle is a `fn(&mut Source) -> Result<(), Failure>` listed in `ORACLES`.
It calls `stage` with its input before the code under test, so a panic
reports it. A bug an oracle finds is fixed with a test beside the code it
was in, and the generator isn't narrowed around it.

## Gaps

Where an oracle found something that isn't fixed yet, the fuzzer steps
around it: a generator doesn't write the shape, or an oracle takes what
the stage makes of it. Each gap is listed here with the input that shows
it, and is a `Gap` of `src/gaps.rs`, with its issues. Every step is a
function of that file, which a generator or an oracle calls where the
shape would be, and no other file knows of a defect.

A step asks first whether its gap is open, and each is unless the run
closes it. `--close` takes issues, or `all`, and closes their gaps: the
shape is written, so the oracles say whether the defect is still there.
A gap with no issue yet is closed by its name.

```sh
just fuzz --close 306 layout-total          # fails while #306 isn't fixed
just fuzz --close 306,308 --secs 60
just fuzz --stale --secs 10                 # each gap closed alone, for ten seconds
```

`--stale` closes each gap in turn, runs the oracles that find its defect,
and prints the failure or `no failure`: a defect that is fixed, a step
wider than its defect, or one the time doesn't reach.

Fixing a defect means deleting its `Gap` and its entry here. The compiler
then names every step that asked for it, each of which goes too, and a
`Gap` that no step asks for doesn't compile under `clippy -D warnings`.
A test holds this list and the `Gap`s to each other, by title and issue.

A bridge that refuses a valid IR (`unsupported: …`) is a failure, unless
its message has a shape of `gaps::REFUSALS`, each of which names its
`Gap`. Nothing the generators write is refused as not supported yet.

* **A generic alias applied to itself**
  ([#267](https://github.com/wasm-bindgen/ts-gen/issues/267)).
  `gen::valid` gives an alias
  reference no argument that names an alias, or a payload enum, whose
  payloads could name it. A reference in an argument reads as a back-edge
  of the alias it's an argument to (§3), so the key keeps the alias's
  name, a type parameter in it is rejected, and a payload naming the alias
  has no layout:

  ```ts
  type Wrap<T> = Arr<T>;
  class C<T> {
    f(a: Wrap<Wrap<str>>);   // keyed `C#f(Arr<Wrap<str>>)`, not `C#f(Arr<Arr<str>>)`
    g(a: Wrap<Wrap<T>>);     // "`Wrap` recurses over a type parameter"
  }
  type List<T> = arr<T>;
  enum E { A(List<str>); B(str); }
  h(a: List<E>);             // validates; "`arr<str>` reaches itself", in its layout
  ```

* **A rule broken through an alias**
  ([#268](https://github.com/wasm-bindgen/ts-gen/issues/268)).
  `gen::valid` puts no `unit` in an
  alias's arguments, and no `?` on an alias's parameter. A rule that
  reads a type as it's written isn't checked on an alias's expansion:

  ```ts
  type List<T> = arr<T>;
  f(): List<unit>;           // `arr<unit>`: validates; "a `unit` element", in its layout
  type Opt<T> = T?;
  g(a: Opt<unit>);           // `unit?`: validates; "`unit?` isn't a type"
  ```

* **An array element with no wire value**
  ([#269](https://github.com/wasm-bindgen/ts-gen/issues/269)).
  `gen::valid` puts no `unit`
  and no key parameter inside an array's element. `arr<unit>` is invalid
  (§3), but a tuple of units validates, and so does an array of a key,
  which a mono variant gives a literal type (§13), and `array = gc` has
  no element type for them:

  ```ts
  f(): arr<(unit,)>;         // validates; "a `unit` element", in its layout
  interface Sizes { get small(): u8; }
  export pick<K in keyof Sizes>(keys: arr<K>);
  // `pick<"small">(arr<K>)`: "a `unit` element"
  ```

* **`Unit?!`**
  ([#271](https://github.com/wasm-bindgen/ts-gen/issues/271)).
  `gen::valid` writes no `Unit?!`, and gives an import's parameter no
  enum an arm of which derives one. A box `T?!` is a box
  of the unboxed `T?` (§9), and `unit?` is invalid, so under
  `box-none = unit` it validates and has no layout:

  ```ts
  f(): Unit?!;               // "`unit?` isn't a type"
  enum E { None(Unit); Text(str); }
  g(x: E?!);                 // `g(Unit?!)`: "`unit` takes no empty"
  ```

* **A `unit` arm's variant under an empty**
  ([#356](https://github.com/wasm-bindgen/ts-gen/issues/356)).
  `gen::valid` gives an import's parameter with a `?` or a `!` no enum
  with a `unit` arm. An arm derives the variant that takes its payload type in
  place of the enum, keeping the parameter's `?`s, and each such key is a
  valid import (§7), but `unit` takes no empty (§3), so the parameter
  validates and its variant has no layout:

  ```ts
  enum E { None(unit); Text(str); }
  f(x: E?);                  // validates; `f(unit?)`: "`unit` takes no empty", in its layout
  g(x: E);                   // `g(unit)` has one
  ```

* **A literal type tested from JS**
  ([#287](https://github.com/wasm-bindgen/ts-gen/issues/287)).
  `bridge-total` and `names-link` take the refusal. A literal type's
  value is checked with `===` (§13), but the bridge has no test of one
  as the key of an exported mono variant:

  ```ts
  interface Sizes { get small(): u8; }
  export read<K in keyof Sizes>(key: K): Sizes[K] = u8;
  // exporting `read<"small">(K)`: "unsupported: an arm test for `"small"`"
  ```

* **A recursive alias where the bridge tests or translates**
  ([#288](https://github.com/wasm-bindgen/ts-gen/issues/288), [#307](https://github.com/wasm-bindgen/ts-gen/issues/307)).
  `bridge-total` and `names-link` take the refusal. A recursive function
  alias is one type with one trampoline (§3), but the bridge has no test
  of its back-edge, and under `all-gc` no translation of one:

  ```ts
  type Cb = fn(arr<Cb>);
  f(p: Cb);                  // `all-host`: "unsupported: an arm test for `fn(arr<Cb>)`"
  type Next = fn() -> (Next, u8);
  g(p: Next);                // `all-gc`: "unsupported: translating `fn()->(Next,u8)`"
  ```

* **Two constructors of an exported class**
  ([#308](https://github.com/wasm-bindgen/ts-gen/issues/308)).
  `bridge-total` and `names-link` take the refusal. A named constructor
  keeps a key apart (§6), and dispatch takes the first arm in declaration
  order whose tests pass (§7), `tw:new` the one it names (§17), but the
  bridge refuses two that take the same arguments:

  ```ts
  export class C { new(); new make() throws; }
  // "unsupported: `C.new()` and `C.new:make()` can't be told apart by their arguments"
  ```

* **A GC value in a linear array's payload**
  ([#309](https://github.com/wasm-bindgen/ts-gen/issues/309)).
  `bridge-total` and `names-link` take the refusal. A linear array keeps
  a reference that isn't an `externref` externalized in the table, a
  payload enum's too (§11), but not beside a number in one payload:

  ```ts
  enum E { A((str, u8)); B(u8); }
  f(a: arr<E>);              // `all-linear, str = gc`
  // "unsupported: `E`: the payload `(str,u8)` mixes GC and other values inside a linear `T[]`"
  ```

* **An enum that reaches itself through a function type**
  ([#306](https://github.com/wasm-bindgen/ts-gen/issues/306)).
  `gen::valid` gives a recursive alias no enum whose arm holds the alias.
  An enum that takes itself in a function type's parameter or result
  validates and has no layout, and behind an alias it has one or not by
  where the alias names the enum, so the alias isn't transparent (§3):

  ```ts
  enum E { F(fn(E)); N(u8); }
  f(x: E);                   // validates; "`E` contains itself: recursive enum layouts are unsupported"
  type Cb = fn(G);
  enum G { F(Cb); N(u8); }
  g(x: G);                   // has a layout, a back-edge of `Cb`; with `fn() -> G` it has none
  ```

* **A recursive alias's name, read back**
  ([#282](https://github.com/wasm-bindgen/ts-gen/issues/282)).
  `names-link` leaves out the `call`, `box` and `unbox` of a function
  type that holds a back-edge, the `box` and `unbox` of a host box of
  one, and the `resolve` of a future of one, and `spelling-reads-back`
  skips a type that names a recursive alias. A recursive alias is spelled
  from its reference and has one trampoline (§3), but the bridge reads an
  operation's name back and spells the alias's expansion:

  ```ts
  type Cb = fn(Cb);
  g(x: Cb);                  // the JSON: `tw:call:fn(Cb)`
  // the bridge: "it must export `tw:call:fn(fn(Cb))`"
  ```

* **A generic alias's argument that isn't a value**
  ([#312](https://github.com/wasm-bindgen/ts-gen/issues/312)).
  `gen::dts` gives a generic alias an argument with a value, no
  `undefined`, and not `any` or `unknown`. §9 has an empty apply to what's
  under it where a type argument is substituted:

  ```ts
  type G<X> = X;
  declare function f(): G<undefined> | undefined;        // `f(): unit?`, which doesn't validate
  declare function g(x: G<any> | null, n: number): void; // `x: Any!`; written out, `Any`
  declare function k(x: G<A | undefined>): void;         // `k(x: A?)`; written out, `k()` and `k(x: A)`
  interface I { p: G<A | undefined>; }                   // `set p(value: A?)`; written out, `A`
  ```

* **An overload's name, taken already**
  ([#313](https://github.com/wasm-bindgen/ts-gen/issues/313), [#314](https://github.com/wasm-bindgen/ts-gen/issues/314)).
  `gen::dts` ends a member's name in `x`, and names no alias of a
  function type in an overload's parameters, and gives an alias no
  parameter its body leaves out. Two members lower to one key:

  ```ts
  declare function f(a: "x"): void;         // `fX()`
  declare function fX(): void;              // "the key `fX()` is declared twice"
  type F = () => void;
  declare function g(a: F): void;
  declare function g(a: () => void): void;  // "the key `g(fn())` is declared twice"
  ```

* **An alias promoted to an interface**
  ([#316](https://github.com/wasm-bindgen/ts-gen/issues/316)).
  `gen::dts` gives an alias no body that is a utility type leaving a
  class, or a class whose argument is evaluated, and `siblings` writes no
  `_s` member for one. An alias is another name for its type (§3):

  ```ts
  type S = NonNullable<A>;
  declare function f(): S;                   // `interface S {}`, and `f(): S`; written out, `A`
  type P = Promise<D["b"]>;
  declare function g(): P;                   // `interface P {}`, and `g(): P throws`; written out, `future<A?>`
  ```

* **A type with no value, and one literal**
  ([#291](https://github.com/wasm-bindgen/ts-gen/issues/291), [#292](https://github.com/wasm-bindgen/ts-gen/issues/292)).
  `siblings` writes no `_s`, `_g` or nested member for `null`,
  `undefined`, `never`, or one string literal. Each reads by where it
  stands:

  ```ts
  declare class C {
    res(): null;                             // `Any!`
    res_e(): null[];                         // `arr<Any?>`
    a(): NonNullable<null | null>;           // `Any!`, for `never`
    lead(x: "a", n: number): void;           // `@js(args = ("a", n)) lead(n: f64)`
    lead_s(x: S, n: number): void;           // `type S = "a"`: the same constant
    b(x: NonNullable<"a" | null> | null): void;       // a constant per value: `bA()`, `bWithNull()`
    c(x: (NonNullable<"a" | null> | null)[]): void;   // `arr<str!>`
  }
  type S = Exclude<undefined, undefined>;
  declare function f(): Exclude<undefined, undefined>;  // `never`
  declare function g(): S;                              // `unit`
  ```

* **`@tw-nullish` out of reach**
  ([#293](https://github.com/wasm-bindgen/ts-gen/issues/293), [#315](https://github.com/wasm-bindgen/ts-gen/issues/315)).
  `siblings` writes no `nul` for a type with a `null` in a tuple, a
  function type, an indexed access, an alias or a utility type. §9 has
  the tag collapse a declaration's `null` into `undefined`:

  ```ts
  type S = A | null;
  declare class C {
    /** @tw-nullish */
    a(x: S, y: [A | null], z: (a: A | null) => void, w: D["a"][], v: (A | null)[]): void;
    // `a(x: A!, y: (A!,), z: fn(A!), w: arr<A!>, v: arr<A?>)`
    /** @tw-nullish */
    m(x: Exclude<"a" | "b" | null | undefined, null>, n: number): void;
    // `x: E`; without the tag, `E?`
  }
  ```

* **A binding the Rust generator skips**
  ([#295](https://github.com/wasm-bindgen/ts-gen/issues/295), [#296](https://github.com/wasm-bindgen/ts-gen/issues/296), [#297](https://github.com/wasm-bindgen/ts-gen/issues/297), [#298](https://github.com/wasm-bindgen/ts-gen/issues/298), [#299](https://github.com/wasm-bindgen/ts-gen/issues/299), [#300](https://github.com/wasm-bindgen/ts-gen/issues/300), [#320](https://github.com/wasm-bindgen/ts-gen/issues/320)): "no binding for an
  `undefined` argument; skipped". For Rust, `gen::dts` writes none of the
  shapes these issues list, in any position, and `rust-total` allows no
  skip that isn't in its `SKIPS`. The examples of the issues are bound
  now, and so is a member whose IR passes `undefined` itself, which
  `gen::dts` writes:

  ```ts
  declare function f(a: A, b: undefined, c: A): A;  // `f(a: &A, c: &A)`, which passes `undefined`
  declare function g(a?: undefined, b?: A): A;      // `g()` and `g_with_b(b: &A)`
  declare function h(a: null, b: A): A;             // `h(b: &A)`, which passes `null`
  ```

  With the gap closed `rust-total` finds no skip. What the steps still
  keep out is a union of literals inside another type, which
  `rust-siblings` fails on (`--close 295 rust-siblings --seed 240`):

  ```ts
  type T1 = "a" | "b";
  type S = T1;
  declare class Sib { later(): Promise<T1>; }  // a `Promise` of `JsString`, where `S` is `T1`
  ```

  And a parameter that is an index by a key of a map with a property
  that is a `T | null`, which no issue lists yet:

  ```ts
  interface D { a: A | null; d: string; }
  declare function set<K extends keyof D>(key: K, value: D[K]): void;
  // `value: D[K] = DKind!`: "no binding for a nullable parameter; skipped"
  ```

* **Literals an alias has too, written out**
  ([#321](https://github.com/wasm-bindgen/ts-gen/issues/321)).
  For Rust, `siblings` writes no `_s` member for a union of literals.
  With the alias declared the parameter is a method per literal, and
  without it an enum:

  ```ts
  type S = "a" | "b";
  declare class C { lead(x: "a" | "b", n: number): void; }
  // `lead_a(&self, n: f64)` and `lead_b(&self, n: f64)`; without `S`, `lead(this: &C, x: CX, n: f64)`
  ```

* **What `rust-total` doesn't look for**
  ([#318](https://github.com/wasm-bindgen/ts-gen/issues/318)).
  The members of the IR's `Record`, an interface Rust declares no type
  for:

  ```ts
  declare function f(): Record<string, A>;   // `Object<A>`, and the IR's `Record` has `at` and `setAt`
  ```

* **A whole interface, keyed by what is added**
  (no issue yet; `--close KeyedByAddition`).
  In a text `grown`, `gen::dts` has the added part key only the maps it
  declares itself, gives its generics' type parameter no bound, and
  indexes no dictionary by a literal in either part. An
  interface that nothing reached keys or indexes is whole (LOWERING.md,
  "Reach"), and the first declaration reached to do so makes it a `type
  interface`, which has properties and no member to call. Keyed by one
  that is added, the names of its constructor, its getters and its
  setters are gone, which `names-grow` holds of no addition. So are
  they where an alias indexes it, once a variable that is added names
  the alias:

  ```ts
  interface D { a: A | null; d: string; }
  // `interface D`, with `new(a: A!, d: str)`, `get a()`, `set a(value: A!)`, `get d()`, `set d(value: str)`
  declare function g<K extends keyof D>(key: K): void;
  // added: `type interface D`, with `get a()` and `get d()`

  type T = D["a"];
  // `interface D` still: nothing reached names `T`
  declare var v: T;
  // added: `type interface D`
  ```

* **A lib's generic, declared again by what is added**
  (no issue yet; `--close ReopenedByAddition`).
  In a text `grown`, `gen::dts` has the added part declare no generic of
  TypeScript's lib again: its shape that names one at a map writes the
  function alone, of a generic the first part declared or of the lib's.
  A `Promise`, a `Set` or a `Map` the input doesn't declare is the
  `future`, the set or the map of the IR (LOWERING.md, "Primitive and
  built-in types"), and one it declares, with one member more, is its
  own interface wherever it is named. Declared by what is added, each
  member of the first part that names it is typed again, which
  `names-grow` holds of no addition:

  ```ts
  declare function load(): Promise<A>;
  // `load(): future<A>`, in Rust `async fn load() -> Result<A, JsValue>`
  interface Promise<T> { cancel(): void; }
  // added: `load(): Promise<A> throws`, in Rust `fn load() -> Promise_<A>`
  ```

Two more steps of `src/gaps.rs` have no issue and no `Gap`, and nothing
closes them. `gen::dts` has no map extend a dictionary with a property
whose type holds a literal inside another type, and has no index read a
map two properties of which are one generic class at two arguments.
Neither lowers to an IR that validates, before the keyed shapes too:

```ts
interface I { p: ("a" | "b")[]; }
interface Km extends I { e: A; }
// "`@js(object)`: the property `p` is `arr<IP>`, which doesn't hold `p: arr<KmP>`"
interface H { p: Holder<A>; q: Holder<B>; }
declare function f<K extends keyof H>(key: K): H[K];
// `H[K] = Holder`: "`Holder` takes 1 type arguments, not 0"
```
