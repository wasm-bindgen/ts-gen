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
`just fuzz <oracle> --seed <n>` replays it. `just test` runs every oracle
over a fixed range of seeds (`FUZZ_SEEDS` widens it), and CI fuzzes each
change for four minutes.

| oracle | checks |
|---|---|
| `lower-total` | a `.d.ts` lowers, by default and with `--strict-nullable`, to an IR that validates, names every declaration, and prints to text that parses back equal |
| `lower-siblings` | one TypeScript type lowers alike in the positions IR.md §9 and CONVENTIONS.md read alike: through an alias, with each empty, as a setter, nested, under `NonNullable` and `@tw-nullish`; and a member returning a `Promise` rejects and throws as its `@throws` and `@tw-rejects` say (§16), written on it or in an `--annotate` side file |
| `rust-total` | a `.d.ts` generates Rust, by default and with `--experimental-generic-mono --fallible`, that parses, skips nothing but for a listed reason, and has an import for every member of the IR |
| `rust-siblings` | a member has the same Rust types written out and through an alias, and the alias is declared as its type is as an argument; a member binds under `@tw-rejects` as under the `@throws` of the same types |
| `text-roundtrip` | a generated IR, and a generated type, print to text that parses back equal |
| `text-reparse` | edited text parses or is an error, and what parses prints to text that parses back equal |
| `validate-total` | validating any IR the grammar writes gives a verdict |
| `validate-accepts` | an IR built valid from the spec's rules validates |
| `validate-rejects` | a valid IR with one rule broken is rejected, for that rule |
| `layout-total` | a valid IR has a layout for every member, and for the variant each arm of a `union` parameter derives, and a JSON lowering, under any profile |
| `bridge-total` | a valid IR's bridge generates, or refuses it for a listed gap; its module validates and its glue parses |
| `names-link` | a language module written from the lowered JSON alone links: the bridge takes each name it gives, with the type it gives |
| `order-invariant` | declarations in another order have the same keys and signatures |
| `alias-transparent` | an IR with its aliases written out has the same keys and signatures |
| `lib-scoped` | a lib's members have the same keys and signatures under an IR that declares the lib's names |
| `mono-refines` | a mono variant has the signature of its member written out with its type arguments (§9), refines the erased one, and is the one the bridge takes |
| `spelling-reads-back` | a type's canonical spelling parses, to a type spelled the same |
| `runtime-echo` | a value sent through the language comes back as it went, under every profile, and leaves no allocation |

## How a case is made

Every decision a generator takes is read from a `Source` of bytes, so a
case is a function of its bytes: a seed expands to them, and the reducer
shrinks a failure by dropping and zeroing them. An exhausted source answers
0, and each generator puts its smallest alternative first.

`gen::syntax` writes the text format's whole language (§21): every IR the
grammar spells, valid or not. Its module docs list the model values the
text has no spelling for.

`gen::valid` writes valid IRs (§2 to §17), from the spec's rules and not
from the validator's code: it declares every name first, then fills each
declaration with types that only refer to what its position allows.
A type parameter may take a declaration's name, which a path of one
segment then names (§4). A carrier enum stands as a payload, an element
and the parameter that tells two overloads apart (§7). An import's
parameter takes a payload enum whole, or expanded as `union` where each
arm derives a variant key of its own, whether or not the bridge can tell
the arms apart (§7, §8). An alias's body is
any type, a function type, a future and a nullable one too, and a
function alias may name itself (§3). A member may be keyed by a map's
property (§13), and a template may read a property through a parameter
(§7). Module specifiers and property names are of what the text quotes
and the protocol's names nest: commas, brackets, quotes and spaces. It
writes one IR and no lib (§5), since each oracle validates, lays out and
bridges one IR alone, but for `lib-scoped`: that one reads the IR as a
lib, under an IR that is `with` it and declares another type at each of
its types' paths. `tests/smoke.rs` lists the constructs it doesn't
build yet, and holds its IRs to every kind of layout in each position,
and to each way a parameter takes a payload enum.

`gen::mutate` is a list of edits that each break one rule, with the error
the rule earns. A type edit picks its site among every type nested in the
IR, so a rule is checked wherever a type can stand.

`gen::profile` writes a profile (§12): a preset, or one with any of its
settings moved, and with up to three of the protocol's names renamed
(`rename.*`, §19). What a profile doesn't carry isn't a failure: a linear
carrier without a memory, and under `results = single` a second result
that isn't a number or an `externref`, or a table of the language's.

`lang` writes the bridge generator's third input, a language module, from
the IR's layouts. It passes values through: each import is re-exported as
`call:<key>`, the variants its `union` and `buffer` parameters derive
(§7) beside it, and each export forwards to `("test:impl", key)`. It exports
what the bridge asks for by name too, a callback's trampoline and a
handle's drop. Each protocol name is the profile's. For half of
`bridge-total`'s cases it takes the mono variants of a keyed member too
(§13), one for each property of its map: an import beside the erased
one, and an export in its place.

`oracle::names` writes that module from the lowered JSON instead, as a
generator of another language would, and from nothing else: an import
for each `{"module", "name"}` the JSON has, typed by the `params` and
`results` beside it, and an export for each member, trampoline and drop
the JSON says the language provides. Each name is the JSON's as it
gives it, under a profile that renames its group or its export too
(§12). Where the JSON names an operation
and gives it no type (a host box, a future, an error's tag), the module
imports it with the type the bridge's error reports, so only its name is
checked. The JSON says which parameters are `union` and names no
variant of one (§7), so a member is imported whole. Half its cases are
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
returns what an import gives. A payload enum's arms each take what no
other's test passes (§8), so a value has one arm, and the import takes
the enum whole: no parameter is `union`. A carrier enum is a
value, and a payload, as its number. The type is echoed as it is, behind
an alias `type A = T`, behind a generic one `type G<X> = X`, or under an
empty of the alias, which composes with the alias's own (§9). `lang`
writes the
module doing so, over
`bridge/tests/runtime.wat`, which counts its live allocations.
`js/runner.mjs` instantiates the bridge under each preset and one
generated profile, sends seeded values of the type, and compares what
comes back and what the language's import saw with what the type says
of each: an empty comes back as the one its type writes (§9), and a box
or a host array as it was (§12, §13). It then sends a value that isn't
of the type, an `undefined` where a `T!` holds none, which is a
`TypeError` where it's validated and the absence where it's trusted
(§10). A profile under which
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
A function, a method, a property, an accessor, a variable and a
constructor has a doc comment at times: `@tw-nullish`, or `@throws`,
`@tw-rejects` or both, each of `never`, `TypeError`, `Error`, an error
class the text declares, a class that isn't an error, a name nothing
declares, a union, a `{@link}`, several lines, and a line that names no
type. One method or function in four returns a `Promise` of its result,
so the tags are over a result that is a `Promise` and one that isn't. A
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
`Promise<T>`, is written under each row of CONVENTIONS.md's table of
`@throws` and `@tw-rejects`, for two error types `E` and `X`, written out
and through `type SP = Promise<T>`, and in each form a tag takes: a
union, `never | E`, two lines, and a line that names no type.
`@tw-rejects` is written where it's ignored too: on a property, and on a
method that returns `T` or nothing. `sided` gives the text again
without these tags, or without the `@throws` or the `@tw-rejects` of
them, and the side file that has what it's without: `Sib` with only the
members that had one. The oracles state each relation
from the spec's words and compare what the producer, or the Rust
generator, made of the two members; a type is compared as its shape, so
an enum or a dictionary the producer names for where it's written is the
same in both. A text is for one stage (`For`), and steps around that
stage's gaps alone. `rust-total` reads the generator's warnings, and allows a
skip only by the messages in its `SKIPS`.
`FUZZ_DUMP=<dir>` keeps each text, to check with `tsc`.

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

```sh
just fuzz --close 304 validate-accepts      # fails while #304 isn't fixed
just fuzz --close 304,305 --secs 60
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
  and no literal type inside an array's element. `arr<unit>` is invalid
  (§3), but a tuple of units and a literal type in an enum's payload
  validate, and `array = gc` has no element type for them:

  ```ts
  f(): arr<(unit,)>;         // validates; "a `unit` element", in its layout
  enum E { A(arr<"key">); B(str); }
  g(a: E);
  ```

* **A literal type behind an alias**
  ([#270](https://github.com/wasm-bindgen/ts-gen/issues/270)).
  `gen::valid` writes no literal type
  in an alias's body. An erasing reading has a literal type as its base
  type (§13), but not through an alias, so a member's wire depends on how
  its type is written:

  ```ts
  type A = (false, u8);
  f(a: A);                   // `(i32)`: the literal has no wire value
  g(a: (false, u8));         // `(i32, i32)`, for the same spelling
  ```

* **`Unit?!`**
  ([#271](https://github.com/wasm-bindgen/ts-gen/issues/271)).
  `gen::valid` writes no `Unit?!`, and gives a `union` parameter no enum
  an arm of which derives one. A box `T?!` is a box
  of the unboxed `T?` (§9), and `unit?` is invalid, so under
  `box-none = unit` it validates and has no layout:

  ```ts
  f(): Unit?!;               // "`unit?` isn't a type"
  enum E { None(Unit); Text(str); }
  g(x: union E?!);           // `g(Unit?!)`: "`unit` takes no empty"
  ```

* **A `unit` arm's variant under an empty**
  ([#356](https://github.com/wasm-bindgen/ts-gen/issues/356)).
  `gen::valid` gives a `union` parameter with a `?` or a `!` no enum with
  a `unit` arm. An arm derives the variant that takes its payload type in
  place of the enum, keeping the parameter's `?`s, and each such key is a
  valid import (§7), but `unit` takes no empty (§3), so the parameter
  validates and its variant has no layout:

  ```ts
  enum E { None(unit); Text(str); }
  f(x: union E?);            // validates; `f(unit?)`: "`unit` takes no empty", in its layout
  g(x: union E);             // `g(unit)` has one
  ```

* **`throws` after an alias of a function type**
  ([#278](https://github.com/wasm-bindgen/ts-gen/issues/278)).
  `names-link`'s shapes put no `throws` on a function type whose result
  is an alias. A result that is a function type is spelled in
  parentheses before `throws`, which would read as its own otherwise,
  but not one behind an alias, so the key isn't the written-out one, and
  reads back as another type. The bridge reads a `tw:box`'s name back,
  and asks for a trampoline the JSON doesn't name:

  ```ts
  type A = fn();
  f(p: fn() -> A throws);    // keyed `f(fn()->fn() throws err)`: `tw:call:fn()->fn() throws err`
  g(p: fn() -> (fn()) throws); // keyed `g(fn()->(fn()) throws err)`
  // the bridge, of `f`: "it must export `tw:call:fn()->fn()->unit throws err`"
  ```

* **An `i64` arm takes a number**
  ([#280](https://github.com/wasm-bindgen/ts-gen/issues/280)).
  `gen::data` writes no number arm beside an `i64` or `u64` arm, and the
  runner sends such an enum's `@fallback` no number. An `i64` arm's test
  is its `typeof`, a `bigint`, and a number arm's another (§8), but the
  bridge's test of one passes a number too, so an `i64` arm declared
  first takes the number another arm is for, under every profile:

  ```ts
  enum E { Big(i64); Num(u16); }
  export f(x: E): E;         // `f(1)` is `1n`; with `Num` first, `1`
  enum F { Big(u64); Num(F32); }
  export g(x: F): F;         // `g(1.5)`: "expected u64, got the number 1.5"
  ```

* **A future's `get` over a quoted name**
  ([#284](https://github.com/wasm-bindgen/ts-gen/issues/284)).
  `names-link` leaves out the `get` of a future whose name quotes a
  module specifier with a comma or a bracket in it. The bridge splits
  `get<T,E>` at its commas and brackets, a quoted string's too:

  ```ts
  module "a,b" { enum E1 { @fallback Other(Str); } }
  f(): future<never, "a,b".E1>;  // ("tw:future", "get<never,\"a,b\".E1>"): "unterminated string"
  ```

* **A mono key over a quoted name**
  ([#284](https://github.com/wasm-bindgen/ts-gen/issues/284)).
  `lang` takes no mono variant at a key whose name has a bracket that
  doesn't pair, and an export with such a key is taken erased. The bridge
  splits a mono key into its member's and its type arguments by counting
  brackets, a quoted name's too:

  ```ts
  interface Sizes { get "a>b"(): str; }
  f<K in keyof Sizes>(key: K): Sizes[K];
  // importing ("tw:js/global", "f<\"a>b\">(K)"): "no IR member or protocol operation has this name"
  ```

* **A carrier enum's test**
  ([#286](https://github.com/wasm-bindgen/ts-gen/issues/286)).
  `gen::data` writes no carrier enum where the bridge tests one: alone in
  an arm's payload, or as an array's element. A carrier enum is an open
  set of its carrier's numbers (§8), but its test passes no value:

  ```ts
  enum F: u8 { R = 1; W = 2; }
  enum E { A(F); }
  export f(x: E): E;         // `f(1)`: "expected E, got the number 1"
  export g(x: arr<F>): arr<F>;
  // `all-host`: `g([255])`: "expected F, got the number 255"
  ```

* **A literal type tested from JS**
  ([#287](https://github.com/wasm-bindgen/ts-gen/issues/287)).
  `bridge-total` and `names-link` take the refusal. A literal type's
  value is checked with `===` (§13), but the bridge has no test of one
  as an arm's payload, or as the key of an exported mono variant:

  ```ts
  enum E { A("x"); B(u8); }
  f(): E;                    // "unsupported: an arm test for `"x"`"
  interface Sizes { get small(): u8; }
  export read<K in keyof Sizes>(key: K): Sizes[K];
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

* **A default from the root, under a type parameter of its name**
  ([#304](https://github.com/wasm-bindgen/ts-gen/issues/304)).
  `gen::valid` gives a type parameter no default that names, from the
  root, a declaration a type parameter of the list is named like. `.Body`
  is the declaration whatever is in scope (§4), but the validator reads
  it as the parameter:

  ```ts
  interface Body {}
  class Queue<Body = .Body> {}
  // "`Body`'s default names `Body`, which isn't declared before it"
  ```

* **A member's type parameter named like its class**
  ([#305](https://github.com/wasm-bindgen/ts-gen/issues/305)).
  `gen::valid` names no type parameter of a member like the class the
  member is in. It validates, and the layout looks its owner up by a path
  of one segment, which names the parameter (§4):

  ```ts
  class Queue {
    each<Queue>(x: u8);      // "can't resolve the owner of Queue#each(u8)", in its layout
  }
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

* **A member that validates, with no key**
  ([#357](https://github.com/wasm-bindgen/ts-gen/issues/357), [#358](https://github.com/wasm-bindgen/ts-gen/issues/358)).
  `validate-rejects` breaks a `union` parameter's rule only on a member
  that has a key. A module's function renamed apart is exported by its
  JS name, and a declaration its block doesn't export has no static
  (§5), but the function has no key, and an enum's static validates and
  has none. Neither is an import, so neither is held to the rules read
  off the keys:

  ```ts
  enum P { A(str); B(str); }
  module "m" {
    @js(name = "g") f(x: union P);   // validates, with no key
    enum Shade { @js("dark") Dark; static mix(x: union P); }  // validates, with no key
    export { g };
  }
  h(x: union P);             // "`P`'s arms `A` and `B` both derive `str`"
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
  declare function f(a: undefined): void;   // `f()` and `f2()`
  declare function f2(): void;              // "the key `f2()` is declared twice"
  type F = () => void;
  declare function g(a: F): void;
  declare function g(a: () => void): void;  // "the key `g(fn())` is declared twice"
  ```

* **An alias under `NonNullable` and `Exclude`**
  ([#291](https://github.com/wasm-bindgen/ts-gen/issues/291)).
  `gen::dts` names no alias in a utility type's argument, and `siblings`
  writes no `nn` over an alias with an empty:

  ```ts
  type S = A | null;
  declare function f(): NonNullable<S>;         // `A!`
  declare function g(): NonNullable<A | null>;  // `A`
  ```

* **An alias promoted to an interface**
  ([#316](https://github.com/wasm-bindgen/ts-gen/issues/316), [#317](https://github.com/wasm-bindgen/ts-gen/issues/317)).
  `gen::dts` gives an alias no body that is a utility type leaving a
  class, a class whose argument is evaluated, or a utility type over a
  `Partial`, and `siblings` writes no `_s` member for one. An alias is
  another name for its type (§3):

  ```ts
  type S = NonNullable<A>;
  declare function f(): S;                   // `interface S {}`, and `f(): S`; written out, `A`
  type P = Promise<D["b"]>;
  declare function g(): P;                   // `interface P {}`, and `g(): P throws`; written out, `future<A?>`
  type T = NonNullable<Partial<D>[]>;
  declare function h(): T;                   // `interface "" { … }`, and `h(): arr<."">`
  ```

  The last validates, and `lower-total` checks for it by name.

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
    lead_s(x: S, n: number): void;           // `type S = "a"`: `lead_s(x: S, n: f64)`, an enum of one arm
    b(x: NonNullable<"a" | null> | null): void;       // an enum of one arm, `!`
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
  ([#295](https://github.com/wasm-bindgen/ts-gen/issues/295), [#296](https://github.com/wasm-bindgen/ts-gen/issues/296), [#297](https://github.com/wasm-bindgen/ts-gen/issues/297), [#298](https://github.com/wasm-bindgen/ts-gen/issues/298), [#299](https://github.com/wasm-bindgen/ts-gen/issues/299), [#300](https://github.com/wasm-bindgen/ts-gen/issues/300), [#320](https://github.com/wasm-bindgen/ts-gen/issues/320)): "the IR doesn't state the
  parse's reading; skipped". For Rust, `gen::dts` writes none of these in
  any position, each of which skips the member below, and `rust-total`
  allows no skip that isn't in its `SKIPS`:

  ```ts
  type TN = A | null | undefined;   type TU = A | undefined;   type TL = "a" | "b" | null;
  type TF<X> = (...rest: A[]) => X; type TG = TF<A>;           type TT<X> = [X];
  type TA = A;                      type TS = "c" | "d";
  declare class C<T> {
    a(): TN;                                     // an alias with both empties, at any depth
    b: TU;                                       // its setter: an alias with `undefined`
    c(x: TL[]): void;                            // an alias of literals with an empty, nested
    d(x: any | undefined): void;                 // an empty beside `any`, `unknown`, `never`
    e(): "a"[];                                  // one literal, nested; `null`, `undefined` alone
    f(cb: (a?: A | null) => void): void;         // a function type's optional parameter
    h(): [(a: A | null) => A];                   // a function type in a tuple
    i(): [unknown, TA, A];                       // `any` or `unknown` beside an alias in a tuple
    k(a: A | null | undefined, ...rest: A[]): void;  // a rest after both empties
    l(x: TG): void;                              // an alias of a generic alias's function type
    m(): TT<(a: A) => A>;                        // a generic alias's argument: a function type,
    n(): TT<Promise<unknown>>;                   // `unknown`, or an empty
    o(): Promise<(...rest: Partial<D>[]) => A>;  // a utility type in a nested function type
    p(a: [T | null] | undefined, b: "a" | "b"): void;  // literals beside the class's parameter
  }
  interface I { g?(a: TA, b?: A): void; }        // an optional method's optional parameter
  declare namespace N {
    class H<T> {}
    function q(): N.H<A | null>;                 // a namespace's own class, by its qualified name
  }
  declare function s(): "c" | "d";               // literals an alias has too, or a property an index reads
  // overloads that differ by an empty, a rest, a literal union, or `object` and a `Record`:
  declare function t(a: A, b: A): A;             declare function t(a?: A, b?: A): A;
  declare function u(...rest: A[]): A;           declare function u(...rest: string[]): A;
  declare function v(a: "a" | "b"): A;           declare function v(a: string): A;
  declare function w(a: Record<string, any>): A; declare function w(a: object): A;
  // and, with `--experimental-generic-mono --fallible` alone:
  declare function y(): () => Map<string, "a" | "b">;
  ```

* **A setter the Rust generator skips**
  ([#353](https://github.com/wasm-bindgen/ts-gen/issues/353)):
  "the IR doesn't state the parse's reading; skipped". For Rust,
  `gen::dts` gives a property that has a setter no type with both
  empties over a tuple that holds a type with both. A setter takes its
  property's type less `undefined` (CONVENTIONS.md, Writes):

  ```ts
  declare class C {
    p: [A | null | undefined] | null | undefined;    // `set p(value: (A?,)!)`, skipped
    q: [A | null] | null | undefined;                // `set_q(&ArrayTuple<(JsNullable<A>)>)`, `set_q_with_null()`
    r: (A | null | undefined)[] | null | undefined;  // `set_r(&[JsOption<A>])`, `set_r_with_null()`
  }
  ```

* **An alias the Rust generator declares from the parse**
  ([#301](https://github.com/wasm-bindgen/ts-gen/issues/301)).
  For Rust, `siblings` writes no `_s` member and no `later` for a type
  with both empties, and `gen::dts` gives a function type no optional
  parameter. The alias isn't the type its members have:

  ```ts
  type S = A | null | undefined;        // `pub type S = JsNullable<A>;`
  declare function f(): Promise<A | null | undefined>;   // `Promise<JsOption<A>>`
  type CB = (a?: A) => void;            // `pub type CB = Function<fn(A) -> Undefined>;`
  declare function g(x: CB): void;      // `&Function<fn(A) -> Undefined>`
  declare function h(x: (a?: A) => void): void;          // `&Function<fn(JsOption<A>) -> Undefined>`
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
  A variable's setter, and the members of the IR's `Record`, an
  interface Rust declares no type for:

  ```ts
  declare let v: string;                     // a `static`, and the IR has `set v`
  declare function f(): Record<string, A>;   // `Object<A>`, and the IR's `Record` has `at` and `setAt`
  ```
