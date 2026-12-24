//! Snapshot tests of the generator: IR → Rust.
//!
//! The fixtures and snapshots are the repository's, in `tests/` at its root.
//! Every `.tw` in `tests/fixtures/` is the IR `ts-gen` lowers the `.d.ts`
//! beside it to, headed by the arguments it runs the generator with
//! (`tests/lower.rs` holds the two to each other). Each is run through this
//! build of `ts-gen-wasm-bindgen` once per entry in [`CONFIGS`], and per
//! [`PROMISE_MODES`] entry too for a fixture of [`PROMISE_FIXTURES`], and
//! the generated Rust is compared against a blessed snapshot in
//! `tests/snapshots/<name>/<config>.rs`. Keeping the configurations side by
//! side in one directory makes the effect of a flag on a fixture a plain
//! `diff` between siblings. `<name>.strict.tw` is the fixture lowered under
//! `--strict-nullable`, and renders into `strict.rs` and `mono-strict.rs`
//! there.
//!
//! `workers/workers.tw`, the whole of `@cloudflare/workers-types`, is
//! rendered once, as it is headed and gated on its features, into
//! `workers/workers.rs` beside it: the generator's output on a real
//! declaration file, which a change to it is read in.
//!
//! No `.d.ts` is read here, and nothing of `ts-gen` is run: a fixture's
//! `//! @ts-gen` directive reaches the generator as its IR's first line.
//! Flags owned by a configuration can't appear there.
//!
//! The bindings a fixture skips are listed in `tests/snapshot.skipped`,
//! which blessing doesn't update.
//!
//! To add a new snapshot test, drop a `.d.ts` file into `tests/fixtures/`.
//! To update snapshots after intentional changes, the IRs first:
//!
//! ```sh
//! BLESS=1 cargo test -p ts-gen --test lower
//! BLESS=1 cargo test -p ts-gen-wasm-bindgen
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The generator's configurations every IR is rendered under, as
/// `(snapshot file stem, CLI args)`. A feature's snapshots are named after
/// it: `strict` and `mono-strict`.
const CONFIGS: &[(&str, &[&str])] = &[("default", &[]), ("mono", &["--experimental-generic-mono"])];

/// The `--promise-returns` modes [`PROMISE_FIXTURES`] are rendered under
/// too: a flag whose effect is confined to one feature is snapshotted on
/// that feature's fixtures rather than on every fixture.
const PROMISE_MODES: &[(&str, &[&str])] = &[
    ("promise", &["--promise-returns", "promise"]),
    ("async", &["--promise-returns", "async"]),
];

const PROMISE_FIXTURES: &[&str] = &["promise-builtins", "promise-companion", "promise-returns"];

/// The flag of a fixture that gates its bindings on cargo features. The
/// file its directive names stands for the one the harness has the
/// `[features]` table written to, snapshotted as `<config>.toml`.
const CARGO_FEATURES: &str = "--cargo-features";

/// The first line of a fixture's IR, before the generator's arguments.
const GENERATOR: &str = "// ts-gen-wasm-bindgen";

/// Root of the repository, which holds the fixtures and snapshots.
fn crate_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// A fixture's IR: `<name>.tw`, or `<name>.<variant>.tw` for the fixture
/// lowered under another option of `ts-gen`'s.
struct Ir {
    name: String,
    variant: Option<String>,
    path: PathBuf,
}

impl Ir {
    fn of(name: &str) -> Ir {
        Ir {
            name: name.to_string(),
            variant: None,
            path: crate_root().join(format!("tests/fixtures/{name}.tw")),
        }
    }

    /// The arguments `ts-gen` runs the generator with, from the first line.
    fn args(&self) -> Vec<String> {
        let text = std::fs::read_to_string(&self.path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", self.path.display()));
        let first = text.lines().next().unwrap_or_default();
        let args = first
            .strip_prefix(GENERATOR)
            .unwrap_or_else(|| panic!("{} doesn't start with `{GENERATOR}`", self.path.display()));
        args.split_whitespace().map(String::from).collect()
    }

    /// The configurations it is rendered under, as each snapshot's file
    /// stem and the generator's arguments.
    fn configs(&self) -> Vec<(String, Vec<&'static str>)> {
        let mut features: Vec<(Option<&str>, &[&str])> = vec![(self.variant.as_deref(), &[])];
        if self.variant.is_none() && PROMISE_FIXTURES.contains(&self.name.as_str()) {
            features.extend(
                PROMISE_MODES
                    .iter()
                    .map(|(mode, args)| (Some(*mode), *args)),
            );
        }
        let mut out = Vec::new();
        for (feature, feature_args) in features {
            for (config, config_args) in CONFIGS {
                let stem = match feature {
                    None => config.to_string(),
                    Some(feature) if config_args.is_empty() => feature.to_string(),
                    Some(feature) => format!("{config}-{feature}"),
                };
                out.push((stem, [*config_args, feature_args].concat()));
            }
        }
        out
    }

    /// Whether its bindings are gated on cargo features.
    fn gated(&self) -> bool {
        self.args().iter().any(|a| a == CARGO_FEATURES)
    }

    /// The generator on this IR as `ts-gen` runs it, writing `out`, and
    /// the `[features]` table of a gated one beside it.
    fn generator(&self, out: &Path) -> Command {
        let mut args = self.args();
        if let Some(flag) = args.iter().position(|a| a == CARGO_FEATURES) {
            let table = table_of(out).to_string_lossy().into_owned();
            match args.get_mut(flag + 1) {
                Some(file) => *file = table,
                None => args.push(table),
            }
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_ts-gen-wasm-bindgen"));
        command
            .current_dir(crate_root())
            .arg("--input")
            .arg(&self.path)
            .args(["--with", "abi/std.tw"])
            .args(args)
            .arg("--output")
            .arg(out);
        command
    }
}

/// Where the `[features]` table of the bindings at `out` is written.
fn table_of(out: &Path) -> PathBuf {
    out.with_extension("toml")
}

/// Every IR of `tests/fixtures/`, by name.
fn irs() -> Vec<Ir> {
    let dir = crate_root().join("tests/fixtures");
    let mut irs: Vec<Ir> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", dir.display()))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let stem = path.file_name()?.to_str()?.strip_suffix(".tw")?.to_string();
            let (name, variant) = match stem.split_once('.') {
                Some((name, variant)) => (name.to_string(), Some(variant.to_string())),
                None => (stem, None),
            };
            Some(Ir {
                name,
                variant,
                path,
            })
        })
        .collect();
    irs.sort_by(|a, b| a.path.cmp(&b.path));
    irs
}

/// A fresh directory of this test's, under the target directory.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|e| panic!("Failed to create {}: {e}", dir.display()));
    dir
}

/// Compare `actual` against the snapshot file at `snap_path`.
///
/// - If `BLESS=1` is set, writes `actual` to `snap_path` and returns Ok.
/// - Otherwise, reads the snapshot and asserts equality, printing a diff on mismatch.
fn assert_snapshot(snap_path: &Path, actual: &str) {
    let bless = std::env::var("BLESS").is_ok_and(|v| v == "1" || v == "true");

    if bless {
        if let Some(parent) = snap_path.parent() {
            std::fs::create_dir_all(parent).expect("Failed to create snapshot directory");
        }
        std::fs::write(snap_path, actual)
            .unwrap_or_else(|e| panic!("Failed to write snapshot {}: {e}", snap_path.display()));
        eprintln!("  blessed: {}", snap_path.display());
        return;
    }

    let expected = std::fs::read_to_string(snap_path).unwrap_or_else(|e| {
        panic!(
            "Snapshot file not found: {}\n\
             Run `BLESS=1 cargo test -p ts-gen-wasm-bindgen` to create it.\n\
             Error: {e}",
            snap_path.display()
        )
    });

    if actual == expected {
        return;
    }

    use similar::{ChangeTag, TextDiff};

    let diff = TextDiff::from_lines(expected.as_str(), actual);
    let mut diff_output = String::new();
    let snap_name = snap_path.file_name().unwrap().to_string_lossy();

    diff_output.push_str(&format!("\n--- expected: {snap_name}\n+++ actual\n"));

    for (idx, group) in diff.grouped_ops(3).iter().enumerate() {
        if idx > 0 {
            diff_output.push_str("...\n");
        }
        for op in group {
            for change in diff.iter_changes(op) {
                let sign = match change.tag() {
                    ChangeTag::Delete => "-",
                    ChangeTag::Insert => "+",
                    ChangeTag::Equal => " ",
                };
                diff_output.push_str(&format!("{sign}{change}"));
                if change.missing_newline() {
                    diff_output.push('\n');
                }
            }
        }
    }

    panic!(
        "Snapshot mismatch for {}\n\
         Run `BLESS=1 cargo test -p ts-gen-wasm-bindgen` to update.\n\
         {diff_output}",
        snap_path.display()
    );
}

/// One run of the generator: an IR under a configuration.
struct Job<'a> {
    ir: &'a Ir,
    config: String,
    args: Vec<&'static str>,
}

/// Runs the generator and compares the Rust against the job's snapshot.
/// Returns the bindings the run skips, as [`SKIPPED`] lists them.
fn render(job: &Job, out_dir: &Path) -> Vec<String> {
    let Job { ir, config, args } = job;
    let name = &ir.name;
    let out_file = out_dir.join(format!("{name}.{config}.rs"));
    let output = ir
        .generator(&out_file)
        .args(args)
        .output()
        .expect("Failed to execute the ts-gen-wasm-bindgen binary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        panic!(
            "ts-gen-wasm-bindgen failed for {name} ({config}):\n\
             exit code: {:?}\n\
             stderr:\n{stderr}\n\
             stdout:\n{stdout}",
            output.status.code()
        );
    }
    let rust_code = std::fs::read_to_string(&out_file).unwrap_or_else(|e| {
        panic!(
            "Failed to read generated output {}: {e}",
            out_file.display()
        )
    });
    let snap_dir = crate_root().join("tests/snapshots").join(name);
    assert_snapshot(&snap_dir.join(format!("{config}.rs")), &rust_code);
    if ir.gated() {
        let table = table_of(&out_file);
        let table = std::fs::read_to_string(&table)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", table.display()));
        assert_snapshot(&snap_dir.join(format!("{config}.toml")), &table);
    }
    stderr
        .lines()
        .filter_map(|l| l.strip_prefix("[ts-gen warning]: "))
        .filter(|l| l.contains("skipped"))
        .map(|l| format!("{name} ({config}): {l}"))
        .collect()
}

/// The checked-in list of the bindings the fixtures skip, which blessing
/// leaves alone: a binding the IR can't restate is dropped with only a
/// warning, so a new skip fails until it is fixed or listed by hand, and a
/// listed one that no longer occurs until it is removed.
const SKIPPED: &str = "tests/snapshot.skipped";

fn check_skipped(mut skipped: Vec<String>) {
    skipped.sort();
    skipped.dedup();
    let listed = std::fs::read_to_string(crate_root().join(SKIPPED)).unwrap_or_default();
    let listed: Vec<&str> = listed
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .collect();
    let new: Vec<&str> = skipped
        .iter()
        .map(String::as_str)
        .filter(|s| !listed.contains(s))
        .collect();
    let gone: Vec<&str> = listed
        .iter()
        .copied()
        .filter(|l| !skipped.iter().any(|s| s == l))
        .collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "{SKIPPED} is stale.\nSkipped, and not listed:\n  {}\nListed, and no longer skipped:\n  {}",
        new.join("\n  "),
        gone.join("\n  ")
    );
}

/// Every entry under `tests/snapshots/` must be the directory of a current
/// fixture holding exactly one file per configuration it is rendered under,
/// so a renamed fixture or a dropped configuration can't leave stale
/// snapshots behind.
fn check_stale_snapshots(irs: &[Ir]) -> Vec<String> {
    let snapshots_dir = crate_root().join("tests/snapshots");
    let mut stale = Vec::new();
    for entry in std::fs::read_dir(&snapshots_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let expected_files: Vec<String> = irs
            .iter()
            .filter(|ir| ir.name == name)
            .flat_map(|ir| {
                let table = |config: &String| ir.gated().then(|| format!("{config}.toml"));
                let files = |(config, _): (String, _)| {
                    table(&config).into_iter().chain([format!("{config}.rs")])
                };
                ir.configs().into_iter().flat_map(files).collect::<Vec<_>>()
            })
            .collect();
        if !path.is_dir() || expected_files.is_empty() {
            stale.push(path.display().to_string());
            continue;
        }
        for file in std::fs::read_dir(&path).into_iter().flatten().flatten() {
            if !expected_files.contains(&file.file_name().to_string_lossy().to_string()) {
                stale.push(file.path().display().to_string());
            }
        }
    }
    stale.sort();
    stale
}

/// Render every IR of `tests/fixtures/` under each of its configurations,
/// the runs spread over the machine's cores.
#[test]
fn snapshots() {
    let irs = irs();
    assert!(!irs.is_empty(), "No .tw fixtures found in tests/fixtures");
    for stem in PROMISE_FIXTURES {
        assert!(
            irs.iter().any(|ir| ir.name == *stem),
            "the promise configurations name a missing fixture `{stem}`"
        );
    }

    let mut jobs = Vec::new();
    for ir in &irs {
        let directive = ir.args();
        for (config, args) in ir.configs() {
            for flag in &args {
                assert!(
                    !directive.iter().any(|a| a == flag),
                    "{}: `{flag}` is applied by the snapshot harness, \
                     remove it from the `//! @ts-gen` directive",
                    ir.name
                );
            }
            jobs.push(Job { ir, config, args });
        }
    }

    let out_dir = scratch("snapshots");
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let results: Vec<(&Job, Result<Vec<String>, String>)> = std::thread::scope(|s| {
        let work = || {
            let mut done = Vec::new();
            while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                let result = std::panic::catch_unwind(|| render(job, &out_dir));
                let result = result.map_err(|e| match e.downcast_ref::<String>() {
                    Some(s) => s.clone(),
                    None => e
                        .downcast_ref::<&str>()
                        .unwrap_or(&"unknown panic")
                        .to_string(),
                });
                done.push((job, result));
            }
            done
        };
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        let done = workers.into_iter().flat_map(|w| w.join().unwrap());
        done.collect()
    });

    let mut failures = Vec::new();
    let mut skipped = Vec::new();
    for (job, result) in results {
        match result {
            Ok(s) => skipped.extend(s),
            Err(msg) => failures.push((format!("{} ({})", job.ir.name, job.config), msg)),
        }
    }
    if !failures.is_empty() {
        failures.sort();
        let mut report = format!("\n{} snapshot(s) failed:\n", failures.len());
        for (name, msg) in &failures {
            report.push_str(&format!("\n--- {name} ---\n{msg}\n"));
        }
        panic!("{report}");
    }

    check_skipped(skipped);

    let stale = check_stale_snapshots(&irs);
    assert!(
        stale.is_empty(),
        "Snapshots without a fixture or configuration, delete them:\n  {}",
        stale.join("\n  ")
    );

    eprintln!("All {} snapshots of {} IRs passed.", jobs.len(), irs.len());
}

fn workers_ir() -> Ir {
    Ir {
        name: "workers".to_string(),
        variant: None,
        path: crate_root().join("workers/workers.tw"),
    }
}

/// The Rust of `workers/workers.tw` under the arguments that head it,
/// gated on the features it states, with their table beside it. It skips
/// no binding.
#[test]
fn workers_types() {
    let ir = workers_ir();
    let out = scratch("workers").join("workers.rs");
    let output = ir
        .generator(&out)
        .arg(CARGO_FEATURES)
        .arg(table_of(&out))
        .output()
        .expect("Failed to execute the ts-gen-wasm-bindgen binary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("skipped"), "{stderr}");
    for file in [out.clone(), table_of(&out)] {
        let actual = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", file.display()));
        let snapshot = crate_root().join("workers").join(file.file_name().unwrap());
        assert_snapshot(&snapshot, &actual);
    }
}

/// What the generator prints of an IR, run as `ts-gen` runs it.
fn warnings_of(name: &str) -> String {
    let out_dir = scratch(name);
    let output = Ir::of(name)
        .generator(&out_dir.join("bindings.rs"))
        .output()
        .expect("Failed to execute the ts-gen-wasm-bindgen binary");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{stderr}");
    stderr
}

/// Diagnostics aren't part of a snapshot, so the absence of the dropped
/// generic argument warning is checked separately: the lowering's is
/// absent from the head of the IR.
#[test]
fn typed_array_buffer_arguments_drop_without_a_warning() {
    let stderr = warnings_of("typed-array-buffers");
    assert!(!stderr.contains("warning"), "{stderr}");
}

/// A parent the lib declares and Rust has no type for is left out: it
/// is no unresolved type, and no `use` stands for it.
#[test]
fn a_lib_parent_with_no_rust_type_is_dropped_without_an_error() {
    let out = scratch("lib-parent").join("bindings.rs");
    let output = workers_ir().generator(&out).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("Disposable"), "{stderr}");
    let rust = std::fs::read_to_string(&out).unwrap();
    assert!(rust.contains("pub type StubBase<T"), "{rust}");
    assert!(!rust.contains("Disposable;"), "{rust}");
}

/// The README's library example, `generate_from_ir` on an IR, gives the
/// binary's output.
#[test]
fn library_api_matches_the_cli() {
    let ir = std::fs::read_to_string(Ir::of("inline-return").path).unwrap();
    let ir = ts_gen_abi::text::parse(&ir).unwrap();
    let options = ts_gen_wasm_bindgen::GenerateOptions::new();
    let (actual, _) = ts_gen_wasm_bindgen::generate_from_ir(ir, None, |_| {}, &options).unwrap();
    let snapshot = "tests/snapshots/inline-return/default.rs";
    let expected = std::fs::read_to_string(crate_root().join(snapshot)).unwrap();
    assert!(
        actual == expected,
        "the library's output differs from {snapshot}"
    );
}
