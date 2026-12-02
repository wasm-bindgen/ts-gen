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

## Adding an oracle

An oracle is a `fn(&mut Source) -> Result<(), Failure>` listed in `ORACLES`.
It calls `stage` with its input before the code under test, so a panic
reports it. A bug an oracle finds is fixed with a test beside the code it
was in, and the generator isn't narrowed around it.

## Gaps

Where an oracle found something that isn't fixed yet, the generator steps
around it, and the step is listed here with the input that shows it.
Fixing one means deleting its step.

* **A generic alias applied to itself.** `gen::valid` gives an alias
  reference no argument that names an alias. A reference in an argument
  reads as a back-edge of the alias it's an argument to (§3), so the key
  keeps the alias's name, and with a type parameter in it the validator
  rejects it:

  ```ts
  type Wrap<T> = Arr<T>;
  class C<T> {
    f(a: Wrap<Wrap<str>>);   // keyed `C#f(Arr<Wrap<str>>)`, not `C#f(Arr<Arr<str>>)`
    g(a: Wrap<Wrap<T>>);     // "`Wrap` recurses over a type parameter"
  }
  ```
