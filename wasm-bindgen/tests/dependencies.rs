//! The generator's input is the IR: of this workspace it is built and
//! tested with the IR crate alone.

use std::process::Command;

#[test]
fn the_generator_is_built_from_the_ir_crate_alone() {
    let out = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "tree",
            "-p",
            "ts-gen-wasm-bindgen",
            "-e",
            "normal,build,dev",
        ])
        .args(["--prefix", "none", "--format", "{p}"])
        .output()
        .expect("cargo tree runs");
    let tree = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && tree.contains("ts-gen-abi "),
        "{tree}"
    );
    let mut others: Vec<&str> = tree
        .lines()
        .filter(|l| l.starts_with("ts-gen") || l.starts_with("oxc"))
        .filter(|l| !l.starts_with("ts-gen-abi ") && !l.starts_with("ts-gen-wasm-bindgen "))
        .collect();
    others.sort_unstable();
    others.dedup();
    assert!(
        others.is_empty(),
        "ts-gen-wasm-bindgen is built from:\n{}",
        others.join("\n")
    );
}
