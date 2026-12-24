use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ts_gen_abi::surface::Root;
use ts_gen_wasm_bindgen::PromiseReturns;

/// For every `integration-tests/tests/<name>.rs` test file, generate Rust
/// bindings from the IR of the matching fixture,
/// `<workspace>/tests/fixtures/<name-with-dashes>.tw`, and `include!` the
/// result into a `pub mod <name>` in the test crate's lib. The wrapper
/// module namespaces each fixture's top-level extern blocks so they don't
/// collide when multiple fixtures share type names. Fixtures that don't
/// have a matching test file are simply not touched.
///
/// The IR is the one `tests/lower.rs` holds to the fixture's `.d.ts`, and
/// no `.d.ts` is read here. A test file with no fixture has the IR of
/// its name in `integration-tests/ir/`, written by hand for what no
/// `.d.ts` lowers to, which is validated here. Its first line holds the
/// generator's arguments from the fixture's `//! @ts-gen` directive:
///   - `--lib-name <name>` is the wasm-bindgen `module = "..."` string of a
///     fixture with top-level exports. That module and the globals are
///     emitted, at the top level.
///   - `--export <root>` emits a module or a declaration of the IR.
///   - `--external <mapping>` configures external type mappings.
///   - `--error-enum [NAME]` generates the `@throws` error enum
///     (`JsException` when no name follows).
///   - `--error-type <path>` sets the default error type of untyped
///     fallible bindings.
///   - `--cargo-features <file>` gates the bindings on the cargo features
///     their declarations state, which this crate's `[features]` hold.
///
/// The snapshot tests render every fixture under each codegen configuration,
/// so a configuration flag belongs to the test file rather than the fixture:
/// a `//! @ts-gen --experimental-generic-mono` header on the test `.rs`
/// compiles it against the per-monomorphization bindings,
/// `//! @ts-gen --strict-nullable` against the fixture's
/// `<name>.strict.tw`, the IR with three-state `T | null | undefined`, and
/// `//! @ts-gen --promise-returns <mode>` against that binding of promise
/// returns. A `<name>_mono.rs`, `<name>_strict.rs`, `<name>_promise.rs` or
/// `<name>_async.rs` test, or one with several of those suffixes, may
/// share the `<name>` fixture with `<name>.rs`.
///
/// A test of a declaration file too large to bind whole names its IR and
/// what it takes of it: `//! @ts-gen --ir dom/dom.tw --export Headers` is
/// `Headers` of the web platform, and the types its bindings reach, under
/// the arguments that head the IR: `workers.tw`'s
/// `--experimental-generic-mono`. None of them is `web_sys`'s, and the
/// standard library is `js_sys`'s.
fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_dir = crate_dir
        .parent()
        .expect("integration-tests is expected to live one level below the workspace root");
    let fixtures_dir = workspace_dir.join("tests/fixtures");
    let written_dir = crate_dir.join("ir");
    let tests_dir = crate_dir.join("tests");

    // `just test-corpus` compiles the bindings of real declaration files
    // instead: the release build generates them into this directory, and
    // they are the lib, which `cargo check --lib` compiles alone.
    println!("cargo:rerun-if-env-changed=TS_GEN_CORPUS");
    if let Some(dir) = std::env::var_os("TS_GEN_CORPUS") {
        return corpus(Path::new(&dir), &out_dir);
    }

    let entries = discover_entries(&tests_dir, &fixtures_dir, &written_dir, workspace_dir);

    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads.min(entries.len()) {
            // The main thread's stack: the generator recurses over types.
            let worker = std::thread::Builder::new().stack_size(8 << 20);
            let work = || {
                while let Some(entry) = entries.get(next.fetch_add(1, Ordering::Relaxed)) {
                    generate_bindings(entry, &out_dir);
                }
            };
            worker.spawn_scoped(s, work).expect("a thread starts");
        }
    });

    for entry in &entries {
        println!("cargo:rerun-if-changed={}", entry.ir_path.display());
    }
    write_lib(
        entries.iter().map(|entry| entry.mod_name.as_str()),
        &out_dir,
    );

    // The test binary, `tests/main.rs`, has each test file as a module.
    let main = std::fs::read_to_string(tests_dir.join("main.rs")).unwrap_or_default();
    for entry in &entries {
        let declared = format!("mod {};", entry.mod_name);
        assert!(
            main.lines().any(|line| line == declared),
            "tests/{}.rs is no module of tests/main.rs: add `{declared}`",
            entry.mod_name
        );
    }

    // Re-run if test files are added/removed or fixtures change.
    println!("cargo:rerun-if-changed={}", tests_dir.display());
    println!("cargo:rerun-if-changed={}", fixtures_dir.display());
    println!("cargo:rerun-if-changed={}", written_dir.display());
}

/// The lib's source: each of `mods`, a file of that name in `out_dir`, as
/// a `pub mod` of it.
///
/// Each fixture's bindings go inside their own `pub mod <name> { ... }`
/// wrapper. ts-gen emits at global scope (one extern block per type)
/// and we can't have multiple fixtures' top-level declarations
/// colliding at the crate root, so we namespace them here. Bindings
/// keep the TS names (`Ai_Cf_Openai_Whisper_Input`).
fn write_lib<'a>(mods: impl Iterator<Item = &'a str>, out_dir: &Path) {
    let mut lib_code = String::new();
    for name in mods {
        lib_code.push_str(&format!(
            "#[allow(non_camel_case_types)]\npub mod {name} {{ include!(concat!(env!(\"OUT_DIR\"), \"/{name}.rs\")); }}\n\n",
        ));
    }
    let lib_file = out_dir.join("_lib.rs");
    std::fs::write(&lib_file, &lib_code)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", lib_file.display()));
}

/// The lib of `TS_GEN_CORPUS`: every `<name>.rs` of `dir`, which `ts-gen`
/// wrote, as `pub mod <name>`. A `<name>.toml` beside one is the
/// `[features]` table its bindings are gated against, which the crate's
/// own doesn't have: `TS_GEN_CORPUS_FEATURES` names those to compile
/// with, a comma between them, each with what the table has it enable.
fn corpus(dir: &Path, out_dir: &Path) {
    println!("cargo:rerun-if-env-changed=TS_GEN_CORPUS_FEATURES");
    let mut table: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut mods = Vec::new();
    let files = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("Failed to read TS_GEN_CORPUS {}: {e}", dir.display()));
    for path in files.flatten().map(|file| file.path()) {
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let code = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()));
        let features = path.with_extension("toml");
        if let Ok(features) = std::fs::read_to_string(&features) {
            table.extend(features_table(&features));
        }
        println!("cargo:rerun-if-changed={}", features.display());
        let out_file = out_dir.join(format!("{name}.rs"));
        std::fs::write(&out_file, strip_inner_attributes(&code))
            .unwrap_or_else(|e| panic!("Failed to write {}: {e}", out_file.display()));
        println!("cargo:rerun-if-changed={}", path.display());
        mods.push(name);
    }
    assert!(!mods.is_empty(), "no bindings in {}", dir.display());
    mods.sort();
    write_lib(mods.iter().map(String::as_str), out_dir);

    let asked = std::env::var("TS_GEN_CORPUS_FEATURES").unwrap_or_default();
    let mut todo: Vec<&str> = asked.split(',').filter(|f| !f.is_empty()).collect();
    let mut enabled = BTreeSet::new();
    while let Some(feature) = todo.pop() {
        let enables = table.get(feature).unwrap_or_else(|| {
            panic!(
                "TS_GEN_CORPUS_FEATURES: no table of {} has `{feature}`",
                dir.display()
            )
        });
        if enabled.insert(feature) {
            todo.extend(enables.iter().map(String::as_str));
        }
    }
    let quoted = |f: &str| format!("{f:?}");
    let known: Vec<String> = table.keys().map(|f| quoted(f)).collect();
    if !known.is_empty() {
        println!(
            "cargo:rustc-check-cfg=cfg(feature, values({}))",
            known.join(", ")
        );
    }
    for feature in enabled {
        println!("cargo:rustc-cfg=feature={}", quoted(feature));
    }
}

/// The `[features]` table the generator writes: a feature a line, bare or
/// quoted, with the list of those it enables.
fn features_table(toml: &str) -> impl Iterator<Item = (String, Vec<String>)> + '_ {
    toml.lines().filter_map(|line| {
        let (key, enables) = line.split_once(" = [")?;
        let name = |s: &str| s.trim().trim_matches('"').to_string();
        let enables = enables.trim_end_matches(']').split(',');
        let enables = enables.map(name).filter(|f| !f.is_empty()).collect();
        Some((name(key), enables))
    })
}

struct Entry {
    /// snake_case test stem — used as the Rust `pub mod` name.
    mod_name: String,
    /// Absolute path to the fixture's IR,
    /// `<workspace>/tests/fixtures/<kebab>.tw`, or its `.strict.tw`, or
    /// to the one written by hand, `integration-tests/ir/<kebab>.tw`.
    ir_path: PathBuf,
    /// Whether the IR is written by hand, which no lowering validates.
    written: bool,
    /// The generator's arguments from the IR's first line.
    fixture: Directive,
    /// The configuration flags of the test file's directive.
    test: Directive,
}

/// The first line of a fixture's IR, before the generator's arguments.
const GENERATOR: &str = "// ts-gen-wasm-bindgen";

/// Pair every `integration-tests/tests/<name>.rs` with the IR of the
/// fixture `<kebab>`, or else the one of that name in `written_dir`.
/// Panic if a test file has neither.
fn discover_entries(
    tests_dir: &Path,
    fixtures_dir: &Path,
    written_dir: &Path,
    workspace_dir: &Path,
) -> Vec<Entry> {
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
        // The binary the test files are modules of.
        if stem == "main" {
            continue;
        }

        let test = std::fs::read_to_string(&path).unwrap_or_default();
        let test = parse_directive(directive_lines(&test, "//! @ts-gen "));
        if let Some(ir) = &test.ir {
            let ir_path = workspace_dir.join(ir);
            assert!(ir_path.is_file(), "{}: no IR at {ir}", path.display());
            assert!(
                !test.strict_nullable,
                "{}: `--ir` names the IR, which `--strict-nullable` doesn't choose",
                path.display()
            );
            let text = std::fs::read_to_string(&ir_path).unwrap_or_default();
            let fixture = Directive {
                exports: test.exports.clone(),
                ..parse_directive(directive_lines(&text, GENERATOR).take(1))
            };
            entries.push(Entry {
                mod_name: stem.to_string(),
                written: false,
                ir_path,
                fixture,
                test,
            });
            continue;
        }
        let ir = match test.strict_nullable {
            true => "strict.tw",
            false => "tw",
        };

        // Conventionally test stems are snake_case; the matching fixture is
        // the kebab-case form. (Stems without underscores are unchanged.)
        // A `<name>_mono`, `<name>_strict`, `<name>_promise` or
        // `<name>_async` test without a fixture of its own compiles the
        // `<name>` fixture under the flags its directive sets.
        let kebab = stem.replace('_', "-");
        let mut base = kebab.as_str();
        let found = |base: &str| {
            let at = |dir: &Path| dir.join(format!("{base}.{ir}"));
            [fixtures_dir, written_dir]
                .into_iter()
                .map(at)
                .find(|path| path.is_file())
        };
        let ir_path = loop {
            if let Some(path) = found(base) {
                break path;
            }
            let Some(shorter) = ["-mono", "-strict", "-promise", "-async"]
                .iter()
                .find_map(|suffix| base.strip_suffix(suffix))
            else {
                panic!(
                    "test file {} has no matching fixture IR at {}",
                    path.display(),
                    fixtures_dir.join(format!("{kebab}.{ir}")).display()
                );
            };
            base = shorter;
        };

        let text = std::fs::read_to_string(&ir_path).unwrap_or_default();
        let fixture = parse_directive(directive_lines(&text, GENERATOR).take(1));

        entries.push(Entry {
            mod_name: stem.to_string(),
            written: ir_path.starts_with(written_dir),
            ir_path,
            fixture,
            test,
        });
    }

    entries.sort_by(|a, b| a.mod_name.cmp(&b.mod_name));
    entries
}

/// The arguments on the comment lines that head `text` and start with
/// `prefix`.
fn directive_lines<'a>(text: &'a str, prefix: &'a str) -> impl Iterator<Item = &'a str> {
    text.lines()
        .map(str::trim)
        .take_while(|line| line.starts_with("//") || line.is_empty())
        .filter_map(move |line| line.strip_prefix(prefix))
}

#[derive(Default)]
struct Directive {
    /// The IR `--ir <path>` names, from the workspace root: a test file's,
    /// in place of a fixture's.
    ir: Option<String>,
    /// Value of `--lib-name <name>` if specified.
    lib_name: Option<String>,
    /// All `--external <mapping>` (or `-e <mapping>`) values.
    externals: Vec<String>,
    /// Whether `--experimental-generic-mono` is present.
    experimental_generic_mono: bool,
    /// Whether `--strict-nullable` is present.
    strict_nullable: bool,
    /// The `--promise-returns <mode>`, `both` when absent.
    promise_returns: Option<PromiseReturns>,
    /// All `--export <root>` (or `-E <root>`) values.
    exports: Vec<String>,
    /// `--error-enum [NAME]`, defaulting the name as the CLI does.
    error_enum: Option<String>,
    /// Value of `--error-type <path>` if specified.
    error_type: Option<String>,
    /// Whether `--cargo-features <file>` is present.
    cargo_features: bool,
}

/// Parse the arguments of directive lines, as the generator's CLI reads
/// them: an option's values follow it.
fn parse_directive<'a>(lines: impl Iterator<Item = &'a str>) -> Directive {
    let mut d = Directive::default();
    let args: Vec<&str> = lines.flat_map(str::split_whitespace).collect();
    let mut args = args.into_iter().peekable();
    while let Some(flag) = args.next() {
        let mut values = Vec::new();
        while let Some(value) = args.next_if(|a| !a.starts_with('-')) {
            values.push(value.to_string());
        }
        let value = values.first().cloned();
        match flag {
            "--ir" => d.ir = value,
            "--lib-name" => d.lib_name = value,
            "--external" | "-e" => d.externals.extend(values),
            "--export" | "-E" => d.exports.extend(values),
            "--experimental-generic-mono" => d.experimental_generic_mono = true,
            "--strict-nullable" => d.strict_nullable = true,
            "--promise-returns" => {
                d.promise_returns = Some(match value.as_deref() {
                    Some("both") => PromiseReturns::Both,
                    Some("promise") => PromiseReturns::Promise,
                    Some("async") => PromiseReturns::Async,
                    mode => panic!("unknown `--promise-returns {mode:?}`"),
                })
            }
            // The name is optional, as in the CLI.
            "--error-enum" => d.error_enum = value.or(Some("JsException".to_string())),
            "--error-type" => d.error_type = value,
            "--cargo-features" => d.cargo_features = true,
            other => panic!("`{other}` is no option the integration tests take"),
        }
    }
    d
}

fn generate_bindings(entry: &Entry, out_dir: &Path) {
    let text = std::fs::read_to_string(&entry.ir_path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", entry.ir_path.display()));
    let ir = ts_gen_abi::text::parse(&text)
        .unwrap_or_else(|e| panic!("Failed to parse {}: {e}", entry.ir_path.display()));
    if entry.written {
        if let Err(errors) = ts_gen_abi::validate::validate(&ir) {
            let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
            let path = entry.ir_path.display();
            panic!("{path} doesn't validate: {}", errors.join("; "));
        }
    }

    // A fixture with a `--lib-name` module has that module as a root, so
    // codegen emits it, at the top level, with the fixture's ambient
    // declarations. Any fixture lists its own `--export`s too, as the
    // roots `ts-gen` passes the generator.
    let lib_name = entry.fixture.lib_name.as_deref();
    let mut roots = Vec::new();
    if let Some(name) = lib_name {
        roots.push(Root::Module(name.to_string()));
        roots.push(Root::Global);
    }
    let exports = entry.fixture.exports.iter();
    roots.extend(exports.map(|spec| Root::named(spec, &ir)));

    let mut options = ts_gen_wasm_bindgen::GenerateOptions::new()
        .experimental_generic_mono(
            entry.test.experimental_generic_mono || entry.fixture.experimental_generic_mono,
        )
        .promise_returns(entry.test.promise_returns.unwrap_or(PromiseReturns::Both))
        .features(entry.fixture.cargo_features)
        .roots(roots);
    if let Some(name) = &entry.fixture.error_enum {
        options = options.error_enum(name);
    }
    if let Some(path) = &entry.fixture.error_type {
        options = options.error_type(path);
    }
    let (rust_code, diagnostics) = ts_gen_wasm_bindgen::generate_from_ir(
        ir,
        lib_name,
        |map| {
            if entry.test.ir.is_some() {
                map.clear_defaults();
            }
            // `--external` accepts a single mapping or a comma-separated list.
            for mapping in &entry.fixture.externals {
                map.add_mappings(mapping);
            }
        },
        &options,
    )
    .unwrap_or_else(|e| panic!("codegen failed for {}: {e}", entry.mod_name));
    diagnostics.emit();

    // Generated code uses inner attributes (`#![...]`, `//!`) which are only
    // valid at the crate root. Since we `include!` the file into a module,
    // strip them.
    let rust_code = strip_inner_attributes(&rust_code);

    let out_file = out_dir.join(format!("{}.rs", entry.mod_name));
    std::fs::write(&out_file, &rust_code)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", out_file.display()));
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
