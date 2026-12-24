//! The `ts-gen` binary: the IR, the lowered JSON and the bridge on files,
//! and a language generator found, installed and run on the IR.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// `ts-gen`, with no generator of the environment's in reach.
fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ts-gen"));
    let none = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli/none");
    c.env_remove("TS_GEN_WASM_BINDGEN")
        .env("CARGO", none.join("cargo"))
        .env("XDG_CACHE_HOME", &none)
        .env("HOME", &none);
    c
}

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("cli")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn stdout(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn error(c: &mut Command) -> String {
    let out = c.output().unwrap();
    assert!(!out.status.success());
    String::from_utf8_lossy(&out.stderr).into_owned()
}

const DTS: &str = "declare function add(a: number, b: number): number;\n";

#[test]
fn ir() {
    let d = scratch("ir");
    std::fs::write(d.join("api.d.ts"), DTS).unwrap();
    let text = stdout(
        &bin()
            .args(["--ir", "--input"])
            .arg(d.join("api.d.ts"))
            .output()
            .unwrap(),
    );
    let ir = ts_gen_abi::text::parse(&text).unwrap();
    assert!(text.contains("add(a: f64, b: f64): f64"), "{text}");

    // To a file, and from an IR: validated and printed again.
    let out = bin()
        .args(["--ir", "-i"])
        .arg(d.join("api.d.ts"))
        .arg("-o")
        .arg(d.join("out/api.tw"))
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "");
    assert_eq!(std::fs::read_to_string(d.join("out/api.tw")).unwrap(), text);
    let again = bin()
        .args(["--ir", "-o", "-", "-i"])
        .arg(d.join("out/api.tw"))
        .output()
        .unwrap();
    assert_eq!(stdout(&again), text);
    assert_eq!(ts_gen_abi::text::parse(&stdout(&again)).unwrap(), ir);

    std::fs::write(d.join("bad.tw"), "ir 1;\nclass C { f(): Missing; }\n").unwrap();
    let e = error(bin().arg("--ir").arg("-i").arg(d.join("bad.tw")));
    assert!(e.contains("Missing"), "{e}");
}

const MAP: &str = "interface Settings { depth: number }\ndeclare function get<K extends keyof Settings>(key: K): Settings[K];\n";

/// `--root` names a declaration a value is one of, which nothing else of
/// the input says of a map.
#[test]
fn a_root_is_kept_whole() {
    let d = scratch("root");
    std::fs::write(d.join("api.d.ts"), MAP).unwrap();
    let run = |args: &[&str]| {
        let mut c = bin();
        c.current_dir(&d)
            .args(["--ir", "-i", "api.d.ts"])
            .args(args);
        c
    };
    let text = stdout(&run(&[]).output().unwrap());
    assert!(
        text.contains("type interface Settings {\n  get depth(): f64;\n}"),
        "{text}"
    );
    let text = stdout(&run(&["--root", "Settings"]).output().unwrap());
    assert!(
        text.contains(
            "interface Settings {\n  @js(object = { depth = depth })\n  new(depth: f64);"
        ) && !text.contains("type interface"),
        "{text}"
    );
    let e = error(&mut run(&["--root", "Missing"]));
    assert!(
        e.contains("--root: `Missing` names no class, interface, enum or alias of the input"),
        "{e}"
    );
}

/// `--no-type-interfaces` has the lowering state none, and is the
/// producer's: an IR is as it was lowered.
#[test]
fn no_type_interfaces_states_none() {
    let d = scratch("no-type-interfaces");
    std::fs::write(d.join("api.d.ts"), MAP).unwrap();
    let mut run = bin();
    run.current_dir(&d)
        .args(["--ir", "-i", "api.d.ts", "--no-type-interfaces"]);
    let text = stdout(&run.output().unwrap());
    assert!(
        text.contains(
            "interface Settings {\n  @js(object = { depth = depth })\n  new(depth: f64);"
        ) && !text.contains("type interface"),
        "{text}"
    );
    let tw = d.join("api.tw");
    std::fs::write(&tw, &text).unwrap();
    let e = error(bin().args(["--ir", "--no-type-interfaces", "-i"]).arg(&tw));
    assert!(
        e.contains("--no-type-interfaces applies to .d.ts input"),
        "{e}"
    );
}

/// What a `--provides` file is read without is warned of, though it is
/// read once the inputs' diagnostics are printed.
#[test]
fn provides_warnings() {
    let d = scratch("provides-warnings");
    let dts = "interface Env { a: string }
interface Handler<E> {
  bind<K extends keyof E>(key: K): E[K];
  pick<T>(x: T): void;
  run(): void;
}
";
    std::fs::write(d.join("api.d.ts"), dts).unwrap();
    let provides = "declare const h: Handler<Env>;\nexport default h;\n";
    std::fs::write(d.join("provides.d.ts"), provides).unwrap();
    let mut run = bin();
    run.current_dir(&d)
        .args(["--ir", "-i", "api.d.ts", "--provides", "provides.d.ts"]);
    let out = run.output().unwrap();
    assert!(stdout(&out).contains("run"), "{}", stdout(&out));
    let warned = String::from_utf8_lossy(&out.stderr);
    for warning in [
        "provides bind: a method keyed by a type parameter of its interface is not supported, skipping",
        "provides default.pick: generic methods are not supported, skipping",
    ] {
        assert!(warned.contains(warning), "{warning}\n{warned}");
    }
}

/// What the lowering warns of goes to stderr, beside the IR.
#[test]
fn ir_warnings() {
    let d = scratch("ir-warnings");
    let dts = "interface Cat { name: string }\ninterface Dog { bark(): void }\ndeclare function pet(): Cat | Dog;\n";
    std::fs::write(d.join("api.d.ts"), dts).unwrap();
    let out = bin()
        .args(["--ir", "-i"])
        .arg(d.join("api.d.ts"))
        .output()
        .unwrap();
    assert!(stdout(&out).contains("pet(): PetResult throws;"));
    let warned = String::from_utf8_lossy(&out.stderr);
    assert!(
        warned.contains(
            "[ts-gen] ir: `pet()`: the result reads `Cat | Dog`, whose arms `Cat` and `Dog` can't be told apart (an object): each reads as `Cat`"
        ),
        "{warned}"
    );
}

#[test]
fn json() {
    let d = scratch("json");
    let sample = root().join("abi/tests/json/sample.tw");
    let ir = ts_gen_abi::text::parse(&std::fs::read_to_string(&sample).unwrap()).unwrap();
    let profile = ts_gen_abi::profile::Profile::parse("all-host").unwrap();
    let want = ts_gen_abi::json::lower(&ir, &profile).pretty();
    let out = bin()
        .args(["--json", "--profile", "all-host", "-i"])
        .arg(&sample)
        .output()
        .unwrap();
    assert_eq!(stdout(&out), want);

    // The profile as a file, the output as a file, and `.d.ts` input
    // lowered on the way.
    std::fs::write(d.join("profile"), "all-host").unwrap();
    std::fs::write(d.join("api.d.ts"), DTS).unwrap();
    let out = bin()
        .arg("--json")
        .arg("--profile")
        .arg(d.join("profile"))
        .arg("-i")
        .arg(d.join("api.d.ts"))
        .arg("-o")
        .arg(d.join("api.json"))
        .output()
        .unwrap();
    assert_eq!(stdout(&out), "");
    let json = std::fs::read_to_string(d.join("api.json")).unwrap();
    assert!(json.contains("\"add(f64,f64)\""), "{json}");

    let e = error(
        bin()
            .args(["--json", "--profile", "all-nothing", "-i"])
            .arg(&sample),
    );
    assert!(e.contains("--profile all-nothing"), "{e}");
}

#[test]
fn bridge() {
    let d = scratch("bridge");
    std::fs::write(d.join("api.tw"), "ir 1;\nclass C { f(): (u32, str); }\n").unwrap();
    std::fs::write(
        d.join("lang.wat"),
        r#"(module
  (import "tw:js/global" "C#f()" (func (param externref) (result i32)))
  (import "tw:ret" "externref" (func (result externref))))"#,
    )
    .unwrap();
    let run = |out: &str, extra: &[&str]| {
        let mut c = bin();
        c.arg("-i")
            .arg(d.join("api.tw"))
            .arg("--bridge")
            .arg(d.join("lang.wat"))
            .arg("-o")
            .arg(d.join(out))
            .args(extra);
        c
    };
    stdout(
        &run("out", &["--profile", "all-host, results = single", "--wat"])
            .output()
            .unwrap(),
    );
    for f in ["bridge.js", "bridge.wasm", "bridge.wat"] {
        assert!(d.join("out").join(f).exists(), "{f}");
    }
    let js = std::fs::read_to_string(d.join("out/bridge.js")).unwrap();
    assert!(js.contains("\"C#f()\""), "{js}");
    assert!(!js.contains("createBridge"), "{js}");

    stdout(
        &run(
            "factory",
            &["--profile", "all-host, results = single", "--factory"],
        )
        .output()
        .unwrap(),
    );
    let js = std::fs::read_to_string(d.join("factory/bridge.js")).unwrap();
    assert!(js.contains("createBridge"), "{js}");
    assert!(!d.join("factory/bridge.wat").exists());

    // A profile mismatch is reported with the import.
    let e = error(&mut run("bad", &["--profile", "all-host"]));
    assert!(
        e.contains("(\"tw:js/global\", \"C#f()\"): the language declares (i32)"),
        "{e}"
    );
    let e = error(
        bin()
            .arg("-i")
            .arg(d.join("api.tw"))
            .arg("--bridge")
            .arg(d.join("lang.wat")),
    );
    assert!(e.contains("--output <dir>"), "{e}");

    // `.d.ts` input is lowered on the way to the bridge.
    std::fs::write(d.join("api.d.ts"), DTS).unwrap();
    std::fs::write(d.join("empty.wat"), "(module)").unwrap();
    stdout(
        &bin()
            .arg("-i")
            .arg(d.join("api.d.ts"))
            .arg("--bridge")
            .arg(d.join("empty.wat"))
            .arg("-o")
            .arg(d.join("dts"))
            .output()
            .unwrap(),
    );
    assert!(d.join("dts/bridge.js").exists());
}

#[test]
fn rejects() {
    let d = scratch("rejects");
    std::fs::write(d.join("api.tw"), "ir 1;\n").unwrap();
    std::fs::write(d.join("api.d.ts"), DTS).unwrap();
    let tw = d.join("api.tw");
    let dts = d.join("api.d.ts");

    // One output per run.
    let e = error(bin().args(["--ir", "--json", "-i"]).arg(&tw));
    assert!(e.contains("cannot be used with"), "{e}");
    let e = error(bin().args(["--ir", "--lang", "kotlin", "-i"]).arg(&tw));
    assert!(e.contains("cannot be used with"), "{e}");
    let e = error(bin().args(["--ir", "--wat", "-i"]).arg(&tw));
    assert!(e.contains("--wat applies to --bridge"), "{e}");
    let e = error(bin().args(["--factory", "-i"]).arg(&dts));
    assert!(e.contains("--factory applies to --bridge"), "{e}");

    let e = error(bin().args(["--ir", "-i"]).arg(&tw).arg(&dts));
    assert!(e.contains("a .tw input is the only input"), "{e}");
    let e = error(bin().args(["--ir", "--no-cancel", "-i"]).arg(&tw));
    assert!(e.contains("--no-cancel applies to .d.ts input"), "{e}");
    let e = error(bin().args(["--ir", "--profile", "all-host", "-i"]).arg(&tw));
    assert!(
        e.contains("--profile applies to --json and --bridge"),
        "{e}"
    );
    let e = error(bin().args(["--profile", "all-host", "-i"]).arg(&dts));
    assert!(
        e.contains("--profile applies to --json and --bridge"),
        "{e}"
    );
    let e = error(
        bin()
            .args(["--ir", "-i"])
            .arg(&tw)
            .args(["--", "--errors-as-error"]),
    );
    assert!(e.contains("after `--`"), "{e}");
    let e = error(bin().args(["--lang", "../evil", "-i"]).arg(&dts));
    assert!(e.contains("a language name"), "{e}");

    // No generator in reach: the failure names the override.
    let e = error(bin().arg("-i").arg(&dts));
    assert!(e.contains("set TS_GEN_WASM_BINDGEN to its binary"), "{e}");
}

/// A `@tw-abi` tag on a numeric literal that is no constant: written in
/// the input it is reported, as the parse's errors are, and laid over it
/// by a side file it fails the run.
#[test]
fn a_tag_on_a_literal_that_is_no_constant_is_an_error() {
    let d = scratch("stray-tags");
    let stray = "cannot cross as `u16` (the tag states the scalar of a constant";
    let tagged = d.join("tagged.d.ts");
    std::fs::write(
        &tagged,
        "interface I { /** @tw-abi u16 */ readonly kind: 7; }\n",
    )
    .unwrap();
    let out = bin().args(["--ir", "-i"]).arg(&tagged).output().unwrap();
    let e = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{e}");
    assert!(e.contains("error") && e.contains(stray), "{e}");

    let input = d.join("node.d.ts");
    std::fs::write(
        &input,
        "interface Node { readonly ELEMENT_NODE: 1; }
         declare var Node: { prototype: Node; new (): Node; readonly ELEMENT_NODE: 1; };\n",
    )
    .unwrap();
    let side = d.join("side.d.ts");
    let annotated = |side_src: &str| {
        std::fs::write(&side, side_src).unwrap();
        let mut c = bin();
        c.args(["--ir", "-i"])
            .arg(&input)
            .arg("--annotate")
            .arg(&side);
        c
    };
    let on_static = "declare class Node { /** @tw-abi u16 */ static readonly ELEMENT_NODE: 1; }";
    let ir = stdout(&annotated(on_static).output().unwrap());
    assert!(ir.contains("static const ELEMENT_NODE: u16 = 1;"), "{ir}");
    let e = error(&mut annotated(
        "interface Node { /** @tw-abi u16 */ readonly ELEMENT_NODE: 1; }",
    ));
    assert!(e.contains("--annotate:") && e.contains(stray), "{e}");
}

/// A fixture's IR without the comments that head it.
fn fixture_ir(name: &str) -> String {
    let path = root().join(format!("tests/fixtures/{name}.tw"));
    let text = std::fs::read_to_string(path).unwrap();
    let body: Vec<&str> = text.lines().skip_while(|l| l.starts_with("//")).collect();
    body.join("\n") + "\n"
}

/// A leftover `@tw-rejects` is warned of once, with its place.
#[test]
fn a_leftover_tw_rejects_is_warned_of() {
    let d = scratch("tw-rejects");
    let source = "declare class Loader {\n  /** @tw-rejects {TypeError} */\n  load(): Promise<string>;\n}\ndeclare class Failure extends Error {}\n";
    std::fs::write(d.join("leftover.d.ts"), source).unwrap();
    let out = bin()
        .args(["--ir", "-i"])
        .arg(d.join("leftover.d.ts"))
        .output()
        .unwrap();
    stdout(&out);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let warning = "`@tw-rejects` is gone: `@throws` names what a `Promise` rejects with";
    assert_eq!(stderr.matches(warning).count(), 1, "{stderr}");
    assert!(stderr.contains("leftover.d.ts:2:7"), "{stderr}");
}

/// A `@tw-feature` that isn't one name is warned of with its place, in
/// the input and in a side file, and states its first word.
#[test]
fn a_feature_tag_that_is_not_one_name_is_warned_of() {
    let d = scratch("tw-feature");
    let source = "/** @tw-feature kv cache */\ndeclare class Store {\n  get(): string;\n}\n";
    let side = "/**\n * @tw-feature\n * @tw-feature side more\n */\ninterface Store {}\n";
    std::fs::write(d.join("input.d.ts"), source).unwrap();
    std::fs::write(d.join("side.d.ts"), side).unwrap();
    let out = bin()
        .args(["--ir", "-i"])
        .arg(d.join("input.d.ts"))
        .arg("--annotate")
        .arg(d.join("side.d.ts"))
        .output()
        .unwrap();
    assert!(stdout(&out).contains("@feature(\"kv\", \"side\")\nclass Store {"));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let rest = |name: &str, rest: &str| {
        format!(
            "`@tw-feature` names one feature, `{name}`: `{rest}` isn't read, \
             and another feature takes a tag of its own"
        )
    };
    for (warning, at) in [
        (rest("kv", "cache"), "input.d.ts:1:20"),
        (
            "`@tw-feature` names no feature, so it states none".into(),
            "side.d.ts:2:4",
        ),
        (rest("side", "more"), "side.d.ts:3:21"),
    ] {
        assert_eq!(stderr.matches(&warning).count(), 1, "{stderr}");
        assert!(stderr.contains(at), "{stderr}");
    }
}

/// A lib IR is validated as the input's is: a union in one is no type.
#[test]
fn a_lib_ir_is_validated() {
    let d = scratch("lib-validated");
    std::fs::write(d.join("a.d.ts"), DTS).unwrap();
    std::fs::write(d.join("lib.tw"), "ir 1;\nlib mine;\nread(): str | f64;\n").unwrap();
    let args = ["--ir", "-i", "a.d.ts", "--with", "lib.tw"];
    let e = error(bin().current_dir(&d).args(args));
    assert!(
        e.contains("--with lib.tw") && e.contains("a union is a declared enum"),
        "{e}"
    );
    std::fs::write(d.join("lib.tw"), "ir 1;\nlib mine;\nread(): Missing;\n").unwrap();
    assert!(bin()
        .current_dir(&d)
        .args(args)
        .output()
        .unwrap()
        .status
        .success());
}

/// The fixtures are lowered from the repository's root; run from
/// elsewhere, imports in `declare module` blocks still resolve from their
/// own file, and the imports TypeScript rejects are reported.
#[test]
fn ambient_module_imports_resolve_independently_of_cwd() {
    let name = "ambient-module-import-base-dir";
    let dir = root().join("tests/fixtures").join(name);
    let out = bin()
        .current_dir(scratch(name))
        .args(["--ir", "--lib-name", "ambient-module-import-base-dir-aug"])
        .arg("--with")
        .arg(root().join("abi/std.tw"))
        .arg("--input")
        .arg(dir.with_extension("d.ts"))
        .arg(dir.join("script.d.ts"))
        .arg(dir.join("aug.d.ts"))
        .output()
        .unwrap();
    assert!(
        stdout(&out) == fixture_ir(name),
        "the IR differs from {name}.tw"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    for expected in [
        "script.d.ts:3:23: Import or export declaration in an ambient module declaration \
         cannot reference module through relative module name.",
        "aug.d.ts:4:23: Imports are not permitted in module augmentations.",
    ] {
        assert!(stderr.contains(expected), "{stderr}");
    }
    assert!(!stderr.contains("Could not resolve import"), "{stderr}");
}

#[cfg(unix)]
mod generators {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn lines(path: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(path).unwrap();
        text.lines().map(str::to_string).collect()
    }

    /// The generator `TS_GEN_<LANG>` names gets the input's IR and the libs
    /// it resolves against as files, `--lib-name`, the output and the
    /// arguments after `--`, and its exit code is `ts-gen`'s.
    #[test]
    fn runs() {
        let d = scratch("runs");
        let log = d.join("args");
        let dts = "export declare function now(): Date | null | undefined;\n";
        std::fs::write(d.join("a.d.ts"), dts).unwrap();
        script(
            &d.join("generator"),
            "printf '%s\\n' \"$@\" > \"$LOG\"\ncp \"$2\" \"$LOG.tw\"\ncp \"$4\" \"$LOG.std\"\necho generated\nexit 7\n",
        );
        let out = bin()
            .env("TS_GEN_FAKE_LANG", d.join("generator"))
            .env("LOG", &log)
            .args(["--lang", "fake-lang", "-i"])
            .arg(d.join("a.d.ts"))
            .args(["-o", "out", "--lib-name", "lib", "--strict-nullable"])
            .args(["--", "--errors-as-error", "--export", "a b"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(7));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "generated\n");
        let args = lines(&log);
        assert_eq!([&args[0], &args[2]], ["--input", "--with"], "{args:?}");
        assert_eq!(
            args[4..],
            [
                "--lib-name",
                "lib",
                "--output",
                "out",
                "--errors-as-error",
                "--export",
                "a b"
            ]
        );
        // The IR is lowered here, under the options given, against std; the
        // files are gone with the run.
        let ir = std::fs::read_to_string(d.join("args.tw")).unwrap();
        ts_gen_abi::text::parse(&ir).unwrap();
        assert!(
            ir.starts_with("ir 1;\nwith std;\n")
                && ir.contains("module \"lib\" {\n  now(): Date?! throws;"),
            "{ir}"
        );
        let std = std::fs::read_to_string(d.join("args.std")).unwrap();
        assert!(std == ts_gen_abi::STD_IR);
        assert!(!Path::new(&args[1]).exists() && !Path::new(&args[3]).exists());

        // An IR input is validated and passed as it is, with the libs given.
        std::fs::write(d.join("api.tw"), "ir 1;\nwith std;\nnow(): Date;\n").unwrap();
        script(&d.join("default"), "printf '%s\\n' \"$@\" > \"$LOG\"\n");
        let run = |input: &str, with: &[&str]| {
            let mut c = bin();
            c.env("TS_GEN_WASM_BINDGEN", d.join("default"))
                .env("LOG", &log)
                .current_dir(&d)
                .args(["-i", input])
                .args(with);
            c
        };
        let std = root().join("abi/std.tw");
        let std = std.to_str().unwrap();
        // `wasm-bindgen` is the default language.
        let out = run("api.tw", &["--with", std]).output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(lines(&log), ["--input", "api.tw", "--with", std]);

        let e = error(
            bin()
                .env("TS_GEN_FAKE_LANG", d.join("missing"))
                .args(["--lang", "fake-lang", "-i"])
                .arg(d.join("a.d.ts")),
        );
        assert!(e.contains("couldn't run") && e.contains("missing"), "{e}");
    }

    /// A fixture's IR (`tests/lower.rs`) is what `ts-gen` hands the
    /// generator for its `.d.ts`, and the IR's first line the arguments
    /// it runs it with: an `--export` of a file, of one of several inputs,
    /// and of a module beside the `--lib-name`.
    #[test]
    fn a_fixture_is_what_the_generator_gets() {
        let d = scratch("fixtures");
        let log = d.join("args");
        script(
            &d.join("generator"),
            "printf '%s\\n' \"$@\" > \"$LOG\"\ncp \"$2\" \"$LOG.tw\"\n",
        );
        // The options of a fixture's directive that are `ts-gen`'s.
        let ours = ["--input", "--lib-name", "--annotate", "--attr"];
        for name in ["basic", "declared-modules", "member-scopes"] {
            let fixture = format!("tests/fixtures/{name}.d.ts");
            let dts = std::fs::read_to_string(root().join(&fixture)).unwrap();
            let directive = dts.lines().find_map(|l| l.strip_prefix("//! @ts-gen "));
            let (mut producer, mut generator) = (Vec::new(), Vec::new());
            let mut to = &mut generator;
            for arg in directive.unwrap().split_whitespace() {
                if arg.starts_with('-') {
                    to = match ours.contains(&arg) {
                        true => &mut producer,
                        false => &mut generator,
                    };
                }
                to.push(arg);
            }
            let out = bin()
                .env("TS_GEN_WASM_BINDGEN", d.join("generator"))
                .env("LOG", &log)
                .current_dir(root())
                .args(["-i", &fixture])
                .args(producer)
                .arg("--")
                .args(generator)
                .output()
                .unwrap();
            stdout(&out);
            let ir = root().join(format!("tests/fixtures/{name}.tw"));
            let ir = std::fs::read_to_string(ir).unwrap();
            let args = lines(&log)[4..].join(" ");
            let first = format!("// ts-gen-wasm-bindgen {args}");
            assert_eq!(ir.lines().next(), Some(first.trim_end()), "{name}");
            let handed = std::fs::read_to_string(d.join("args.tw")).unwrap();
            assert!(handed == fixture_ir(name), "the IR differs from {name}.tw");
        }
    }

    /// An IR that doesn't validate is an error here, with what the
    /// validator says of it: no generator runs, and nothing is written.
    #[test]
    fn an_invalid_ir_is_an_error() {
        let d = scratch("invalid");
        std::fs::write(d.join("bad.tw"), "ir 1;\nf(): Missing;\n").unwrap();
        script(&d.join("generator"), "touch ran out.rs\n");
        let e = error(
            bin()
                .env("TS_GEN_FAKE", d.join("generator"))
                .current_dir(&d)
                .args(["--lang", "fake", "-i", "bad.tw", "-o", "out.rs"]),
        );
        assert!(
            e.contains("[ts-gen] ir: 2:1: `Missing` isn't declared")
                && e.contains("the IR doesn't validate"),
            "{e}"
        );
        assert!(!d.join("ran").exists() && !d.join("out.rs").exists());
    }

    /// An `--export` of the generator's that names an input file is passed
    /// as the globals the file declares that the IR holds, which has no
    /// record of the files.
    #[test]
    fn exports() {
        let d = scratch("exports");
        let log = d.join("args");
        let a = "interface Win { a(): void }\ninterface X {}\ninterface XConstructor { new (): X }\ndeclare var X: XConstructor;\n";
        let b = "interface Win { b(): void }\ndeclare function f(): void;\ninterface XConstructor { make(): X }\n";
        std::fs::write(d.join("a.d.ts"), a).unwrap();
        std::fs::write(d.join("b.d.ts"), b).unwrap();
        std::fs::write(d.join("none.d.ts"), "interface XConstructor { of(): X }\n").unwrap();
        script(&d.join("generator"), "printf '%s\\n' \"$@\" > \"$LOG\"\n");
        let run = |exports: &[&str]| {
            let mut c = bin();
            c.env("TS_GEN_FAKE", d.join("generator"))
                .env("LOG", &log)
                .current_dir(&d)
                .args([
                    "--lang",
                    "fake",
                    "-i",
                    "a.d.ts",
                    "b.d.ts",
                    "none.d.ts",
                    "--",
                ])
                .args(exports);
            c
        };
        let all = ["--mono", "--export", "b.d.ts", "Other", "none.d.ts"];
        stdout(
            &run(&[&all[..], &["-E", "none.d.ts", "--errors-as-error"]].concat())
                .output()
                .unwrap(),
        );
        assert_eq!(
            lines(&log)[4..],
            [
                "--mono",
                "--export",
                ".Win",
                ".f",
                "Other",
                "--errors-as-error"
            ]
        );
        // `--export=<value>` is the same value.
        let joined = ["--export=b.d.ts", "--export=Other", "-E=none.d.ts"];
        stdout(&run(&joined).output().unwrap());
        assert_eq!(
            lines(&log)[4..],
            ["--export", ".Win", ".f", "--export", "Other"]
        );
        // `-E<value>` is the same value too.
        stdout(&run(&["-Eb.d.ts", "-EOther"]).output().unwrap());
        assert_eq!(lines(&log)[4..], ["-E", ".Win", ".f", "-E", "Other"]);
        for none in [
            &["--export", "none.d.ts"][..],
            &["--export=none.d.ts"],
            &["-Enone.d.ts"],
        ] {
            let e = error(&mut run(none));
            assert!(
                e.contains("--export: the files named declare no global"),
                "{e}"
            );
        }
        // An IR has no record of files.
        std::fs::write(d.join("api.tw"), "ir 1;\nclass Foo {}\n").unwrap();
        let mut ir = bin();
        ir.env("TS_GEN_FAKE", d.join("generator"))
            .env("LOG", &log)
            .current_dir(&d)
            .args(["--lang", "fake", "-i", "api.tw", "--"])
            .args(["--export", "a.d.ts", "Foo"]);
        let e = error(&mut ir);
        assert!(
            e.contains("--export: `a.d.ts` is a file, and the input is an IR"),
            "{e}"
        );
    }

    /// A declaration the generator is told to export by name is a root of
    /// the IR it is given.
    #[test]
    fn an_export_by_name_is_a_root() {
        let d = scratch("export-root");
        let log = d.join("ir");
        std::fs::write(d.join("api.d.ts"), super::MAP).unwrap();
        script(&d.join("generator"), "cp \"$2\" \"$LOG\"\n");
        let run = |exports: &[&str]| {
            let mut c = bin();
            c.env("TS_GEN_FAKE", d.join("generator"))
                .env("LOG", &log)
                .current_dir(&d)
                .args(["--lang", "fake", "-i", "api.d.ts", "--"])
                .args(exports);
            stdout(&c.output().unwrap());
            std::fs::read_to_string(&log).unwrap()
        };
        let whole = "\ninterface Settings {\n  @js(object";
        // A file's globals are what it declares, and name no interface.
        let ir = run(&["--export", "api.d.ts"]);
        assert!(ir.contains("type interface Settings {"), "{ir}");
        let ir = run(&["--export", "api.d.ts", "Settings"]);
        assert!(ir.contains(whole), "{ir}");
        let ir = run(&["-ESettings"]);
        assert!(ir.contains(whole), "{ir}");
        let ir = run(&["--export=get", "Settings"]);
        assert!(ir.contains(whole), "{ir}");
    }

    /// A file's globals are what a generator declares by itself, which a
    /// `type interface` is none of.
    #[test]
    fn a_files_globals_name_no_type_interface() {
        let d = scratch("export-maps");
        let log = d.join("args");
        std::fs::write(d.join("api.d.ts"), super::MAP).unwrap();
        script(&d.join("generator"), "printf '%s\\n' \"$@\" > \"$LOG\"\n");
        let mut c = bin();
        c.env("TS_GEN_FAKE", d.join("generator"))
            .env("LOG", &log)
            .current_dir(&d)
            .args(["--lang", "fake", "-i", "api.d.ts", "--", "--export"])
            .arg("api.d.ts");
        stdout(&c.output().unwrap());
        assert_eq!(lines(&log)[4..], ["--export", ".get"]);
    }

    /// A value of `--export` that is a file is read as one, so a file no
    /// input names says how a declaration of its name is spelt.
    #[test]
    fn an_export_of_a_file_that_is_no_input_is_an_error() {
        let d = scratch("export-no-input");
        std::fs::write(d.join("api.d.ts"), super::MAP).unwrap();
        std::fs::write(d.join("Settings"), "").unwrap();
        script(&d.join("generator"), "exit 0\n");
        let run = |exports: &[&str]| {
            let mut c = bin();
            c.env("TS_GEN_FAKE", d.join("generator"))
                .current_dir(&d)
                .args(["--lang", "fake", "-i", "api.d.ts", "--", "--export"])
                .args(exports);
            c.output().unwrap()
        };
        let out = run(&["get", "Settings"]);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("--export: `Settings` is a file that is no input: a declaration of that name is `.Settings`"),
            "{err}"
        );
        assert!(run(&["get", ".Settings"]).status.success());
    }

    /// What the lowering warns of is printed here, once, as `--ir` prints
    /// it: a generator reads the IR, which states none of it.
    #[test]
    fn lang_warnings() {
        let d = scratch("lang-warnings");
        script(&d.join("generator"), "exit 0\n");
        let run = |args: &[&str]| {
            let out = bin()
                .env("TS_GEN_FAKE", d.join("generator"))
                .current_dir(root())
                .args(["--lang", "fake", "-i"])
                .args(args)
                .output()
                .unwrap();
            assert!(stdout(&out).is_empty());
            String::from_utf8_lossy(&out.stderr).into_owned()
        };
        // A member that holds no value isn't in the IR.
        let stderr = run(&["tests/fixtures/unwritable-fields.d.ts"]);
        for owner in ["Sealed", "Unsealed"] {
            let warning =
                format!("[ts-gen] ir: `{owner}.seal: never` holds no value, so it is not lowered");
            assert_eq!(stderr.matches(&warning).count(), 1, "{stderr}");
        }
        // Nor is where a name was read from.
        let dir = "tests/fixtures/no-cross-file-names";
        let inputs = ["a.d.ts", "b.d.ts", "dep.d.ts"].map(|f| format!("{dir}/{f}"));
        let mut args = vec!["tests/fixtures/no-cross-file-names.d.ts"];
        args.extend(inputs.iter().map(String::as_str));
        args.extend(["--lib-name", "no-cross-file-names"]);
        let stderr = run(&args);
        let warning =
            "[ts-gen] ir: `Secret` is declared nowhere in the input, so it is an empty class";
        assert_eq!(stderr.matches(warning).count(), 1, "{stderr}");
    }

    /// A generator not yet in the cache is installed there, pinned to
    /// this version, and found there from then on.
    #[test]
    fn installs() {
        let d = scratch("installs");
        let log = d.join("cargo-args");
        std::fs::write(d.join("a.d.ts"), DTS).unwrap();
        // Installs a generator that prints its first argument.
        script(
            &d.join("cargo"),
            r#"echo "$*" >> "$LOG"
echo building
while [ "$1" != --root ]; do shift; done
mkdir -p "$2/bin"
printf '#!/bin/sh\necho "ran $1"\n' > "$2/bin/ts-gen-fake"
chmod +x "$2/bin/ts-gen-fake"
"#,
        );
        let run = || {
            let mut c = bin();
            c.env("CARGO", d.join("cargo"))
                .env("XDG_CACHE_HOME", d.join("cache"))
                .env("HOME", d.join("home"))
                .env("LOG", &log)
                .current_dir(&d)
                .args(["--lang", "fake", "-i", "a.d.ts"]);
            c
        };
        let cache = match cfg!(target_os = "macos") {
            true => d.join("home/Library/Caches"),
            false => d.join("cache"),
        };
        let install_root = cache.join("ts-gen").join(env!("CARGO_PKG_VERSION"));
        // The install's own output stays off stdout.
        assert_eq!(stdout(&run().output().unwrap()), "ran --input\n");
        assert_eq!(
            lines(&log),
            [format!(
                "install ts-gen-fake --version ={} --locked --root {}",
                env!("CARGO_PKG_VERSION"),
                install_root.display()
            )]
        );
        assert_eq!(stdout(&run().output().unwrap()), "ran --input\n");
        assert_eq!(lines(&log).len(), 1);

        // `TS_GEN_<LANG>` wins over the cache.
        script(&d.join("other"), "echo other\n");
        let out = run().env("TS_GEN_FAKE", d.join("other")).output().unwrap();
        assert_eq!(stdout(&out), "other\n");

        script(&d.join("failing"), "exit 1\n");
        let e = error(
            run()
                .env("CARGO", d.join("failing"))
                .env("XDG_CACHE_HOME", d.join("empty"))
                .env("HOME", d.join("empty")),
        );
        assert!(
            e.contains("couldn't install ts-gen-fake") && e.contains("set TS_GEN_FAKE"),
            "{e}"
        );
    }
}
