# AGENTS

Guidance for AI agents and human contributors working in `ts-gen`.

## What this project does

`ts-gen` is a TypeScript binding generator. It reads `.d.ts` files and
lowers them to a language-neutral IR; its Rust generator,
`ts-gen-wasm-bindgen`, takes that IR as its only input and emits Rust
source containing `#[wasm_bindgen] extern "C"` blocks. The output is meant to compile cleanly against `wasm-bindgen`
and let downstream Rust code interact with JS APIs that are described
purely by their TypeScript declarations.

## Project layout

```text
src/
├── lib.rs                     # public API (`parse_source`, re-exports)
├── main.rs                    # the `ts-gen` CLI: --lang / --ir / --json / --bridge; lowers,
│                              #   and for `--lang` hands the IR to the generator
├── generator.rs               # `--lang <L>`: find, install and run `ts-gen-<L>`
├── input.rs                   # input file resolution, parse + `--annotate`; a file's globals
├── parse/                     # .d.ts → IR
│   ├── annotate.rs            # `--annotate` side files: layer @tw-abi/@throws by name
│   ├── docs.rs                # JSDoc extraction (incl. @throws, @tw-abi)
│   ├── members.rs             # interface / class member converters
│   ├── merge.rs               # var + interface merging
│   ├── classify.rs            # interface classification (class-like vs dictionary)
│   ├── types.rs               # TS type → IR TypeRef
│   ├── eval.rs                # post-pass: keyof / mapped / utility type evaluation
│   ├── first_pass/            # two-phase population
│   │   ├── collect.rs         # phase 1: name registry
│   │   └── populate.rs        # phase 2: full IR
│   └── mod.rs                 # post-passes (merge_class_pairs, …)
└── lower/                     # parse model → the ts-gen IR

model/                         # the `ts-gen-model` crate: the parse model, with no parser;
└── src/                       # `ts-gen` re-exports it as `ts_gen::{ir, context, util, …}`
    ├── ir.rs                  # IR types (TypeRef, ClassDecl, …)
    ├── context.rs             # GlobalContext (scopes, registry, externals)
    ├── scope.rs               # scope / TypeId arena (`ts_gen::parse::scope`)
    ├── external_map.rs        # `--external Foo=::path::Bar` resolution
    └── util/                  # naming, diagnostics, dedup helpers

abi/                           # the `ts-gen-abi` crate: the IR, its text format and validator
└── std.tw                     # the JS standard library as a lib IR (`STD_IR`); `tests/std.rs`
                               #   makes it from `std/`, TypeScript's lib files and `annotate.d.ts`

wasm-bindgen/                  # the `ts-gen-wasm-bindgen` crate: IR → Rust source; depends on
├── src/                       #   `ts-gen-abi` and `ts-gen-model`, on no parser
│   ├── lib.rs                 # entry, `generate_from_ir(...)`
│   ├── main.rs                # the generator's CLI: an IR file and the Rust flags
│   ├── classes.rs             # extern blocks for class-like types
│   ├── functions.rs           # free function / variable bindings
│   ├── enums.rs               # string + numeric enums
│   ├── error_enum.rs          # `--error-enum`: @throws types → one enum
│   ├── signatures.rs          # parameter expansion + per-callable layer
│   ├── subtyping.rs           # builtin parents + `lub_types` (LUB)
│   ├── surface.rs             # output surface: the IR's roots (`--export`), closure
│   ├── type_params.rs         # erase method type params no argument infers
│   └── typemap.rs             # TypeRef → syn tokens, `to_return_type`, externals
└── tests/
    ├── snapshot.rs            # the snapshot harness: `ts-gen --lang` over the root `tests/`
    ├── cli.rs                 # the generator's binary on an IR file
    └── dependencies.rs        # `cargo tree`: no `ts-gen`, no `oxc` crate

tests/
├── fixtures/*.d.ts            # input declarations
├── snapshots/<name>/*.rs      # expected output per CLI configuration (default, mono)
└── cli.rs                     # the `ts-gen` binary, with stand-in generators

integration-tests/
├── tests/*.rs                 # hand-written integration tests
├── js/<lib-name>/             # backing JS packages for tests that run (file: deps)
└── build.rs                   # generates per-test bindings via the library API

fuzz/                          # ts-gen-fuzz: generators and oracles over the IR (fuzz/README.md)
├── src/gen/                   # IR generators, each reading a `Source` of bytes
├── src/oracle/                # one check per arrow of the IR's pipeline
├── js/runner.mjs              # the runtime oracle's JS half, run in Node
└── tests/smoke.rs             # every oracle over a fixed range of seeds
```

## Conventions

The single source of truth for "how does construct X translate?" is
[`CONVENTIONS.md`](CONVENTIONS.md). It catalogues every TypeScript →
Rust pattern we handle, ordered from simplest (primitives) to most
complex (subtyping LUB across unions).

**When to update `CONVENTIONS.md`:**

* Adding a new TS construct → add a numbered section.
* Changing an existing translation rule → update its section.
* Bug fix that changes user-visible output → update if the fix changes
  the documented behaviour, otherwise just add a snapshot test.

A PR that changes the codegen output without a corresponding
`CONVENTIONS.md` change is suspect — either the convention was missing
(add it) or the change is unintentional (revisit it).

## Code style

* Comments describe **nuance**, not the obvious. No `// ---` separators.
* Doc comments on public items use `///`; module-level docs use `//!`.
* Diagnostic-worthy oddities go through `DiagnosticCollector::warn`,
  not `println!`/`eprintln!`.
* Internal helpers are crate-private (`pub(crate)`) unless there's a
  reason to expose them to library consumers.

## Build / test recipes

The `justfile` is the single source for repeatable commands:

```sh
just test                # unit + snapshot tests
just test-overwrite      # bless snapshots after intentional output changes
just fuzz                # fuzz the IR (fuzz/README.md)
just test-integration    # wasm-bindgen integration tests (needs wasm32 target)
just clippy              # workspace clippy with -D warnings
just fmt                 # apply rustfmt
just fmt-check           # CI rustfmt --check
```

All recipes use `cargo +stable` because the upstream workspace pins an
older toolchain via `rust-toolchain.toml`. CI uses the same.

## Tests

Three layers:

1. **Unit tests** (`cargo test --lib -p ts-gen -p ts-gen-model -p ts-gen-wasm-bindgen`) —
   focused, white-box checks of
   internal helpers (parse logic, naming, subtyping LUB, signature
   expansion). New behaviour should ship with unit tests in the
   relevant module's `#[cfg(test)] mod tests`. The generator's that
   start from a `.d.ts` reach `ts-gen` as a dev-dependency; write a new
   one over an IR, as `ts_gen_abi::text::parse` reads it.
2. **Snapshot tests** (`cargo test -p ts-gen-wasm-bindgen --test snapshot`)
   — fixture-driven.
   Every fixture under `tests/fixtures/` is rendered by `ts-gen --lang
   wasm-bindgen`, the binary, under each CLI
   configuration in `wasm-bindgen/tests/snapshot.rs` (`default`, and `mono` for
   `--experimental-generic-mono --fallible`) into `tests/snapshots/<name>/`.
   A fixture's `//! @ts-gen` header holds flags of both sides: the harness
   passes `ts-gen` its own and the generator's after `--`.
   Re-bless
   with `just test-overwrite` (`BLESS=1 cargo test -p ts-gen-wasm-bindgen`). Snapshot
   diffs in PRs should match documented convention changes — silently
   diff-only PRs are a smell.
3. **Integration tests** (`integration-tests/`) — actual wasm-bindgen
   compilation + browser/V8 execution. Used for end-to-end ABI
   correctness. Lives in its own crate that only builds for `wasm32`.

## Pipeline

```text
.d.ts files
  └─> oxc_parser (AST)
        └─> Phase 1: collect type names into TypeRegistry
              └─> Phase 2: populate full IR (resolve refs, merge var+iface, …)
                    └─> Post-passes (merge_class_pairs, classify, resolve imports, enums, eval)
                          └─> Lowering (`src/lower/`): the ts-gen IR, against the std lib IR
                                │
                                │  ts-gen-<L> --input <ir.tw> --with <lib.tw>... <flags after -->
                                ▼
                          Codegen (CodegenContext, to_syn_type, emitters)
                                └─> syn::File → prettyplease → .rs
```

The two-phase parse is essential: phase 1 establishes name → kind
mappings so phase 2 can resolve forward references without re-walking
the AST.

The IR is the whole of what a generator is given. `ts-gen` owns the
flags that shape it (`--lib-name`, `--annotate`, `--attr`,
`--strict-nullable`, `--with`, …) and prints what the lowering warns of;
a generator's flags are its language's alone. A change that needs the
Rust generator to know something of the `.d.ts` states it in the IR.

## When in doubt

* **Are the conventions documented?** Check `CONVENTIONS.md` first; the
  pattern you're touching may already be specified there.
* **Is there a fixture?** Add one. A targeted `.d.ts` snippet in
  `tests/fixtures/` plus its rendered snapshot is the cheapest way to
  pin behaviour.
* **Does the change affect the rendered output?** Run
  `just test-overwrite` and review the snapshot diff carefully.
* **Is the change cross-cutting?** Likely belongs in `signatures.rs`
  (per-callable layer), `typemap.rs` (per-type), or `subtyping.rs`
  (lattice). If you're adding a new module, consider whether a helper
  in an existing one would do.
