use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use clap::Parser;
use ts_gen_abi::surface::Root;

/// Generate wasm-bindgen Rust bindings from a ts-gen IR.
///
/// `ts-gen` runs this on the IR of its `.d.ts` input, with the arguments
/// after its `--`.
#[derive(Parser, Debug)]
#[command(name = "ts-gen-wasm-bindgen", version, about)]
struct Cli {
    /// The IR file (`.tw`), as `ts-gen --ir` writes it.
    #[arg(short, long)]
    input: PathBuf,

    /// Output file path for the generated .rs file (e.g., `src/bindings.rs`).
    #[arg(short, long)]
    output: PathBuf,

    /// The lib IRs the input's `with` names. Rust binds `std` alone,
    /// through `js-sys`, and reads its own copy of it.
    #[arg(long = "with", num_args = 1..)]
    _with: Vec<PathBuf>,

    /// Output surface: what of the IR is emitted as public Rust code,
    /// with the types its bindings reference.
    ///
    /// Three forms:
    ///   - `tw:js/global` — emits the globals.
    ///   - Module specifier (e.g. `cloudflare:email`) — emits what that
    ///     `module` block exports in a `pub mod` named by the specifier
    ///     (`cloudflare::email`). The `--lib-name` module is emitted at
    ///     the top level instead.
    ///   - Declaration path (e.g. `Request`, `TailStream.TailEvent`) —
    ///     emits that declaration of the globals or of any module.
    ///     `.Request` is the global alone, `"node:fs".Stats` that
    ///     module's.
    ///
    /// When omitted entirely, the globals are emitted and no module. As
    /// soon as one `--export` is passed, only what's listed contributes
    /// to the output. `ts-gen` passes an input file named here as the
    /// globals the file declares.
    #[arg(short = 'E', long = "export", num_args = 1..)]
    export: Vec<String>,

    /// The specifier of the `module` block that is the library the output
    /// binds: it is emitted at the top level rather than in a `pub mod`.
    /// `ts-gen` passes its own `--lib-name`.
    #[arg(long)]
    lib_name: Option<String>,

    /// External type mappings for imported types.
    ///
    /// Format: `LHS=RHS` where:
    ///   - `Blob=::web_sys::Blob` maps a specific type
    ///   - `node:buffer=node_buffer_sys` maps a module
    ///   - `node:*=node_sys::*` maps a module prefix with wildcard
    ///   - `Intl.Locale=my_intl::Locale` maps a namespace member by its path
    ///   - `Intl.*=my_intl::*` maps a namespace's members with wildcard
    ///
    /// Multiple mappings can be comma-separated or specified multiple times.
    #[arg(short = 'e', long = "external", num_args = 1..)]
    external: Vec<String>,

    /// Disable the built-in web platform → `web_sys` defaults.
    ///
    /// By default ts-gen treats names like `Blob`, `Headers`,
    /// `ReadableStream`, `Event`, … as their `::web_sys::*` equivalents
    /// so the generated code compiles against the standard web platform
    /// types out of the box. Pass this flag for environments that don't
    /// link against `web_sys` (custom runtimes, node-only outputs) or
    /// when you want to provide every mapping explicitly via
    /// `--external`. Explicit `--external` mappings always override the
    /// defaults regardless of this flag. The `js_sys` defaults (`URIError`,
    /// `Intl.*`) stay.
    #[arg(long = "no-web-sys")]
    no_web_sys: bool,

    /// Rust path of the default error type for fallible bindings,
    /// replacing `JsValue` (e.g. `crate::Error`).
    ///
    /// The type must implement `From<JsValue>`: wasm-bindgen's `catch`
    /// converts the caught exception with `?`. Applies only when a
    /// binding has no `@throws` annotation; `@throws {SomeError}`
    /// still emits the typed error.
    #[arg(
        long = "error-type",
        value_name = "PATH",
        conflicts_with = "errors_as_error"
    )]
    error_type: Option<String>,

    /// Generate an enum (default name `JsException`) with one variant per
    /// type named in any `@throws`, plus `Other(JsValue)`. Every
    /// `@throws`-typed binding returns `Result<T, JsException>`, so a
    /// `@throws {TypeError | RangeError}` keeps both classes instead
    /// of collapsing to `Error`. `From<JsValue>` dispatches with
    /// `instanceof`, most derived class first.
    #[arg(long = "error-enum", value_name = "NAME", num_args = 0..=1, default_missing_value = "JsException")]
    error_enum: Option<String>,

    /// Shorthand for `--error-type ::js_sys::Error`.
    ///
    /// Useful in environments that prefer the typed `Error` API
    /// (`message`, `name`, `cause`, …). Note: JS code that throws a
    /// non-Error value (e.g. `throw "oops"`) is cast unchecked.
    #[arg(long = "errors-as-error")]
    errors_as_error: bool,

    /// Emit one `Result` form per sync method and function instead of a
    /// trapping primary plus a `try_<name>` companion.
    ///
    /// TypeScript carries no throw information, so by default every sync
    /// callable is bound twice. With this flag the primary name catches
    /// and returns `Result<T, E>`; `E` follows the usual rules
    /// (`@throws {T}`, else `JsValue`, or `js_sys::Error` under
    /// `--errors-as-error`). `@throws {never}` keeps a binding
    /// infallible. A getter or a setter the IR states a bare `throws` on,
    /// which no `.d.ts` lowers to, catches under this flag alone, and
    /// returns a `Result` too. Constructors and every other getter and
    /// setter are unchanged, and so is an `async fn` or a returned
    /// `Promise<T, E>`, which reports a throw as a rejection. A sync
    /// `name_promise()` form catches too, and returns a throw as its
    /// promise's rejection.
    #[arg(long = "fallible")]
    fallible: bool,

    /// How a `Promise`-returning method or function is bound.
    ///
    /// `both` binds an `async fn name()` beside a sync `name_promise()`
    /// that returns the promise. `promise` binds one sync `name()`
    /// returning `Promise<T, E>`: the call starts at once, and a
    /// synchronous throw is its rejection. `async` binds only the
    /// `async fn`, which calls JS when it is first polled.
    #[arg(long = "promise-returns", value_enum, value_name = "MODE", default_value_t = PromiseReturns::Both)]
    promise_returns: PromiseReturns,

    /// Use wasm-bindgen's experimental per-monomorphization codegen for
    /// generic imports instead of erasing their type parameters to JsValue.
    #[arg(long = "experimental-generic-mono")]
    experimental_generic_mono: bool,

    /// Gate each item on the cargo features its declarations state with
    /// `@feature`, and write the `[features]` table of them to FILE.
    ///
    /// An item is under `#[cfg(feature = "...")]` for its own features
    /// and for those of every item it names, so the output compiles
    /// under any set of them. The table is the `[features]` section of
    /// the crate's `Cargo.toml`: every feature by name, each enabling the
    /// features of the types its own extend. The gates are written
    /// against it, so a crate states it as it is written.
    ///
    /// Without this flag a feature gates nothing: a crate that declares
    /// no features of its own compiles every binding.
    #[arg(long = "cargo-features", value_name = "FILE")]
    cargo_features: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum PromiseReturns {
    Both,
    Promise,
    Async,
}

impl From<PromiseReturns> for ts_gen_wasm_bindgen::PromiseReturns {
    fn from(mode: PromiseReturns) -> Self {
        match mode {
            PromiseReturns::Both => Self::Both,
            PromiseReturns::Promise => Self::Promise,
            PromiseReturns::Async => Self::Async,
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let src = std::fs::read_to_string(&cli.input)
        .with_context(|| format!("Failed to read {}", cli.input.display()))?;
    let ir = ts_gen_abi::text::parse(&src).map_err(|e| anyhow!("{}: {e}", cli.input.display()))?;
    if let Some(lib) = ir.with.iter().find(|lib| *lib != "std") {
        bail!("the IR is `with {lib}`, and Rust binds `std` alone");
    }
    let roots = cli.export.iter().map(|spec| Root::named(spec, &ir));
    let mut options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .errors_as_error(cli.errors_as_error)
        .fallible(cli.fallible)
        .promise_returns(cli.promise_returns.into())
        .experimental_generic_mono(cli.experimental_generic_mono)
        .features(cli.cargo_features.is_some())
        .roots(roots.collect());
    if let Some(path) = &cli.error_type {
        options = options.error_type(path);
    }
    if let Some(name) = &cli.error_enum {
        options = options.error_enum(name);
    }
    let made = ts_gen_wasm_bindgen::generate(
        ir,
        cli.lib_name.as_deref(),
        |externals| {
            if cli.no_web_sys {
                externals.clear_defaults();
            }
            for mapping in &cli.external {
                externals.add_mappings(mapping);
            }
        },
        &options,
    )?;
    made.diagnostics.emit();
    let written = [
        (Some(&cli.output), Some(&made.rust)),
        (cli.cargo_features.as_ref(), made.features.as_ref()),
    ];
    for (path, text) in written {
        let (Some(path), Some(text)) = (path, text) else {
            continue;
        };
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory: {}", parent.display()))?;
        }
        std::fs::write(path, text)
            .with_context(|| format!("Failed to write {}", path.display()))?;
        eprintln!("[ts-gen] Wrote {}", path.display());
    }
    eprintln!("[ts-gen] Done");
    Ok(())
}
