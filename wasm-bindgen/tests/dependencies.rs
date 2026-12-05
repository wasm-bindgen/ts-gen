//! The generator's input is the IR: nothing it is built from reads
//! TypeScript.

use std::process::Command;

#[test]
fn the_generator_is_built_without_a_parser() {
    let out = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["tree", "-p", "ts-gen-wasm-bindgen", "-e", "normal"])
        .args(["--prefix", "none", "--format", "{p}"])
        .output()
        .expect("cargo tree runs");
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && tree.contains("ts-gen-abi "),
        "{tree}"
    );
    let mut parsers: Vec<&str> = tree
        .lines()
        .filter(|l| l.starts_with("ts-gen ") || l.starts_with("oxc"))
        .collect();
    parsers.sort_unstable();
    parsers.dedup();
    assert!(
        parsers.is_empty(),
        "ts-gen-wasm-bindgen is built from:\n{}",
        parsers.join("\n")
    );
}
