//! The generator's snapshots, and its bindings compiled by stable Rust and
//! run through the bridge.

use std::path::{Path, PathBuf};
use std::process::Command;

use ts_gen_abi::ir::Ir;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_ir(name: &str) -> Ir {
    let path = crate_root().join(format!("tests/fixtures/{name}.tw"));
    let src = std::fs::read_to_string(&path).unwrap();
    ts_gen_abi::text::parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn assert_snapshot(path: &Path, actual: &str) {
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(path).unwrap_or_default();
    if expected != actual {
        let diff = similar::TextDiff::from_lines(expected.as_str(), actual);
        panic!(
            "{} differs (BLESS=1 re-blesses):\n{}",
            path.display(),
            diff.unified_diff().context_radius(3)
        );
    }
}

#[test]
fn snapshots() {
    let dir = crate_root().join("tests/fixtures");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".tw")?.to_string()))
        .collect();
    names.sort();
    assert!(!names.is_empty());
    for name in names {
        let out = rust_bridge_experiment::generate(&read_ir(&name), &[]);
        let mut rust = out.rust;
        for s in &out.skipped {
            rust.push_str(&format!("\n// skipped {}: {}", s.key, s.reason));
        }
        if !out.skipped.is_empty() {
            rust.push('\n');
        }
        assert_snapshot(
            &crate_root().join(format!("tests/snapshots/{name}.rs")),
            &rust,
        );
    }
}

/// A tool the run needs: absent, the run is skipped, or fails under `CI`.
fn tool<T>(found: Option<T>, what: &str) -> Option<T> {
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "{what} is needed under CI (TSGEN_SKIP_RUST skips the run)"
        );
        eprintln!("no {what}, skipping the run");
    }
    found
}

/// A Node with exnref and the JS string builtins: 26 or later.
fn node() -> Option<PathBuf> {
    if let Ok(n) = std::env::var("NODE") {
        return Some(n.into());
    }
    let major = |v: &str| -> u32 {
        let v = v.trim().trim_start_matches('v');
        v.split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(0)
    };
    let on_path = Command::new("node").arg("--version").output().ok();
    if on_path.is_some_and(|o| major(&String::from_utf8_lossy(&o.stdout)) >= 26) {
        return Some("node".into());
    }
    let nvm = PathBuf::from(std::env::var("HOME").ok()?).join(".nvm/versions/node");
    std::fs::read_dir(nvm)
        .ok()?
        .flatten()
        .filter(|e| major(&e.file_name().to_string_lossy()) >= 26)
        .map(|e| e.path().join("bin/node"))
        .filter(|bin| bin.exists())
        .max()
}

/// The app over the `basic` bindings, built for `wasm32-unknown-unknown`.
fn build_app(target_dir: &Path) -> Option<Vec<u8>> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let o = Command::new(cargo)
        .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
        .arg("--manifest-path")
        .arg(crate_root().join("tests/app/Cargo.toml"))
        .arg("--target-dir")
        .arg(target_dir)
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&o.stderr);
    if !o.status.success() && stderr.contains("target may not be installed") {
        return tool(None, "wasm32-unknown-unknown target");
    }
    assert!(o.status.success(), "the app doesn't build:\n{stderr}");
    let wasm = target_dir.join("wasm32-unknown-unknown/release/rust_bridge_app.wasm");
    Some(std::fs::read(wasm).unwrap())
}

#[test]
fn bindings_run_through_the_bridge() {
    if std::env::var_os("TSGEN_SKIP_RUST").is_some() {
        eprintln!("TSGEN_SKIP_RUST is set, skipping the run");
        return;
    }
    let Some(node) = tool(node(), "Node 26") else {
        return;
    };
    let dir = crate_root().join("../../target/tmp/rust-bridge-experiment");
    std::fs::create_dir_all(&dir).unwrap();
    let Some(language) = build_app(&dir.join("target")) else {
        return;
    };
    let bridge = ts_gen_bridge::generate(
        &read_ir("basic"),
        &rust_bridge_experiment::profile(),
        &language,
    )
    .unwrap_or_else(|e| panic!("bridge: {e}"));
    assert_eq!(bridge.warnings, Vec::<String>::new());
    std::fs::write(dir.join("language.wasm"), language).unwrap();
    std::fs::write(dir.join("bridge.js"), bridge.js).unwrap();
    std::fs::write(dir.join("bridge.wasm"), bridge.wasm).unwrap();
    std::fs::copy(
        crate_root().join("tests/app/test.mjs"),
        dir.join("test.mjs"),
    )
    .unwrap();
    let o = Command::new(node)
        .arg(dir.join("test.mjs"))
        .output()
        .expect("node runs");
    assert!(
        o.status.success(),
        "test.mjs:\n{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&o.stdout), "done\n");
}
