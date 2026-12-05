use std::path::{Path, PathBuf};

use ts_gen_abi::surface::Root;

/// For every `integration-tests/tests/<name>.rs` test file, generate Rust
/// bindings from the matching fixture at
/// `<workspace>/tests/fixtures/<name-with-dashes>.d.ts` and `include!` the
/// result into a `pub mod <name>` in the test crate's lib. The wrapper
/// module namespaces each fixture's top-level extern blocks so they don't
/// collide when multiple fixtures share type names. Fixtures that don't
/// have a matching test file are simply not touched.
///
/// Per-fixture configuration may optionally be embedded as a comment
/// header in the `.d.ts` file using the same `//! @ts-gen ...` directive
/// recognized by the snapshot tests:
///   - `--external <mapping>` configures external type mappings.
///   - `--lib-name <name>` overrides the wasm-bindgen `module = "..."`
///     string. When absent, the kebab-case fixture stem is used.
///     The Rust `pub mod` name is always derived (snake_case) from the
///     `--lib-name` value (after stripping protocol prefixes like `node:`).
///   - `--input <path>` adds a workspace-relative input beside the fixture.
///   - `--error-enum [NAME]` generates the `@throws` error enum
///     (`JsException` when no name follows).
///   - `--error-type <path>` sets the default error type of untyped
///     fallible bindings.
///
/// The snapshot tests render every fixture under each codegen configuration,
/// so a configuration flag belongs to the test file rather than the fixture:
/// a `//! @ts-gen --experimental-generic-mono` header on the test `.rs`
/// compiles it against the per-monomorphization bindings, and
/// `//! @ts-gen --fallible` against the single `Result` forms,
/// `//! @ts-gen --strict-nullable` against the IR's three-state
/// `T | null | undefined`, and `//! @ts-gen --promise-returns <mode>`
/// against that binding of promise returns. A `<name>_mono.rs`,
/// `<name>_strict.rs`, `<name>_promise.rs` or `<name>_async.rs` test, or
/// one with several of those suffixes, may share `<name>.d.ts` with
/// `<name>.rs`.
fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_dir = crate_dir
        .parent()
        .expect("integration-tests is expected to live one level below the workspace root");
    let fixtures_dir = workspace_dir.join("tests/fixtures");
    let tests_dir = crate_dir.join("tests");

    let entries = discover_entries(&tests_dir, &fixtures_dir);

    let mut lib_code = String::new();

    // Each fixture's bindings go inside their own `pub mod <name> { ... }`
    // wrapper. ts-gen emits at global scope (one extern block per type)
    // and we can't have multiple fixtures' top-level declarations
    // colliding at the crate root, so we namespace them here. Bindings
    // keep the TS names (`Ai_Cf_Openai_Whisper_Input`).
    for entry in &entries {
        generate_bindings(entry, &out_dir);
        lib_code.push_str(&format!(
            "#[allow(non_camel_case_types)]\npub mod {0} {{ include!(concat!(env!(\"OUT_DIR\"), \"/{0}.rs\")); }}\n\n",
            entry.mod_name
        ));
    }

    let lib_file = out_dir.join("_lib.rs");
    std::fs::write(&lib_file, &lib_code)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", lib_file.display()));

    // Re-run if test files are added/removed or fixtures change.
    println!("cargo:rerun-if-changed={}", tests_dir.display());
    println!("cargo:rerun-if-changed={}", fixtures_dir.display());
}

struct Entry {
    /// snake_case test stem — used as the Rust `pub mod` name (after
    /// codegen snake-cases the `lib_name`).
    mod_name: String,
    /// kebab-case fixture stem — passed as `--lib-name` so codegen emits
    /// `#[wasm_bindgen(module = "<kebab>")]`. Node resolves this against
    /// `node_modules` at runtime.
    lib_name: String,
    /// Absolute path to the matching `<workspace>/tests/fixtures/<kebab>.d.ts`.
    dts_path: PathBuf,
    /// External type mappings parsed from `//! @ts-gen --external ...`
    /// directives in the fixture, if any.
    externals: Vec<String>,
    /// Whether the test file opts into per-monomorphization generic imports.
    experimental_generic_mono: bool,
    /// Whether the test file opts into single `Result` forms for sync callables.
    fallible: bool,
    /// Whether the test file opts into the strict nullable IR.
    strict_nullable: bool,
    /// How the test file binds promise returns.
    promise_returns: ts_gen_wasm_bindgen::PromiseReturns,
    /// Whether the fixture declares its own `--lib-name` (module mode).
    /// Script-mode fixtures parse without one and export by `--export`.
    module_mode: bool,
    /// `--export` values from the directive, resolved as in the CLI.
    export_specs: Vec<String>,
    /// Further `--input` files, resolved against the workspace.
    inputs: Vec<PathBuf>,
    /// `--error-enum` name from the fixture directive, if any.
    error_enum: Option<String>,
    /// `--error-type` path from the fixture directive, if any.
    error_type: Option<String>,
}

/// Pair every `integration-tests/tests/<name>.rs` with the fixture
/// `<workspace>/tests/fixtures/<kebab>.d.ts`. Panic if a test file has
/// no matching fixture.
fn discover_entries(tests_dir: &Path, fixtures_dir: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();

    let read_dir = std::fs::read_dir(tests_dir)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", tests_dir.display()));

    for entry in read_dir.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        // Conventionally test stems are snake_case; the matching fixture is
        // the kebab-case form. (Stems without underscores are unchanged.)
        // A `<name>_mono`, `<name>_strict`, `<name>_promise` or
        // `<name>_async` test without a fixture of its own compiles the
        // `<name>` fixture under the flags its directive sets.
        let mut kebab = stem.replace('_', "-");
        let mut dts_path = fixtures_dir.join(format!("{kebab}.d.ts"));
        let mut base = kebab.as_str();
        while !dts_path.is_file() {
            let Some(shorter) = ["-mono", "-strict", "-promise", "-async"]
                .iter()
                .find_map(|suffix| base.strip_suffix(suffix))
            else {
                break;
            };
            base = shorter;
            dts_path = fixtures_dir.join(format!("{base}.d.ts"));
        }
        if dts_path.is_file() {
            kebab = base.to_string();
        }
        if !dts_path.is_file() {
            panic!(
                "test file {} has no matching fixture at {}",
                path.display(),
                dts_path.display()
            );
        }

        let directive = parse_directive(&dts_path);
        let test_directive = parse_directive(&path);
        let workspace_dir = fixtures_dir.parent().unwrap().parent().unwrap();

        entries.push(Entry {
            mod_name: stem.to_string(),
            module_mode: directive.lib_name.is_some(),
            // Directive override takes precedence (e.g. `node:console`),
            // otherwise default to the kebab-case fixture stem.
            lib_name: directive.lib_name.unwrap_or(kebab),
            dts_path,
            externals: directive.externals,
            experimental_generic_mono: test_directive.experimental_generic_mono,
            fallible: test_directive.fallible,
            strict_nullable: test_directive.strict_nullable,
            promise_returns: test_directive.promise_returns,
            export_specs: directive.export_specs,
            inputs: directive
                .inputs
                .iter()
                .map(|input| workspace_dir.join(input))
                .collect(),
            error_enum: directive.error_enum,
            error_type: directive.error_type,
        });
    }

    entries.sort_by(|a, b| a.mod_name.cmp(&b.mod_name));
    entries
}

struct Directive {
    /// Value of `--lib-name <name>` if specified.
    lib_name: Option<String>,
    /// All `--external <mapping>` (or `-e <mapping>`) values.
    externals: Vec<String>,
    /// Whether `--experimental-generic-mono` is present.
    experimental_generic_mono: bool,
    /// Whether `--fallible` is present.
    fallible: bool,
    /// Whether `--strict-nullable` is present.
    strict_nullable: bool,
    /// The `--promise-returns <mode>`, `both` when absent.
    promise_returns: ts_gen_wasm_bindgen::PromiseReturns,
    /// All `--export <spec>` (or `-E <spec>`) values.
    export_specs: Vec<String>,
    /// All `--input <path>` (or `-i <path>`) values.
    inputs: Vec<String>,
    /// `--error-enum [NAME]`, defaulting the name as the CLI does.
    error_enum: Option<String>,
    /// Value of `--error-type <path>` if specified.
    error_type: Option<String>,
}

/// Parse the `//! @ts-gen ...` directive lines at the top of the fixture
/// file. Stops scanning at the first non-comment line.
fn parse_directive(dts_path: &Path) -> Directive {
    let content = std::fs::read_to_string(dts_path).unwrap_or_default();
    let mut lib_name = None;
    let mut externals = Vec::new();
    let mut experimental_generic_mono = false;
    let mut fallible = false;
    let mut strict_nullable = false;
    let mut promise_returns = ts_gen_wasm_bindgen::PromiseReturns::Both;
    let mut export_specs = Vec::new();
    let mut inputs = Vec::new();
    let mut error_enum = None;
    let mut error_type = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("//! @ts-gen ") {
            let args = shell_split(rest);
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--lib-name" | "-l" if i + 1 < args.len() => {
                        lib_name = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--external" | "-e" if i + 1 < args.len() => {
                        externals.push(args[i + 1].clone());
                        i += 2;
                    }
                    "--experimental-generic-mono" => {
                        experimental_generic_mono = true;
                        i += 1;
                    }
                    "--fallible" => {
                        fallible = true;
                        i += 1;
                    }
                    "--strict-nullable" => {
                        strict_nullable = true;
                        i += 1;
                    }
                    "--promise-returns" if i + 1 < args.len() => {
                        promise_returns = match args[i + 1].as_str() {
                            "both" => ts_gen_wasm_bindgen::PromiseReturns::Both,
                            "promise" => ts_gen_wasm_bindgen::PromiseReturns::Promise,
                            "async" => ts_gen_wasm_bindgen::PromiseReturns::Async,
                            mode => panic!("unknown `--promise-returns {mode}`"),
                        };
                        i += 2;
                    }
                    "--export" | "-E" if i + 1 < args.len() => {
                        export_specs.push(args[i + 1].clone());
                        i += 2;
                    }
                    "--input" | "-i" if i + 1 < args.len() => {
                        inputs.push(args[i + 1].clone());
                        i += 2;
                    }
                    // The name is optional, as in the CLI.
                    "--error-enum" => match args.get(i + 1).filter(|a| !a.starts_with('-')) {
                        Some(name) => {
                            error_enum = Some(name.clone());
                            i += 2;
                        }
                        None => {
                            error_enum = Some("JsException".to_string());
                            i += 1;
                        }
                    },
                    "--error-type" if i + 1 < args.len() => {
                        error_type = Some(args[i + 1].clone());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
        } else if !trimmed.starts_with("//") && !trimmed.is_empty() {
            break;
        }
    }

    Directive {
        lib_name,
        externals,
        experimental_generic_mono,
        fallible,
        strict_nullable,
        promise_returns,
        export_specs,
        inputs,
        error_enum,
        error_type,
    }
}

/// Simple shell-style splitting that respects double quotes.
fn shell_split(s: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in s.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ' ' | '\t' if !in_quotes => {
                if !current.is_empty() {
                    result.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn generate_bindings(entry: &Entry, out_dir: &Path) {
    let path_refs: Vec<&PathBuf> = std::iter::once(&entry.dts_path)
        .chain(&entry.inputs)
        .collect();

    let lib_name = entry.module_mode.then_some(entry.lib_name.as_str());
    let (module, gctx) = ts_gen::parse(&path_refs, lib_name)
        .unwrap_or_else(|e| panic!("Failed to parse {}: {e}", entry.dts_path.display()));

    for diag in &gctx.diagnostics.diagnostics {
        let level = match diag.level {
            ts_gen::util::diagnostics::DiagnosticLevel::Error => "ERROR",
            ts_gen::util::diagnostics::DiagnosticLevel::Warning => "warning",
            ts_gen::util::diagnostics::DiagnosticLevel::Info => "info",
        };
        println!(
            "cargo:warning=[ts-gen {level}] {}: {}",
            entry.mod_name, diag.message
        );
    }

    // The generator's input is the IR, lowered against std as `ts-gen`
    // lowers it for a language.
    let libs = [ts_gen_abi::text::parse(ts_gen_abi::STD_IR).expect("std parses")];
    let lower = ts_gen::lower::Options {
        with: libs.to_vec(),
        strict_nullable: entry.strict_nullable,
        ..Default::default()
    };
    let ir = ts_gen::lower::lower_with(&module, &gctx, &lower).ir;

    // A module-mode fixture's `--lib-name` module is a root, so codegen
    // emits it, at the top level, with the fixture's ambient declarations.
    // A script-mode fixture lists its own `--export`s, which resolve as in
    // the CLI: an existing path is the globals that file declares, anything
    // else a root the IR names.
    let mut roots = Vec::new();
    if entry.module_mode {
        roots.push(Root::Module(entry.lib_name.clone()));
        roots.push(Root::Global);
    }
    let workspace_dir = entry
        .dts_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let globals = ts_gen::input::file_globals(&module, &gctx, &ir, &libs);
    for spec in &entry.export_specs {
        let as_path = workspace_dir.join(spec);
        if as_path.exists() {
            let canonical = as_path.canonicalize().unwrap_or(as_path);
            let file = globals.iter().filter(|(path, _)| *path == canonical);
            roots.extend(file.flat_map(|(_, paths)| paths.iter().cloned().map(Root::Decl)));
        } else {
            roots.push(Root::named(spec, &ir));
        }
    }
    let mut options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .experimental_generic_mono(entry.experimental_generic_mono)
        .fallible(entry.fallible)
        .promise_returns(entry.promise_returns)
        .roots(roots);
    if let Some(name) = &entry.error_enum {
        options = options.error_enum(name);
    }
    if let Some(path) = &entry.error_type {
        options = options.error_type(path);
    }
    let externals = |map: &mut ts_gen::external_map::ExternalMap| {
        // `--external` accepts a single mapping or a comma-separated list.
        for mapping in &entry.externals {
            map.add_mappings(mapping);
        }
    };
    let (rust_code, diagnostics) =
        ts_gen_wasm_bindgen::generate_from_ir(ir, lib_name, externals, &options)
            .unwrap_or_else(|e| panic!("codegen failed for {}: {e}", entry.mod_name));
    diagnostics.emit();

    // Generated code uses inner attributes (`#![...]`, `//!`) which are only
    // valid at the crate root. Since we `include!` the file into a module,
    // strip them.
    let rust_code = strip_inner_attributes(&rust_code);

    let out_file = out_dir.join(format!("{}.rs", entry.mod_name));
    std::fs::write(&out_file, &rust_code)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", out_file.display()));

    println!("cargo:rerun-if-changed={}", entry.dts_path.display());
    for input in &entry.inputs {
        println!("cargo:rerun-if-changed={}", input.display());
    }
}

fn strip_inner_attributes(code: &str) -> String {
    code.lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with("#![") && !trimmed.starts_with("//!")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
