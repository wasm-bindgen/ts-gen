//! The `ts-gen-wasm-bindgen` binary on an IR, as `ts-gen` runs it.

use std::path::Path;
use std::process::{Command, Output};

fn run(name: &str, ir: &str, args: &[&str]) -> (Output, Option<String>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("api.tw"), ir).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ts-gen-wasm-bindgen"))
        .current_dir(&dir)
        .args(["--input", "api.tw", "--output", "out.rs"])
        .args(args)
        .output()
        .unwrap();
    (out, std::fs::read_to_string(dir.join("out.rs")).ok())
}

#[test]
fn an_ir_input_generates() {
    let ir = "ir 1;\nwith std;\n\nf(): Date throws;\ng() throws;\nmodule \"m\" {\n  h() throws;\n  export { h };\n}\n";
    // The libs `ts-gen` passes are named, and std is the generator's own.
    let (out, rust) = run("generator-cli-ir", ir, &["--with", "std.tw"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let rust = rust.unwrap();
    assert!(
        rust.contains("pub fn f() -> Result<Date, JsValue>;"),
        "{rust}"
    );
    assert!(!rust.contains("pub fn h()"), "{rust}");

    // A root is a module, or a declaration path: rooted, a global's.
    let roots = ["--export", "m", ".g", "--lib-name", "m"];
    let (out, rust) = run("generator-cli-roots", ir, &roots);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let rust = rust.unwrap();
    assert!(
        rust.contains("pub fn g()") && rust.contains("pub fn h()") && !rust.contains("pub mod m"),
        "{rust}"
    );
    assert!(!rust.contains("pub fn f()"), "{rust}");

    // A root the IR doesn't have is reported as it was written.
    let missing = ["--export", "api.d.ts", "node:nope", ".nope"];
    let (out, _) = run("generator-cli-missing", ir, &missing);
    let stderr = String::from_utf8_lossy(&out.stderr);
    for name in &missing[1..] {
        let warning =
            format!("`--export {name}`: no module or declaration named `{name}` in the IR");
        assert!(stderr.contains(&warning), "{name}: {stderr}");
    }
}

/// A `type interface` declares nothing by itself, so a root that names
/// one is reported: `ts-gen` lowers a declaration it is told to export
/// as a value's, which an IR lowered before isn't.
#[test]
fn a_root_naming_a_type_interface_is_reported() {
    let ir = "ir 1;\n\ntype interface Settings {\n  get depth(): f64;\n}\n\nget<K in keyof Settings>(key: K): Settings[K] = f64 throws;\n";
    let (out, rust) = run(
        "generator-cli-type-interface",
        ir,
        &["--export", "Settings"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let warning = "[ts-gen warning]: `--export Settings`: `Settings` is a `type interface` in the IR, which declares nothing by itself in Rust; `ts-gen --root Settings` keeps it a dictionary";
    assert!(stderr.contains(warning), "{stderr}");
    let rust = rust.unwrap();
    assert!(!rust.contains("Settings"), "{rust}");

    // Beside what it types, it is still no dictionary.
    let (out, rust) = run(
        "generator-cli-type-interface-beside",
        ir,
        &["--export", ".Settings", "get"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("`--export .Settings`: `.Settings` is a `type interface`"),
        "{stderr}"
    );
    let rust = rust.unwrap();
    assert!(
        rust.contains("pub fn get(key: &str) -> Result<f64, JsValue>;")
            && !rust.contains("Settings"),
        "{rust}"
    );

    // The same interface as `ts-gen --root Settings` lowers it.
    let (out, rust) = run(
        "generator-cli-type-interface-rooted",
        &ir.replace("type interface", "interface"),
        &["--export", "Settings"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("warning"), "{stderr}");
    assert!(rust
        .unwrap()
        .contains("pub fn depth(this: &Settings) -> f64;"));
}

/// Rust binds std through `js-sys`, and has no bindings of another lib.
#[test]
fn another_lib_is_refused() {
    let (out, rust) = run("generator-cli-lib", "ir 1;\nwith std;\nwith dom;\n", &[]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && rust.is_none(), "{stderr}");
    assert!(
        stderr.contains("the IR is `with dom`, and Rust binds `std` alone"),
        "{stderr}"
    );
}
