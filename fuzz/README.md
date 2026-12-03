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
| `order-invariant` | declarations in another order have the same keys and signatures |
| `alias-transparent` | an IR with its aliases written out has the same keys and signatures |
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

`gen::data` writes a type whose values JS can make and compare (§10 to
§13), in an IR that echoes one through the language: an export `echo`
lends its argument to an import and returns it, and an export `make`
returns what an import gives. `lang` writes the module doing so, over
`bridge/tests/runtime.wat`, which counts its live allocations.
`js/runner.mjs` instantiates the bridge under each preset and one
generated profile, sends seeded values of the type, and compares what
comes back and what the language's import saw. A profile under which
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
  h(a: Opt<str??>);          // `str???`: validates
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

* **`Unit??`**
  ([#271](https://github.com/wasm-bindgen/ts-gen/issues/271)).
  `gen::valid` nests `?` on no `Unit`. A box `T??` is a box
  of the unboxed `T?` (§9), and `unit?` is invalid, so under
  `box-none = unit` it validates and has no layout:

  ```ts
  f(): Unit??;               // "`unit?` isn't a type"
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
