# ts-gen

Generate bindings from TypeScript `.d.ts` declaration files: Rust for
[`wasm-bindgen`](https://github.com/wasm-bindgen/wasm-bindgen), and, through
the ts-gen IR and the `tw` bridge, Kotlin/Wasm and Zena.

## Overview

`ts-gen` reads TypeScript `.d.ts` files and lowers them to the **ts-gen
IR**, a language-neutral description of a JS API that any Wasm language can
bind against. By default it runs a language generator on that IR:
`ts-gen-wasm-bindgen`, which writes Rust source with `#[wasm_bindgen]`
extern blocks ([Rust](#rust-wasm-bindgen)). It also writes the IR itself,
and the later stages built on it.

```text
.d.ts -ts-gen-> IR -ts-gen-wasm-bindgen-> Rust (#[wasm_bindgen])
.d.ts -ts-gen --ir-----> app.tw
app.tw -ts-gen --json--> JSON -> Kotlin / Zena bindings -> app.wasm
app.tw + app.wasm -ts-gen --bridge-> bridge.js + bridge.wasm
```

## CLI

```text
ts-gen --input <x.d.ts...|dir|app.tw> [--output <out>] [emit] [options] [-- <generator flags>]
```

The input is `.d.ts` files and directories, or one IR file (`.tw`). One
flag picks what a run emits:

| emit | output | `--output` |
|---|---|---|
| `--lang <L>` (default, `wasm-bindgen`) | bindings, by running the generator `ts-gen-<L>` on the IR | passed to the generator |
| `--ir` | the IR; a `.tw` input is validated and printed again | a file, or stdout |
| `--json` | the IR lowered to JSON under `--profile` | a file, or stdout |
| `--bridge <language.wasm>` | `bridge.js` and `bridge.wasm` under `--profile` | a directory |

`.d.ts` input is lowered on the way, so `ts-gen --input worker.d.ts
--bridge worker.wasm -o out` needs no `.tw` in between. `ts-gen --help`
describes every option.

A language generator is its own binary, and its input is the IR alone.
`ts-gen` reads and lowers the `.d.ts`, prints what the lowering warns of as
`--ir` does, and runs the generator with the arguments after `--`:

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- --errors-as-error
# ts-gen-wasm-bindgen --input <input.tw> --with <std.tw> --output src/bindings.rs --errors-as-error
```

The generator is run as `ts-gen-<L> --input <ir.tw> --with <lib.tw>...
[--lib-name <name>] [--output <out>]` and those arguments:

* `--input` is the IR, validated: the `.d.ts` input's in a temporary file,
  or the `.tw` input itself.
* `--with` names each lib IR the input resolves against: those given, or
  else ts-gen's own `std` (`abi/std.tw`), the JS standard library, which a
  language binds against unless told otherwise.
* `--lib-name` is passed on, as the IR doesn't say which of its `module`
  blocks is the input's own.
* An `--export` value after `--` that names an input file is replaced by the
  globals that file declares, each as a rooted path (`--export .Request
  .fetch`). The IR is one root and has no record of the files. A value
  that is a file and no input is an error: a declaration of a file's name
  is written as a rooted path (`--export .Settings`).

It finds `ts-gen-<L>` in this order:

1. the path in `TS_GEN_<L>` (`TS_GEN_WASM_BINDGEN`), for a local build;
2. ts-gen's cache directory, under its own version;
3. `cargo install ts-gen-<L>` at the same version, into that cache.

`PATH` isn't searched, so the generator always matches the `ts-gen`
running it.

## The ts-gen IR

[IR.md](IR.md) is the spec. An IR file declares classes, interfaces, enums,
callbacks, generics, async and exceptions in a small text format. Each
member is keyed by its canonical signature (`Request#text()`), which is also
its Wasm import name. A **profile** fixes how values cross the boundary:

* linear memory, WasmGC or host carriers;
* the string encoding;
* the exception and result conventions.

The [`ts-gen-abi`](abi) crate holds the IR's parser, printer and validator,
the profile and layout rules, and the `tw` protocol names. It lowers an IR
to per-member wire layouts for generators that don't link it:

```sh
ts-gen --input worker.d.ts --provides ExportedHandler.fetch --ir -o worker.tw
ts-gen --input worker.tw --json --profile "all-host, results = single, throws = js" > worker.json
```

`.d.ts` input takes the producer options, for every output: `--lib-name`,
`--annotate`, `--provides`, `--attr`, `--no-cancel`, `--bound`, `--with`,
`--emit-lib`, `--root`, `--no-type-interfaces` and `--strict-nullable`. See `ts-gen --help` for
each. `--attr` states an
annotation at a JS path, as an `--annotate` side file would, and `once`
marks a callback parameter called at most once:

```sh
ts-gen --input lib.d.ts --attr Thenable.then.onfulfilled=once --ir -o lib.tw
```

A JSDoc `@deprecated` is `@deprecated` in the IR, and a `@tw-feature
<name>` tag, in the input or a side file, or `--attr Name=feature(<name>)`
names a feature a declaration or a member is part of, `@feature("<name>")`
(see `LOWERING.md`, "Deprecation" and "Features"). A tag names one
feature, and `feature(d1, sql)` several:

```sh
ts-gen --input lib.d.ts --attr "D1Database=feature(d1, sql),Env.DB=feature(d1)" --ir -o lib.tw
```

## The tw bridge

`ts-gen --bridge` ([`ts-gen-bridge`](bridge)) generates the JS side for a
compiled language module, its IR and its profile. `bridge.js` is the ESM glue: it converts and
validates values, dispatches overloads and maps errors, and exports the
IR's exports as JS classes and functions. `bridge.wasm` translates GC values
that JS can't read. See [bridge/README.md](bridge/README.md).

## Languages

Each language is its own generator: it reads the IR, or `ts-gen --json`'s
lowering of it, and the bridge supplies the JS side. Rust's is
[`ts-gen-wasm-bindgen`](wasm-bindgen), which `ts-gen` runs by default. Three example generators live under
[examples](examples), to check the IR, the profiles and the bridge against
real compilers.

| language | profile | generator | status |
|---|---|---|---|
| Rust | wasm-bindgen | [`ts-gen-wasm-bindgen`](wasm-bindgen) | the flags below; every type read from the IR |
| Kotlin/Wasm | `all-host, results = single, throws = js` | [examples/kotlin-bindgen](examples/kotlin-bindgen) | imports, exports and async, through the bridge |
| Zena | `all-gc` with host strings | [examples/zena-bindgen](examples/zena-bindgen) | imports, monomorphized generics |
| Rust, on the bridge | `all-linear, refs = index, results = single, throws = status` | [examples/rust-bridge-experiment](examples/rust-bridge-experiment) | an experiment: imports and exported functions over scalars, strings and classes |

**Kotlin**: `kotlin-bindgen <lowered.json> <out-dir> [--package <pkg>]
[--runtime]` writes Kotlin externals from `ts-gen --json`'s output. Kotlin
names its own imports, so it also writes a `links.tsv`, and `kotlin-bindgen
link` renames the compiled module's imports to their keys. Build the generator with `./gradlew installDist` in
`examples/kotlin-bindgen` (JDK 21). [examples/kotlin-bindgen/example](examples/kotlin-bindgen/example)
runs a Worker end to end.

**Zena**: `zena-bindgen <input.tw> [-o <out.zena>]` writes `@external`
declarations. They need the Zena compiler fork with the `tw` option on
`@external`.

**Rust, on the bridge**: `rust-bridge-experiment <input.tw> [-o <out.rs>]` writes
raw imports named by their keys, for stable Rust and no wasm-bindgen.

## Development

```sh
just test          # unit, snapshot and bridge runtime tests (Node 26)
just test-kotlin   # the Kotlin generator: snapshots, Kotlin/Wasm compiles, runtime (JDK 21, Node 26)
just test-zena     # the Zena generator; compiles with ZENA=<zena-cli> ZENA_REPO_ROOT=<checkout>
just test-integration  # wasm-bindgen integration (wasm32 target, wasm-bindgen-cli)
just fmt-check && just clippy
```

`just test` runs the Kotlin and Zena tests too when their tools are present,
and skips them otherwise. Under `CI` a missing tool is a failure, unless
`TSGEN_SKIP_KOTLIN` or `TSGEN_SKIP_ZENA` is set. The main CI job sets both,
and separate jobs run each toolchain. `BLESS=1` re-blesses snapshots.

## Rust (wasm-bindgen)

### Pipeline

```text
.d.ts files
  -> oxc_parser (AST)
  -> First Pass phase 1: collect all type names into TypeRegistry
  -> First Pass phase 2: populate full IR (resolve references, merge var+interface patterns)
  -> Assembly: group by ModuleContext, resolve inheritance chains, classify types
  -> Lowering: the ts-gen IR, against the std lib IR
  -> Code Generation (ts-gen-wasm-bindgen): IR -> syn::File -> prettyplease -> .rs files
```

### Installation

#### CLI

```sh
cargo install ts-gen
```

`ts-gen` installs `ts-gen-wasm-bindgen` the first time it generates Rust.
`cargo install ts-gen-wasm-bindgen` installs the generator alone, which
takes an IR file and the flags that go after the `--`.

#### Library

```sh
cargo add ts-gen-wasm-bindgen --no-default-features
cargo add ts-gen --no-default-features
cargo add ts-gen-abi
```

`ts-gen` holds the parser and the lowering, and `ts-gen-wasm-bindgen` the
Rust generator, which reads the IR (`ts-gen-abi`) and depends on no parser.
The `cli` feature of each (enabled by default) pulls in `clap`, and for
`ts-gen` the bridge generator, for its binary. Disable it if you only need
the library API.

### Usage

#### CLI

```sh
ts-gen --input types.d.ts --output src/bindings.rs
```

The generator's own flags go after `--`. `--lib-name`, `--annotate`,
`--attr` and `--strict-nullable` shape how the `.d.ts` is read and lowered
for every output, so they are `ts-gen`'s.

Process a directory of declaration files:

```sh
ts-gen --input ./typings/ --output src/bindings.rs --lib-name my-js-lib
```

Map external types from other crates:

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- \
  --external "Blob=::web_sys::Blob" \
  --external "node:buffer=node_buffer_sys" \
  --external "Intl.DateTimeFormatOptions=::my_intl::Options" \
  --external "Fetcher<T>=::worker::Fetcher"
```

An external declared with parameters (`Fetcher<T>`) is a generic Rust type,
so `Fetcher<GreeterStub>` keeps its argument; one mapped by name alone is
named bare.

Route untyped JS exceptions into your own error type (must implement
`From<JsValue>`):

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- --error-type crate::Error
```

Keep `@throws {A | B}` unions as a generated `JsException` enum instead of
collapsing them to their common ancestor:

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- --error-enum
```

Select the output surface. `--input` defines the type universe; `--export`
picks what is emitted: a file (its global declarations), a JS module
specifier (its declarations, in the module's `pub mod`), or a declaration name
(that export of any file or module, plus the types its bindings reference):

```sh
ts-gen --input node_modules/@cloudflare/workers-types/index.d.ts --output src/bindings.rs -- \
  --export Request --export Response --export KVNamespace --export cloudflare:workers
```

Layer `@tw-abi` / `@throws` / `@tw-feature` tags onto a large declaration
file from a side file (see `LOWERING.md`, "`--annotate` side files"):

```sh
ts-gen --input node_modules/@cloudflare/workers-types/index.d.ts \
  --output src/bindings.rs \
  --annotate types/annotations.d.ts
```

Opt generic imports into wasm-bindgen's experimental per-monomorphization
codegen:

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- --experimental-generic-mono
```

Choose how a `Promise`-returning method or function is bound. `both`, the
default, binds an `async fn name()` beside a sync `name_promise()` that
returns the promise, for a caller that needs the call started now
(`ctx.wait_until(..)`, `Promise::race`). `promise` binds one sync `name()`
returning `Promise<T, E>`, started at the call and awaited with
`name().await`. `async` binds only the `async fn`:

```sh
ts-gen --input types.d.ts --output src/bindings.rs -- --promise-returns promise
```

Gate the bindings on cargo features, for a crate too large to compile
whole. Each `@feature` of the IR is a feature of the crate: every item is
under a `#[cfg(feature = "..")]` for what it names, and the `[features]`
table for the crate's `Cargo.toml` is written to the file named (see
`CONVENTIONS.md`, "Features"). A `@deprecated` is `#[deprecated]` with or
without the flag:

```sh
ts-gen --input types.d.ts --annotate types/features.d.ts --output src/bindings.rs \
  -- --cargo-features features.toml
```

`workers/workers.tw` is the IR of `@cloudflare/workers-types` with the
feature of each API stated, by the side file `workers/features.d.ts`: a
binding a Worker has by its configuration (`kv`, `r2`, `d1`, `ai`) or a
module it imports, and none for what every Worker's global scope has.
`workers/throws.d.ts` states what of it never throws, each read from
workerd's source, so every other sync call is a `Result`. The IR is
headed by `--experimental-generic-mono`, which its bindings are checked
and run under, and `workers/workers.rs` is the Rust generated from it,
gated on those features.

Keep `T | null | undefined` three-state. By default a return, awaited value or
getter admitting `null`, `undefined` or both reads as `Option<T>`, and a
`T | null | undefined` write passes `undefined`. With the flag the producer
keeps it as the IR's `T?!`, so it reads as `Option<Nullable<T>>` and its
writes gain a `_with_null` variant. `T | null` and `T | undefined` are the
same either way:

```sh
ts-gen --input types.d.ts --output src/bindings.rs --strict-nullable
```

#### Library API

```rust
use ts_gen::lower::{lower_with, Options};
use ts_gen::parse_source;
use ts_gen_abi::surface::Root;
use ts_gen_wasm_bindgen::{generate_from_ir, GenerateOptions, PromiseReturns};

let source = r#"
  export declare class Greeter {
    constructor(name: string);
    greet(): string;
  }
"#;

// `ts-gen` reads the `.d.ts` and lowers it to the IR, against the JS
// standard library; `Options` holds what `--strict-nullable` and the
// other producer flags set.
let (module, gctx) = parse_source(source, Some("my-lib"))?;
let std = ts_gen_abi::text::parse(ts_gen_abi::STD_IR)?;
let options = Options { with: vec![std], ..Default::default() };
let ir = lower_with(&module, &gctx, &options).ir;

// The generator reads the IR alone. `--export my-lib` is the root.
let options = GenerateOptions::new().roots(vec![Root::Module("my-lib".into())]);
let (rust_code, diagnostics) = generate_from_ir(ir, Some("my-lib"), |_| {}, &options)?;
diagnostics.emit();
println!("{rust_code}");
```

`generate` is `generate_from_ir` with the `[features]` table beside the
Rust, for `GenerateOptions::features(true)`.

Options are set through `GenerateOptions` builder methods (its fields are
private):

```rust
let options = GenerateOptions::new()
    .error_type("crate::Error")
    .experimental_generic_mono(true)
    .promise_returns(PromiseReturns::Both);
```

### Supported TypeScript constructs

- Classes (including abstract classes and inheritance)
- Interfaces (classified as class-like or dictionary types)
- Functions and variables
- String and numeric enums
- Type aliases
- Namespaces
- Module declarations
- Generics (`JsGeneric` erasure by default, with experimental
  per-monomorphization support)

### Known limitations

- **External generic type arguments** are not preserved unless the target is a
  recognized `js_sys` container or an `--external` declared with parameters
  (`Fetcher<T>=…`); locally declared generic types keep theirs.
- The parse model uses `Rc<str>` internally and is `!Send` / `!Sync`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
