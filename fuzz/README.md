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
| `text-roundtrip` | a generated IR, and a generated type, print to text that parses back equal |
| `text-reparse` | edited text parses or is an error, and what parses prints to text that parses back equal |
| `validate-total` | validating any IR the grammar writes gives a verdict |
| `validate-accepts` | an IR built valid from the spec's rules validates |
| `validate-rejects` | a valid IR with one rule broken is rejected, for that rule |
| `layout-total` | a valid IR has a layout for every member and a JSON lowering, under any profile |
| `bridge-total` | a valid IR's bridge generates, or isn't supported yet; its module validates and its glue parses |
| `names-link` | a language module written from the lowered JSON alone links: the bridge takes each name it gives, with the type it gives |
| `order-invariant` | declarations in another order have the same keys and signatures |
| `alias-transparent` | an IR with its aliases written out has the same keys and signatures |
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
`tests/smoke.rs` lists the constructs it doesn't build yet.

`gen::mutate` is a list of edits that each break one rule, with the error
the rule earns. A type edit picks its site among every type nested in the
IR, so a rule is checked wherever a type can stand.

`gen::profile` writes a profile (§12): a preset, or one with any of its
settings moved. What a profile doesn't carry isn't a failure: a linear
carrier without a memory, and under `results = single` a second result
that isn't a number or an `externref`, or a table of the language's.

`lang` writes the bridge generator's third input, a language module, from
the IR's layouts. It passes values through: each import is re-exported as
`call:<key>`, and each export forwards to `("test:impl", key)`. It exports
what the bridge asks for by name too, a callback's trampoline and a
handle's drop.

`oracle::names` writes that module from the lowered JSON instead, as a
generator of another language would, and from nothing else: an import
for each `{"module", "name"}` the JSON has, typed by the `params` and
`results` beside it, and an export for each member, trampoline and drop
the JSON says the language provides. Where the JSON names an operation
and gives it no type (a host box, a future, an error's tag), the module
imports it with the type the bridge's error reports, so only its name is
checked. Half its cases are `gen::valid`'s, and half are of the shapes
whose names carry an empty: a function type, a future, a box and an
array under each of `?`, `!` and `?!`, from JS and from the language,
with a result that ends in one, and aliases of these.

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
other's test passes (§8), so a value has one arm. `lang` writes the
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

## Adding an oracle

An oracle is a `fn(&mut Source) -> Result<(), Failure>` listed in `ORACLES`.
It calls `stage` with its input before the code under test, so a panic
reports it. A bug an oracle finds is fixed with a test beside the code it
was in, and the generator isn't narrowed around it.

## Gaps

Where an oracle found something that isn't fixed yet, the generator steps
around it, and the step is listed here with the input that shows it.
Fixing one means deleting its step.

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
  `gen::valid` writes no `Unit?!`. A box `T?!` is a box
  of the unboxed `T?` (§9), and `unit?` is invalid, so under
  `box-none = unit` it validates and has no layout:

  ```ts
  f(): Unit?!;               // "`unit?` isn't a type"
  ```

* **A table under `results = single`**
  ([#272](https://github.com/wasm-bindgen/ts-gen/issues/272)).
  The bridge defines `tw:table` for
  its spill and the language must not export one, but a conversion that
  keeps references in the table asks the language to export it. The
  oracles take that request as the profile's limit:

  ```ts
  f(a: arr<Any>);            // `all-linear, results = single`: "it must export `tw:table`"
  ```

* **A function the language gives a box, a future or an enum.**
  `names-link` leaves out the `box` of a host box holding a function
  type, the `resolve` of a future of one, and the `box` of an enum with
  one in a payload. The JSON lays a box's inner type, a future's value
  and an enum out as JS gives them, so it has the function JS provides,
  called through `tw:call`, beside an operation that takes the
  language's, and names no trampoline for it. An enum's `box` is typed
  from that layout too:

  ```ts
  f(p: Arr<fn()>);           // importing ("tw:box", "arr<fn()>"): "it must export `tw:call:fn()`"
  g(): future<fn()>;         // importing ("tw:future", "resolve<fn()>"): the same
  enum E { A(fn()); }        // ("tw:box", "E") is `(i32, externref)`; "the layout is (i32, i32)"
  ```

* **An operation named with a type parameter.**
  `names-link` leaves out a `call`, `box` or `unbox` whose layout holds
  an erased type parameter. The JSON names it with the type as it's
  written, where a future's operations are named on its erasure, and
  the bridge reads the name with no type parameter in scope:

  ```ts
  class C<T> {
    get a(): Arr<T>;         // ("tw:box", "arr<T>"): "`T` names nothing declared"
    get b(): fn(T);          // ("tw:call", "fn(T)")
    m(f: fn(T));             // ("tw:box", "fn(T)"), ("tw:unbox", "fn(T)")
  }
  ```

* **A future of a function over a type parameter.**
  `names-link` leaves out the `resolve` of a future whose value holds a
  function type and a type parameter. `resolve` is named on the erasure
  and so asks for the erasure's trampoline, where the JSON's trampoline
  keeps the type parameter:

  ```ts
  class C<T> {
    m(p: future<fn(T)>);     // `tw:call:fn(T)` beside "resolve<fn(Any)>": "it must export `tw:call:fn(Any)`"
  }
  ```

* **`throws` after an alias of a function type.**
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

* **An `i64` arm takes a number.**
  `gen::data` writes no number arm beside an `i64` or `u64` arm, and the
  runner sends such an enum's `@fallback` no number. A `union`'s
  validation tells an `i64` arm from a number arm (§7), as a `bigint`,
  but the bridge's test of one passes a number too, so an `i64` arm
  declared first takes the number another arm is for, under every
  profile:

  ```ts
  enum E { Big(i64); Num(u16); }
  export f(x: E): E;         // `f(1)` is `1n`; with `Num` first, `1`
  enum F { Big(u64); Num(F32); }
  export g(x: F): F;         // `g(1.5)`: "expected u64, got the number 1.5"
  ```

* **A host array is converted one level deep.**
  The runner puts its wrong value no deeper than a host array's own
  element. Under `array = host` an element that is an array or a tuple
  is tested as one and passed on: what it holds isn't validated (§10),
  and it's the caller's own array, not a fresh copy (§11):

  ```ts
  export f(x: arr<(u8, str)>): arr<(u8, str)>;
  // `all-host`: `f([[300, 5]])` is `[[300, 5]]`, around its argument's own tuple
  // `all-linear`: "expected u8, got the number 300"
  export g(x: arr<arr<str!>>): arr<arr<str!>>;
  // `all-host`: `g([[undefined]])` is `[[undefined]]`
  ```
