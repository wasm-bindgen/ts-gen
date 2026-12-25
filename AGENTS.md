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
├── ir.rs                      # the parse model: what a `.d.ts` reads as (TypeRef, ClassDecl, …)
├── context.rs                 # GlobalContext (scopes, registry)
├── parse/                     # .d.ts → the parse model
│   ├── annotate.rs            # `--annotate` side files: layer @tw-abi/@throws by name
│   ├── docs.rs                # JSDoc extraction (incl. @throws, @tw-abi)
│   ├── members.rs             # interface / class member converters
│   ├── merge.rs               # var + interface merging
│   ├── classify.rs            # interface classification (class-like vs dictionary)
│   ├── types.rs               # TS type → IR TypeRef
│   ├── scope.rs               # scope / TypeId arena
│   ├── builtins.rs            # the built-in global scope
│   ├── eval.rs                # post-pass: keyof / mapped / utility type evaluation
│   ├── first_pass/            # two-phase population
│   │   ├── collect.rs         # phase 1: name registry
│   │   └── populate.rs        # phase 2: full IR
│   └── mod.rs                 # post-passes (merge_class_pairs, …)
├── util/                      # naming, diagnostics, dedup helpers
└── lower/                     # parse model → the ts-gen IR

abi/                           # the `ts-gen-abi` crate: the IR, its text format and validator
├── src/reach.rs               # the walk from what exists at runtime: which interfaces are
│                              #   reached as a map alone, stated `type interface`
└── std.tw                     # the JS standard library as a lib IR (`STD_IR`); `tests/std.rs`
                               #   makes it from `std/`, TypeScript's lib files and `annotate.d.ts`

dom/                           # the web platform, as TypeScript writes WebIDL
├── typescript-<version>/      # TypeScript's `lib.dom.d.ts`, vendored
├── webref-<version>/          # the WebIDL it is generated from (`@webref/idl`), vendored
├── throws.txt                 # what of it throws, a path a line, vetted by hand: nothing else does
├── views.txt                  # what of it is lent a view of the caller's memory, a parameter a
│                              #   line, vetted by hand: nothing else is
├── dom.d.ts                   # the `//! @ts-gen` flags `dom.tw` is lowered under
└── dom.tw                     # `lib.dom.d.ts` lowered against std by `tests/dom.rs`, with the
                               #   WebIDL's widths, constructors, constants and `readonly`, the
                               #   throws of `throws.txt` and the views of `views.txt`:
                               #   the corpus check compiles its Rust, and the `webidl_*` tests run it

workers/                       # the Workers runtime, as `@cloudflare/workers-types` declares it
├── workers-types-<version>/   # its `index.d.ts`, vendored, with the patch applied
├── workers-types.patch        # what the vendored file corrects of upstream's
├── features.d.ts              # the feature of each API, a `--annotate` side file of `@tw-feature` tags
├── throws.d.ts                # what never throws, a side file of `@throws {never}` tags, each read
│                              #   from workerd's source: nothing else of it is a plain call
├── workers.d.ts               # the `//! @ts-gen` flags `workers.tw` is lowered under
├── workers.tw                 # `index.d.ts` lowered against std by `tests/workers.rs`, under the
                               #   features of `features.d.ts` and headed by
                               #   `--experimental-generic-mono`: the corpus check compiles its Rust,
                               #   as headed and gated on each feature, and `workers_types.rs` runs it
├── workers.rs                 # the Rust of `workers.tw` as headed, gated on its features: the
│                              #   generator's output on a real file, held by its snapshot test
└── workers.toml               # the `[features]` table of `workers.rs`

wasm-bindgen/                  # the `ts-gen-wasm-bindgen` crate: IR → Rust source, a transformer
├── src/                       #   over the IR's AST and scope analysis; depends on `ts-gen-abi` alone
│   ├── lib.rs                 # entry, `generate_from_ir(...)`; `Gen`, the state of one run
│   ├── main.rs                # the generator's CLI: an IR file and the Rust flags
│   ├── decls.rs               # the IR's declarations as Rust items, in the IR's order
│   ├── names.rs, scopes.rs    # where a declaration is emitted and what it is named
│   ├── naming.rs              # JS name → Rust name
│   ├── externals.rs           # `--external`, `js_sys` and `web_sys` paths
│   ├── types.rs               # an IR type as a Rust type, by position and configuration
│   ├── sequences.rs           # function, tuple, typed array and nullable types
│   ├── buffers.rs             # `buffer`: a handle in JS, bytes in Rust
│   ├── unions.rs              # unions: arm expansion, the enum of a read
│   ├── aliases.rs, enums.rs   # the item an alias or an enum declares
│   ├── generics.rs            # type parameters, `_typed` twins, mono bounds
│   ├── families.rs, keyed.rs  # associated types under mono; `K in keyof M` members
│   ├── callables.rs           # one IR member as its Rust bindings
│   ├── overloads.rs           # the variants of a callable and their `_with_` names
│   ├── calls.rs, wrappers.rs  # `@js` entries; a binding's import and its `pub fn` wrapper
│   ├── dictionaries.rs        # factories and builders from object constructors
│   ├── errors.rs              # what a binding fails with; `--error-enum`
│   └── gates.rs               # `--cargo-features`: a pass over the output that gates each item
│                              #   on what it names, and lets it name what is deprecated
└── tests/
    ├── snapshot.rs            # the generator's snapshots: `tests/fixtures/*.tw` → Rust
    ├── cli.rs                 # the generator's binary on an IR file
    └── dependencies.rs        # `cargo tree`: no `ts-gen`, no `oxc` crate

tests/
├── fixtures/<name>.d.ts       # input declarations, each with its `//! @ts-gen` flags
├── fixtures/<name>.tw         # the IR `ts-gen --lang wasm-bindgen` lowers each to, headed
│                              #   by the arguments it runs the generator with
├── snapshots/<name>/*.rs      # the Rust of each IR per generator configuration (default, mono)
├── lower/<name>.{d.ts,tw}     # declarations and the IR `ts-gen --ir` lowers each to, which
│                              #   the Kotlin and Zena generators' tests take
├── lower.rs                   # the producer's snapshots: `.d.ts` → `.tw`, in both directories
├── dom.rs                     # `dom/dom.tw`, from `lib.dom.d.ts`, the WebIDL, `dom/throws.txt`
│                              #   and `dom/views.txt`
├── workers.rs                 # `workers/workers.tw`, from workers-types' `index.d.ts`
├── common/                    # what the two share: a fixture's parse and its IR's text
└── cli.rs                     # the `ts-gen` binary, with stand-in generators

integration-tests/
├── tests/<name>.rs            # hand-written integration tests, each a module of `main.rs`,
│                              #   the one test binary
├── js/<lib-name>/             # backing JS packages for tests that run (file: deps)
├── ir/<name>.tw               # IR written by hand, for a test of what no `.d.ts` lowers to
└── build.rs                   # generates per-test bindings from `tests/fixtures/*.tw`

fuzz/                          # ts-gen-fuzz: generators and oracles over the IR (fuzz/README.md)
├── src/gen/                   # IR generators, each reading a `Source` of bytes
├── src/oracle/                # one check per arrow of the IR's pipeline
├── js/runner.mjs              # the runtime oracle's JS half, run in Node
└── tests/smoke.rs             # every oracle over a fixed range of seeds
```

## Conventions

"How does construct X translate?" has a single source of truth on each
side of the IR, which [`IR.md`](IR.md) specifies:

* [`LOWERING.md`](LOWERING.md), TypeScript → IR: every TypeScript
  construct the producer handles and the IR it lowers to. Every
  generator reads that IR, so a rule there holds for all of them.
* [`CONVENTIONS.md`](CONVENTIONS.md), IR → Rust: every pattern the Rust
  generator binds, ordered from simplest (primitives) to most complex
  (unions).

**When to update which:**

* Adding a new TS construct, or changing the IR one lowers to → add or
  update its `LOWERING.md` section, and the `CONVENTIONS.md` section of
  an IR form Rust didn't bind before.
* Changing how Rust binds an IR form → update its `CONVENTIONS.md`
  section.
* Bug fix that changes user-visible output → update if the fix changes
  the documented behaviour, otherwise just add a snapshot test.

A PR that changes the IR a `.d.ts` lowers to without a `LOWERING.md`
change, or the codegen output without a `CONVENTIONS.md` change, is
suspect — either the convention was missing (add it) or the change is
unintentional (revisit it).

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
just test-features       # gated bindings compile under each of their features (needs wasm32 target)
just test-corpus         # real declaration files generate Rust that compiles (needs wasm32 target)
just clippy              # workspace clippy with -D warnings
just fmt                 # apply rustfmt
just fmt-check           # CI rustfmt --check
```

All recipes use `cargo +stable` because the upstream workspace pins an
older toolchain via `rust-toolchain.toml`. CI uses the same.

## Tests

Four layers:

1. **Unit tests** (`cargo test --lib -p ts-gen -p ts-gen-wasm-bindgen`) —
   focused, white-box checks of
   internal helpers (parse logic, naming, union arms, signature
   expansion). New behaviour should ship with unit tests in the
   relevant module's `#[cfg(test)] mod tests`. The generator's start from
   IR text, as `ts_gen_abi::text::parse` reads it: it has no parser, in
   its tests either.
2. **Snapshot tests** — fixture-driven, and split at the IR, so a diff
   says which side changed.
   * The producer's (`cargo test -p ts-gen --test lower`): every
     `tests/fixtures/<name>.d.ts` is lowered as `ts-gen --lang
     wasm-bindgen` lowers it, under the `ts-gen` flags of its `//! @ts-gen`
     header, into `<name>.tw` beside it. The IR is headed by the
     arguments `ts-gen` runs the generator with (the header's other
     flags, an `--export` of a file as the globals it declares) and by
     the diagnostics of the parse and the lowering. `tests/lower/` holds
     the fixtures lowered as `ts-gen --ir` lowers them, the same way.
   * The dom's (`cargo test -p ts-gen --test dom`): `dom/dom.d.ts` is
     lowered as a fixture is, into `dom/dom.tw`, the whole of
     `lib.dom.d.ts`, whose Rust no snapshot holds. No side file is
     layered on it: what TypeScript doesn't write is stated on the parse,
     joined by name. The WebIDL of `dom/webref-<version>/` gives each
     `number` its width, on the alias a typedef is or on the member, and
     each constant the width its `const` states, on the class that has
     it. A constant TypeScript declares on instances alone, a mixin's or
     that of an interface with no interface object, is the static every
     other is, so no instance reads one. It drops the `new` of an
     interface it gives no constructor, and a signature of one that
     passes fewer arguments than any constructor it gives requires. It
     drops the setter of what it declares `readonly`, `[Replaceable]` or
     not: of a global, which TypeScript declares a `var`, of a
     namespace's attribute and of an interface's, but for the
     `[PutForwards]` one TypeScript types as what it writes to. What it
     declares an `interface` or an `interface mixin` is no dictionary,
     though TypeScript declares properties alone and no `var` of it, so
     it has no object factory: a `dictionary` keeps its own.
     `dom/throws.txt` lists what throws, vetted by hand: a method, a
     function or a constructor it doesn't name never throws, and one that
     returns a promise is left to reject it. A property's read and its
     write are listed apart, the write as `Interface.property=`. What a
     class has of an interface it implements throws as the interface's
     does. `dom/views.txt` lists the typed arrays, the buffers and the
     `ArrayBufferView`s a callee is lent as a view of the caller's
     memory, the last two as their bytes or as the elements the line
     states (`view u16 f32`), vetted by hand, as
     `Interface.method.parameter view` where it reads and `mut view`
     where it writes: the `{@slice view}` hint, stated on the parameter
     in each overload that has it, so the IR has the view beside the
     class (`destination: *mut u8[]`). Nothing else of the dom is a view.
     `Interface.method(a, b).parameter` names the one call that passes
     those parameters, which is then an overload of its own, where a
     later optional one makes the view unsound (`TextDecoder.decode`'s
     `options`). A `mut view` of a parameter typed by a type parameter
     whose bound is a buffer's view is one more overload on the IR, of
     the bytes, that returns nothing (`getRandomValues(@js(unshared)
     array: *mut u8[])`).
     A line is listed only where the specification has the callee read
     or write the bytes before it returns, keep no reference to them, run
     no code of the page while it holds them, and write inside the view.
     The IR
     is headed by counts of what was stated and of the WebIDL's sites
     left as they were, by why. A path of a list that names nothing
     fails the test, as does a write of what has no setter, and a view of
     a parameter that takes none in any overload.
   * The workers' (`cargo test -p ts-gen --test workers`):
     `workers/workers.d.ts` is lowered as a fixture is, into
     `workers/workers.tw`, the whole of `@cloudflare/workers-types`.
     Its header exports the globals of
     `index.d.ts` and each module it declares, under
     `--experimental-generic-mono`, which every binding of it is
     generated under. `workers/features.d.ts`
     is layered on it as any `--annotate` side file is, and states the
     feature of each API: a binding a Worker has by its configuration
     (`kv`, `r2`, `ai`) or a module it imports (`sockets`), named as the
     product is. What every Worker's global scope has is under none. The
     IR is headed by how many declarations each feature has, and by the
     names of those the file declares under none, so a declaration an
     upgrade adds shows there until it is given one.
     `workers/throws.d.ts` is layered the same way, and states what never
     throws: a method, a function or a constructor read from workerd's
     source, at the version the declarations are generated from, not to
     throw whatever it is given, in whatever state, in a request or out
     of one, at any compatibility date from 2025-01-01 with no flag set.
     One it doesn't name throws, so
     what an upgrade adds is a `Result` until it is read, and one it names
     that is gone fails the test. The IR is headed by how many signatures
     it states.
   * The generator's (`cargo test -p ts-gen-wasm-bindgen --test snapshot`):
     every `tests/fixtures/<name>.tw` is rendered by the
     `ts-gen-wasm-bindgen` binary under each configuration in
     `wasm-bindgen/tests/snapshot.rs` (`default`, and `mono` for
     `--experimental-generic-mono`) into
     `tests/snapshots/<name>/`. It reads no `.d.ts`.
     `workers/workers.tw` is rendered once, as it is headed and under
     `--cargo-features`, into `workers/workers.rs` and the
     `workers/workers.toml` of its features: the generator's output on
     the whole of a real declaration file, where a change to it is read.

   Re-bless with `just test-overwrite`, which blesses `dom/dom.tw`,
   `workers/workers.tw`, the IRs and then what is generated from them.
   A `.tw` diff is a
   producer change and an `.rs` diff without one a generator change;
   either should match a documented convention change — silently
   diff-only PRs are a smell.
3. **Integration tests** (`integration-tests/`) — actual wasm-bindgen
   compilation + browser/V8 execution. Used for end-to-end ABI
   correctness. Lives in its own crate that only builds for `wasm32`.
   Its bindings are generated from the fixtures' IR, and its test files
   are the modules of one binary, so a test's JS shares its globals with
   every other's. A test with no fixture of its name reads the IR of
   that name in `integration-tests/ir/`, written by hand: only for what
   no `.d.ts` lowers to, as nothing holds it to a declaration file.
   A `webidl_<construct>.rs` test runs what `lib.dom.d.ts` makes of a
   WebIDL construct, one file per file of wasm-bindgen's `webidl-tests`:
   its `//! @ts-gen --ir dom/dom.tw --export <root>...` header binds
   those declarations of `dom/dom.tw` and what they reach, with js-sys
   as the standard library and no `web_sys` type. Node backs them, or a
   class the test installs under the interface's name. A root that
   reaches `Node` reaches the whole DOM, so none does.
   `workers_types.rs` runs declarations of `workers/workers.tw` the same
   way, under the `--experimental-generic-mono` that heads it: what Node
   has of the Workers runtime, and a binding as an object of its methods.
   `just test-features` compiles the snapshots of the `features`
   fixture, whose bindings are gated on cargo features, with no feature,
   with each alone, with each two and with all of them, and those of
   `deprecated`, all with `-D warnings`: a gate missed on any item is a
   compile error under one of them, and a private item left with no
   caller a warning.
4. **Corpus check** (`just test-corpus`) — the whole pipeline on real
   declaration files: `@cloudflare/workers-types`, as
   `workers/workers.tw` under the `--experimental-generic-mono` that
   heads it and with it left out, and TypeScript's
   `lib.dom.d.ts`, as `dom/dom.tw`, generate Rust that
   `cargo check` accepts for
   `wasm32`, against the stable js-sys API and the unstable one. Nothing
   is snapshotted. A construct the fixtures lack that
   breaks here gets a fixture of its own.
   `just test-corpus workers_types_features` generates workers-types
   under `--cargo-features` and checks it with no feature, with each
   alone and with all of them, under `-D warnings`: an item gated on too
   little is an error with some feature alone. The table beside the
   bindings is the crate's features there, through
   `TS_GEN_CORPUS_FEATURES`.

The workers-types `workers/workers.tw` is lowered from,
`workers/workers-types-<version>/index.d.ts`, is upstream's file with
`workers/workers-types.patch` applied, which corrects a
declaration that doesn't hold at runtime: `R2Object`, declared a class,
is no global of workerd, so it is an interface. The corpus check fails
when the patch no longer applies, or when the file isn't what
`integration-tests/package.json` pins with it applied.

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
                          Codegen (`Gen`: `Symbols` + `Surface`, then one walk over `Decl`s)
                                └─> tokens → gates (`gates.rs`) → rustfmt → .rs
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

* **Are the conventions documented?** Check `LOWERING.md` (TypeScript →
  IR) and `CONVENTIONS.md` (IR → Rust) first; the pattern you're
  touching may already be specified there.
* **Is there a fixture?** Add one. A targeted `.d.ts` snippet in
  `tests/fixtures/` plus its IR and rendered snapshot is the cheapest
  way to pin behaviour.
* **Does the change affect the rendered output?** Run
  `just test-overwrite` and review the snapshot diff carefully.
* **Is the change cross-cutting?** Likely belongs in `callables.rs` or
  `overloads.rs` (per-callable layer), `types.rs` (per-type), or
  `unions.rs` (union arms). If you're adding a new module, consider whether a
  helper in an existing one would do.
